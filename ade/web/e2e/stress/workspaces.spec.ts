/**
 * Workspace switching: `pnpm test:workspaces`.
 *
 * Drives `/workspaces-stress.html`, the real `App` with six workspaces over a
 * made-up engine, the way a person does: use a page, look at another
 * workspace, come back.
 *
 *   coming back  time until the page is drawn, calls it makes, how often it
 *   started over, and what it lost of what the person left in it
 *   out of sight  timers, frames, calls, observers and keys that go on
 *   memory  the same switches many times over, then heap, DOM nodes and
 *   listeners after a garbage collection
 *
 * What fails is a count. The times are in the table and the report only: they
 * follow the machine, and mean something only beside another run on it.
 */

import { mkdirSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { type CDPSession, expect, type Page, test } from '@playwright/test'

declare global {
  interface Window {
    /** Set by `src/stress/workspaces-main.tsx`. */
    __workspaces?: {
      calls: Record<string, number>
      observers: () => Record<string, number>
      rename: (title: string) => Promise<void>
      pages: Record<string, { frames: number; polls: number }>
      commands: () => string[]
    }
  }
}

const REPORT_DIR = path.resolve(
  process.env.CONSOLE_STRESS_ARTIFACTS_DIR ??
    path.join(import.meta.dirname, '../../../../target/console-stress'),
)
const VISITS = 5
const ROUNDS = 20
/** Rounds before memory is compared: caches fill and code compiles first. */
const WARM_ROUNDS = 10
const LATE_ROUNDS = 15
const WORKSPACES = [
  'notes-1',
  'chat',
  'traces',
  'workers',
  'notes-2',
  'fresh',
] as const
type Workspace = (typeof WORKSPACES)[number]
/** All of them, more than stay mounted, then three that do, each come back to. */
const ROUND: readonly Workspace[] = [
  ...WORKSPACES,
  ...(['chat', 'traces', 'workers'] as const),
  ...(['chat', 'traces', 'workers'] as const),
]

/** A page's own content: there once the page is drawn, loading states aside. */
const DRAWN: Record<Workspace, string> = {
  'notes-1': '[aria-label="notes"] li',
  chat: '[data-message-list]:not([data-transcript-opening]) [data-message-row]',
  traces: '[data-trace-row-id]',
  workers: '[aria-label="Project and workers"] section [data-list-item]',
  'notes-2': '[aria-label="notes"] li',
  fresh: '[aria-label="notes"] li',
}

const pane = (page: Page, id: Workspace) =>
  page.locator(`[data-workspace-pane-id="${id}-pane"]`)

/**
 * Show the workspaces in turn, each until the frame that has its content, and
 * give the milliseconds each took. The clicks happen in the page: Playwright's
 * own wait for a still element costs more than the switch.
 */
const show = (page: Page, ...ids: Workspace[]): Promise<number[]> =>
  page.evaluate(
    async (steps) => {
      const frame = () =>
        new Promise((resolve) => requestAnimationFrame(resolve))
      const times: number[] = []
      for (const { id, drawn } of steps) {
        const started = performance.now()
        document.querySelector<HTMLElement>(`[data-tab-id="${id}"]`)?.click()
        const isDrawn = () =>
          document
            .querySelector(`[data-workspace-pane-id="${id}-pane"]`)
            ?.querySelector(drawn)
            ?.checkVisibility({ visibilityProperty: true })
        while (!isDrawn()) {
          if (performance.now() - started > 10_000)
            throw new Error(`${id} was not drawn`)
          await frame()
        }
        await frame()
        times.push(Math.round(performance.now() - started))
      }
      return times
    },
    ids.map((id) => ({ id, drawn: DRAWN[id] })),
  )

/** Calls made for a page; the layout's own reads and writes are the strip's. */
const callsOf = (page: Page) =>
  page.evaluate(() =>
    Object.entries(window.__workspaces?.calls ?? {}).reduce(
      (sum, [id, count]) =>
        id.startsWith('ade::workspace::') ? sum : sum + count,
      0,
    ),
  )

async function open(page: Page): Promise<string[]> {
  const problems: string[] = []
  page.on('pageerror', (error) => problems.push(error.message))
  await page.goto('/workspaces-stress.html')
  await pane(page, 'notes-1').locator(DRAWN['notes-1']).first().waitFor()
  return problems
}

/** Leaves something behind in a page, and tells whether it is still there. */
interface Trace {
  leave: (page: Page) => Promise<void>
  kept: (page: Page) => Promise<Record<string, boolean>>
}

const scrollTop = (page: Page, id: Workspace, selector: string) =>
  pane(page, id)
    .locator(selector)
    .first()
    .evaluate((node) => {
      let box: Element | null = node
      while (box && box.scrollHeight <= box.clientHeight + 1)
        box = box.parentElement
      return Math.round(box?.scrollTop ?? 0)
    })

const notesTrace = (id: Workspace): Trace => ({
  async leave(page) {
    const notes = pane(page, id)
    await notes.getByLabel('note', { exact: true }).fill('half a thought')
    await notes.locator('summary').click()
    await notes
      .locator('[data-stress="scroll"]')
      .evaluate((node) => node.scrollTo(0, 1_000))
  },
  async kept(page) {
    const notes = pane(page, id)
    return {
      text:
        (await notes.getByLabel('note', { exact: true }).inputValue()) ===
        'half a thought',
      panel: await notes.getByText('An open panel').isVisible(),
      scroll: (await scrollTop(page, id, '[data-stress="scroll"]')) === 1_000,
    }
  },
})

let chatScroll = 0
const USED: Record<Exclude<Workspace, 'notes-2'>, Trace> = {
  'notes-1': notesTrace('notes-1'),
  fresh: notesTrace('fresh'),
  chat: {
    async leave(page) {
      const chat = pane(page, 'chat')
      await chat.getByLabel('message composer').fill('an unsent message')
      await chat.locator('[data-message-row]').first().hover()
      await page.mouse.wheel(0, -1_500)
      await page.waitForTimeout(500)
      chatScroll = await scrollTop(page, 'chat', '[data-message-row]')
    },
    async kept(page) {
      const chat = pane(page, 'chat')
      return {
        text:
          (await chat.getByLabel('message composer').textContent()) ===
          'an unsent message',
        scroll:
          Math.abs(
            (await scrollTop(page, 'chat', '[data-message-row]')) - chatScroll,
          ) <= 1,
      }
    },
  },
  traces: {
    async leave(page) {
      const traces = pane(page, 'traces')
      await traces.locator('[data-trace-row-id] button').first().click()
      await traces.locator('[data-trace-span-id]').first().waitFor()
    },
    async kept(page) {
      return {
        panel:
          (await pane(page, 'traces').locator('[data-trace-span-id]').count()) >
          0,
      }
    },
  },
  workers: {
    async leave(page) {
      await pane(page, 'workers')
        .getByPlaceholder('Search workers')
        .fill('manager')
    },
    async kept(page) {
      return {
        text:
          (await pane(page, 'workers')
            .getByPlaceholder('Search workers')
            .inputValue()) === 'manager',
      }
    },
  },
}

/**
 * What coming back may cost and must keep. Measured, not wished for: a change
 * that makes one better lowers it here.
 */
const LIMITS: Record<
  keyof typeof USED,
  { calls: number; startedOver: number; kept: string[] }
> = {
  'notes-1': { calls: 1, startedOver: 0, kept: ['text', 'panel', 'scroll'] },
  chat: { calls: 8, startedOver: 0, kept: ['text', 'scroll'] },
  // The open trace is still open, and reads its spans again.
  traces: { calls: 7, startedOver: 0, kept: ['panel'] },
  workers: { calls: 5, startedOver: 0, kept: ['text'] },
  fresh: { calls: 1, startedOver: VISITS, kept: [] },
}
/**
 * Growth over the rounds after the warm ones, in the quietest of the late
 * samples: a popup on its way out shows in one, a leak in every one.
 */
const GROWTH = { heapMb: 8, nodes: 200, listeners: 20 }

const median = (values: number[]) =>
  [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]

/**
 * Marks the page's own root element, so a page that started over has no mark.
 * A worker's page is one deeper: the console's frame around it always stays.
 */
const mark = (page: Page, id: Workspace) =>
  pane(page, id)
    .locator(
      '[data-pane-tab-id] :is([aria-label="notes"], .chat-surface, [aria-label="traces"], [aria-label="workers"])',
    )
    .first()
    .evaluate((root) => {
      const marked = root.hasAttribute('data-stress-mark')
      root.setAttribute('data-stress-mark', '')
      return marked
    })

function report(name: string, value: unknown): void {
  mkdirSync(REPORT_DIR, { recursive: true })
  writeFileSync(
    path.join(REPORT_DIR, `${name}.json`),
    `${JSON.stringify(value, null, 2)}\n`,
  )
}

for (const id of Object.keys(USED) as (keyof typeof USED)[]) {
  test(`coming back to ${id}`, async ({ page }) => {
    const problems = await open(page)
    const [first] = await show(page, id)
    await page.waitForTimeout(500)
    await USED[id].leave(page)
    await mark(page, id)
    await show(page, 'notes-2')
    await page.waitForTimeout(500)

    const before = await callsOf(page)
    const times = await show(page, id)
    const found = await USED[id].kept(page)
    await page.waitForTimeout(1_000)
    const calls = (await callsOf(page)) - before
    let startedOver = (await mark(page, id)) ? 0 : 1
    for (let visit = 1; visit < VISITS; visit++) {
      times.push((await show(page, 'notes-2', id))[1])
      if (!(await mark(page, id))) startedOver += 1
    }

    const result = { first, back: median(times), calls, startedOver, ...found }
    console.table({ [id]: result })
    report(`workspaces-${id}`, result)
    expect(problems).toEqual([])
    expect(calls, 'calls on coming back').toBeLessThanOrEqual(LIMITS[id].calls)
    expect(startedOver, 'visits the page started over').toBe(
      LIMITS[id].startedOver,
    )
    for (const thing of LIMITS[id].kept)
      expect(found, `${thing} is still there`).toMatchObject({ [thing]: true })
  })
}

/** Everything a page can go on doing: the pages' own work, and the console's. */
const doing = (page: Page) =>
  page.evaluate(() => {
    const state = window.__workspaces
    if (!state) throw new Error('not the workspaces stress page')
    return {
      work: structuredClone(state.pages['notes-1-pane']),
      calls: structuredClone(state.calls),
      observers: state.observers(),
      commands: state.commands(),
      animations: document.getAnimations().filter((animation) => {
        const { target } = animation.effect as KeyframeEffect
        return target?.closest('[aria-label="notes"]')
      }).length,
    }
  })

/** Opens an empty workspace, which shows what the console does by itself. */
async function openEmpty(page: Page) {
  await page.getByRole('button', { name: 'New workspace' }).click()
  const empty = page.locator('[role="tab"][aria-selected="true"]')
  await expect(empty).not.toHaveAttribute('data-tab-id', 'notes-1')
  await page.waitForTimeout(500)
}

// Two at a time: with the empty one, as many as stay mounted.
for (const pair of [
  ['chat', 'notes-1'],
  ['traces', 'workers'],
] as const) {
  test(`${pair.join(' and ')} do nothing out of sight`, async ({ page }) => {
    const problems = await open(page)
    await openEmpty(page)
    const alone = await doing(page)

    await show(page, ...pair)
    const popup = page.locator('[data-stress="popup"]')
    const hasPopup = pair[1] === 'notes-1'
    if (hasPopup) {
      await pane(page, 'notes-1').locator('summary').click()
      await expect(popup).toBeVisible()
    }
    await page.waitForTimeout(500)
    await page.locator('[data-tab-id]').last().click()
    await page.waitForTimeout(500)
    for (const id of pair)
      await expect(pane(page, id), `${id} is still mounted`).toHaveCount(1)
    const hidden = await doing(page)
    await page.waitForTimeout(2_000)
    const later = await doing(page)

    report(`workspaces-out-of-sight-${pair[0]}`, { alone, hidden, later })
    expect(problems).toEqual([])
    expect(later.work, 'timers and frames').toEqual(hidden.work)
    expect(later.calls, 'calls').toEqual(hidden.calls)
    expect(later.observers, 'observers').toEqual(alone.observers)
    expect(later.commands, 'commands and keys').toEqual(alone.commands)
    expect(later.animations, 'animations').toBe(0)
    await expect(page.getByRole('region', { name: /^panel/ })).toHaveCount(1)
    if (!hasPopup) return
    await expect(popup).toBeHidden()
    await show(page, 'notes-1')
    await expect(popup).toBeVisible()
  })
}

// Every chat reads the list of chats, which changes with each streamed token.
test('a chat out of sight is not drawn again until it is back', async ({
  page,
}) => {
  const problems = await open(page)
  await openEmpty(page)
  await show(page, 'chat')
  await page.waitForTimeout(500)
  const chat = pane(page, 'chat')
  await expect(chat).toContainText('A chat to come back to')
  await page.locator('[data-tab-id]').last().click()
  await page.evaluate(() => window.__workspaces?.rename('A new name'))
  await page.waitForTimeout(500)
  await expect(chat).toContainText('A chat to come back to')
  await show(page, 'chat')
  await expect(chat).toContainText('A new name')
  expect(problems).toEqual([])
})

const metrics = async (cdp: CDPSession) => {
  // Twice: the first collection runs the finalizers that free the rest.
  await cdp.send('HeapProfiler.collectGarbage')
  await cdp.send('HeapProfiler.collectGarbage')
  const { metrics } = await cdp.send('Performance.getMetrics')
  const read = (name: string) =>
    metrics.find((metric) => metric.name === name)?.value ?? 0
  return {
    heapMb: Math.round((read('JSHeapUsedSize') / 1024 / 1024) * 10) / 10,
    nodes: read('Nodes'),
    listeners: read('JSEventListeners'),
  }
}

test('switching for a long time', async ({ page }) => {
  const problems = await open(page)
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('Performance.enable')
  const alone = await metrics(cdp)
  const samples = []
  for (let round = 1; round <= ROUNDS; round++) {
    await show(page, ...ROUND)
    if (round % 5 === 0) samples.push({ round, ...(await metrics(cdp)) })
  }
  console.table(samples)
  report('workspaces-memory', samples)
  expect(problems).toEqual([])
  const warm = samples.find((sample) => sample.round === WARM_ROUNDS)
  const late = samples.filter((sample) => sample.round >= LATE_ROUNDS)
  for (const name of ['heapMb', 'nodes', 'listeners'] as const)
    expect(
      Math.min(...late.map((sample) => sample[name])) - (warm?.[name] ?? 0),
      `${name} grew`,
    ).toBeLessThanOrEqual(GROWTH[name])
  const mounted = page.locator('[data-workspace-pane-id]')
  await expect(mounted, 'workspaces mounted').toHaveCount(3)

  // Closed for good: what they held comes back.
  await show(page, 'notes-1')
  for (const id of WORKSPACES.slice(1))
    await page.locator(`[data-tab-id="${id}"]`).click({ button: 'middle' })
  await expect(mounted).toHaveCount(1)
  // Asked more than once: a popup on its way out goes a moment later.
  await expect
    .poll(async () => (await metrics(cdp)).nodes - alone.nodes, {
      message: 'nodes left',
    })
    .toBeLessThanOrEqual(GROWTH.nodes)
})
