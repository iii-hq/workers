/**
 * The chat list after a reload, part of `pnpm test:cold-start`.
 *
 * The browser keeps the list from the last visit and shows it until the engine
 * has answered. Here with a real engine, the real `ade` and session-manager and
 * a browser:
 *
 * - it is on screen while the engine has not even been reached, and so is the
 *   end of the chat that was open
 * - it is never another project's, whoever takes over the address, and when
 * - it saves at least the round trip named below, measured against the same
 *   page with the saved list turned off, in turns on this machine
 */

import { mkdirSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import path from 'node:path'
import { type BrowserContext, expect, type Page, test } from '@playwright/test'
import {
  type ColdStartStack,
  listen,
  startColdStartStack,
} from './cold-start-stack'

declare global {
  interface Window {
    /** When the first rows of the chat list were on screen. */
    __chatsAt?: number
  }
}

/** Added to every packet, each way: a console on another machine. */
const LATENCY_MS = 50
/**
 * The least the saved list has to gain. The list from the engine takes the
 * socket, the first questions and the list itself, one after the other; the
 * saved one waits for a single answer about whose copy it is.
 */
const LEAST_GAIN_MS = 2 * LATENCY_MS
const ROUNDS =
  Math.max(1, Number.parseInt(process.env.STRESS_REPEAT ?? '5', 10)) || 5
const BASELINE = process.env.STRESS_BASELINE === '1'
const REPORT_DIR = path.resolve(
  process.env.CONSOLE_STRESS_ARTIFACTS_DIR ??
    path.join(import.meta.dirname, '../../../../target/console-stress'),
)

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * The address the browser knows. Who answers there can change, for all
 * connections or for the engine's alone, and the engine's can be held back.
 */
async function address(to: number, latency = 0) {
  const state = { to, engineTo: null as number | null, holdEngine: 0 }
  const open = new Set<net.Socket>()
  const pass = (from: net.Socket, on: net.Socket) => {
    from.on('data', (chunk) => {
      if (!latency) on.write(chunk)
      else setTimeout(() => on.destroyed || on.write(chunk), latency)
    })
    from.on('close', () => setTimeout(() => on.destroy(), latency))
  }
  const server = net.createServer((browser) => {
    open.add(browser)
    browser.on('close', () => open.delete(browser))
    browser.on('error', () => {})
    browser.setNoDelay(true)
    browser.once('data', async (first) => {
      const engine = /^GET \/ws[? ]/.test(first.toString('latin1'))
      if (engine) await sleep(state.holdEngine)
      const port = (engine && state.engineTo) || state.to
      const ade = net.connect(port, '127.0.0.1')
      ade.on('error', () => browser.destroy())
      ade.setNoDelay(true)
      await sleep(latency)
      ade.write(first)
      pass(browser, ade)
      pass(ade, browser)
    })
  })
  const port = await listen(server)
  const cut = () => {
    for (const socket of open) socket.destroy()
  }
  return {
    url: `http://127.0.0.1:${port}/`,
    state,
    /** Another project has the address: old connections end. */
    takeOver(next: number) {
      state.to = next
      cut()
    },
    close() {
      cut()
      server.close()
    },
  }
}

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is not set (see e2e/stress/README.md)`)
  return path.resolve(value)
}

const project = (name: string, titles: string[]) =>
  startColdStartStack({
    engineBin: required('III_ENGINE_BIN'),
    adeBin: required('COLD_START_ADE_BIN'),
    logDir: path.join(REPORT_DIR, 'cold-start-logs', name),
    sessions: {
      managerBin: required('COLD_START_SESSION_MANAGER_BIN'),
      titles,
    },
  })

const rows = (page: Page) => page.locator('[data-conversation-id]')
/** The sidebar's own word for a list that isn't the engine's. */
const savedNote = (page: Page) => page.getByText(/^saved( \d+\w+)?$/)
const text = (page: Page) => page.evaluate(() => document.body.innerText)

async function answered(page: Page) {
  await expect(rows(page).first()).toBeVisible()
  await expect(savedNote(page)).toHaveCount(0)
}

/** What this browser holds, as text. */
const stored = (page: Page) =>
  page.evaluate(async () => {
    const wait = <T>(request: IDBRequest<T>) =>
      new Promise<T>((resolve, reject) => {
        request.onsuccess = () => resolve(request.result)
        request.onerror = () => reject(request.error)
      })
    const names = (await indexedDB.databases()).map(({ name }) => name)
    if (!names.includes('iii-ade-saved-copy')) return ''
    const database = await wait(indexedDB.open('iii-ade-saved-copy'))
    const values = database.transaction('values').objectStore('values')
    const all = await wait(values.getAll())
    database.close()
    return JSON.stringify(all)
  })

/** Longer than the page waits between two saves. */
const SAVES_WITHIN_MS = 4_000

test("the saved chat list is there before the engine, and never another project's", async ({
  browser,
}) => {
  const stacks: ColdStartStack[] = []
  let at: Awaited<ReturnType<typeof address>> | undefined
  let context: BrowserContext | undefined
  try {
    const garden = Array.from({ length: 40 }, (_, n) => `Garden ${n}`)
    stacks.push(await project('garden', garden))
    stacks.push(await project('kitchen', ['Kitchen 1', 'Kitchen 2']))
    const [one, two] = stacks.map(({ adePort }) => adePort)
    const door = await address(one)
    at = door
    context = await browser.newContext()
    const page = await context.newPage()

    /** The first project's list on screen, and saved. */
    const settleAtFirst = async () => {
      Object.assign(door.state, { engineTo: null, holdEngine: 0 })
      door.takeOver(one)
      await page.goto('about:blank')
      await page.goto(door.url)
      await answered(page)
      await expect
        .poll(() => stored(page), { message: 'the list is saved' })
        .toContain('Garden 1')
    }

    await test.step('it is on screen while the engine is out of reach', async () => {
      await settleAtFirst()
      door.state.holdEngine = 60_000
      await page.reload()
      await expect(savedNote(page)).toBeVisible()
      expect(await rows(page).count()).toBeGreaterThan(5)
      expect(await text(page)).toContain('Garden 1')
    })

    await test.step('the chat that was open can be read, and nothing it did', async () => {
      await settleAtFirst()
      await page
        .getByRole('button', { name: 'open Garden 3', exact: true })
        .click({ position: { x: 40, y: 8 } })
      // The chat's own: the saved copy says the same.
      const answer = page
        .getByLabel('conversation messages')
        .getByText('Tomatoes grow in Garden 3.')
      await expect(answer).toBeVisible()
      await expect
        .poll(() => stored(page), { message: 'the chat is saved' })
        .toContain('Tomatoes grow in Garden 3.')
      expect(await stored(page)).not.toContain('PRIVATE')

      // Out of reach: what is there is the browser's own.
      door.state.holdEngine = 60_000
      await page.reload()
      const saved = page.locator('[data-saved-chat]')
      await expect(saved.getByText('What grows in Garden 3?')).toBeVisible()
      await expect(saved.getByText('Tomatoes grow in Garden 3.')).toBeVisible()
      const canBePressed = await saved
        .locator('button, a')
        .evaluateAll((all) => all.filter((each) => !each.closest('[inert]')))
      expect(canBePressed).toEqual([])
      door.takeOver(two)
      await expect(saved).toHaveCount(0)
      expect(await text(page)).not.toContain('Tomatoes')

      // Late: the chat itself takes over.
      await settleAtFirst()
      door.state.holdEngine = 3_000
      await page.reload()
      await expect(saved).toBeVisible()
      // The copy is put away while it is asked whose address this is, and can
      // come back: it has gone for good once the chat is there.
      await expect(answer).toBeVisible()
      await expect(saved).toHaveCount(0)
    })

    await test.step('another project at the address: nothing of the first', async () => {
      await settleAtFirst()
      door.takeOver(two)
      door.state.holdEngine = 3_000
      await page.reload()
      await sleep(2_000)
      expect(await text(page)).not.toContain('Garden')
      await answered(page)
      expect(await text(page)).toContain('Kitchen 1')
      expect(await text(page)).not.toContain('Garden')
    })

    await test.step('taken over while the saved list is on screen: it goes', async () => {
      await settleAtFirst()
      door.state.holdEngine = 60_000
      await page.reload()
      await expect(savedNote(page)).toBeVisible()
      door.takeOver(two)
      await expect(savedNote(page)).toHaveCount(0)
      expect(await text(page)).not.toContain('Garden')
    })

    await test.step('one project answers for the address, another for the engine: not saved', async () => {
      await settleAtFirst()
      door.state.engineTo = two
      await page.reload()
      await expect.poll(() => text(page)).toContain('Kitchen 1')
      await sleep(SAVES_WITHIN_MS)
      expect(await stored(page)).not.toContain('Kitchen')
    })
  } finally {
    await context?.close()
    at?.close()
    await Promise.all(stacks.map((stack) => stack.stop()))
  }
})

test('the saved chat list comes at least a round trip sooner', async ({
  browser,
}) => {
  const titles = Array.from({ length: 40 }, (_, n) => `Garden ${n}`)
  const stack = await project('timed', titles)
  const sides: {
    saved: boolean
    page: Page
    context: BrowserContext
    ms: number[]
    close(): void
  }[] = []
  try {
    for (const saved of [true, false]) {
      const door = await address(stack.adePort, LATENCY_MS)
      const context = await browser.newContext()
      await context.addInitScript((keep) => {
        localStorage.setItem('iii-saved-copy', keep ? 'on' : 'off')
        const look = () => {
          if (document.querySelectorAll('[data-conversation-id]').length > 5)
            window.__chatsAt = performance.now()
          else requestAnimationFrame(look)
        }
        requestAnimationFrame(look)
      }, saved)
      const page = await context.newPage()
      sides.push({ saved, page, context, ms: [], close: door.close })
      await page.goto(door.url)
      await answered(page)
      await expect
        .poll(async () => (await stored(page)).includes('Garden 1'))
        .toBe(saved)
    }
    for (let round = 0; round < ROUNDS; round++) {
      for (const side of round % 2 ? [...sides].reverse() : sides) {
        await side.page.reload()
        const chatsAt = await side.page.waitForFunction(() => window.__chatsAt)
        side.ms.push(Math.round((await chatsAt.jsonValue()) as number))
        await answered(side.page)
      }
    }
  } finally {
    for (const side of sides) {
      await side.context.close()
      side.close()
    }
    await stack.stop()
  }

  const [withCopy, without] = sides.map(({ ms }) => {
    const sorted = [...ms].sort((a, b) => a - b)
    return { median: sorted[Math.floor(sorted.length / 2)], ms }
  })
  mkdirSync(REPORT_DIR, { recursive: true })
  writeFileSync(
    path.join(REPORT_DIR, 'saved-chat-list.json'),
    JSON.stringify(
      { latencyMs: LATENCY_MS, leastGainMs: LEAST_GAIN_MS, withCopy, without },
      null,
      2,
    ),
  )
  console.log(
    `chat list on screen, ms from the reload, ${LATENCY_MS} ms each way: ` +
      `saved ${withCopy.median} (${withCopy.ms.join(', ')}), ` +
      `from the engine ${without.median} (${without.ms.join(', ')})`,
  )
  if (BASELINE) return
  expect(
    without.median - withCopy.median,
    `the saved list gains less than ${LEAST_GAIN_MS} ms`,
  ).toBeGreaterThanOrEqual(LEAST_GAIN_MS)
})
