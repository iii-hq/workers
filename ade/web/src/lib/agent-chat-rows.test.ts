// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from 'vitest'
import { readAgentRowChanges, showAgentRowChanges } from './agent-chat-rows'
import { CONVERSATION_LIST_VIEW_KEY } from './conversation-view'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
  type SidebarRowLayout,
} from './sidebar-row-layout'
import {
  AGENT_ROW_LAYOUT_KEY,
  readSidebarRowLayout,
  saveSidebarRowLayout,
  takenAgentRowChanges,
  undoAgentRows,
} from './sidebar-row-layout-store'

/** What the ADE worker does, as far as a window sees it. */
function worker(...changes: Record<string, unknown>[]) {
  const it = {
    /** Those of the last seconds, the oldest first. */
    changes: changes.map((change, index) => ({
      id: `change-${index + 1}`,
      session_id: 'chat',
      items: [],
      reset: false,
      ...change,
    })),
    waits: true,
    said: [] as Record<string, unknown>[],
    /** What happens while a window waits for the answer. */
    meanwhile: () => {},
    call: async <T>(name: string, input: unknown = {}) => {
      if (name === 'ade::chat-rows::read')
        return structuredClone({ changes: it.changes }) as T
      if (name !== 'ade::chat-rows::shown') throw new Error(name)
      it.said.push(input as Record<string, unknown>)
      await Promise.resolve()
      it.meanwhile()
      return { ok: it.waits } as T
    },
  }
  return it
}
const pullRequestFirst = {
  items: [{ item: 'pull_request', line: 'top', at: 0 }],
}
const top = (layout: SidebarRowLayout) => layout.top.map(({ id }) => id)
const isShown = () => top(readSidebarRowLayout())[0] === 'pullRequest'

async function ring(
  ade: ReturnType<typeof worker>,
  hasChat: (id: string) => boolean = (id) => id === 'chat',
) {
  const changes = await readAgentRowChanges(ade)
  if (changes) await showAgentRowChanges(changes, hasChat, ade)
}

beforeEach(() => localStorage.clear())

it('says what the rows will have, and shows it', async () => {
  const ade = worker(pullRequestFirst)
  ade.meanwhile = () => expect(isShown()).toBe(false)
  await ring(ade)
  expect(isShown()).toBe(true)
  expect(ade.said).toEqual([
    {
      change: 'change-1',
      changed: true,
      compact: false,
      arrangement: {
        items: expect.arrayContaining([
          { item: 'pull_request', line: 'top', at: 0 },
          { item: 'project_icon', line: 'top', at: 1 },
        ]),
        same_height: false,
        title_wraps: false,
      },
    },
  ])
})

it('leaves a change alone that is for another chat, or comes too late', async () => {
  const ade = worker(pullRequestFirst)
  await ring(ade, () => false)
  expect(ade.said).toEqual([])
  ade.waits = false
  await ring(ade)
  expect(ade.said).toHaveLength(1)
  expect(isShown()).toBe(false)
  expect(takenAgentRowChanges()).toEqual([])
})

it('takes a change once, also after Undo', async () => {
  const ade = worker(pullRequestFirst)
  await ring(ade)
  undoAgentRows()
  await ring(ade)
  expect(ade.said).toHaveLength(1)
  expect(isShown()).toBe(false)
})

it('says so when the rows are like that already, and offers no Undo', async () => {
  const ade = worker({ title_wraps: false })
  await ring(ade)
  expect(ade.said[0]).toMatchObject({ changed: false })
  expect(takenAgentRowChanges()).toEqual(['change-1'])
  expect(localStorage.getItem(AGENT_ROW_LAYOUT_KEY)).not.toContain('top')
})

it('refuses a place before what is not on the line, and changes nothing', async () => {
  const ade = worker({
    items: [
      ...pullRequestFirst.items,
      { item: 'issues', line: 'top', before: 'title' },
    ],
  })
  await ring(ade)
  expect(ade.said).toMatchObject([
    { changed: false, unplaced: { item: 'issues', before: 'title' } },
  ])
  expect(ade.said[0].arrangement).toMatchObject({
    items: expect.arrayContaining([
      { item: 'project_icon', line: 'top', at: 0 },
    ]),
  })
  expect(isShown()).toBe(false)
  expect(takenAgentRowChanges()).toEqual([])
})

it('says when the list shows compact rows', async () => {
  localStorage.setItem(
    CONVERSATION_LIST_VIEW_KEY,
    JSON.stringify({ rows: 'compact' }),
  )
  const ade = worker(pullRequestFirst)
  await ring(ade)
  expect(ade.said[0]).toMatchObject({ compact: true })
})

it('keeps what the person moves while the worker is asked', async () => {
  const ade = worker(pullRequestFirst)
  ade.meanwhile = () =>
    saveSidebarRowLayout(
      moveSidebarRowToken(DEFAULT_SIDEBAR_ROW_LAYOUT, 'agents', 'hidden', 0),
    )
  await ring(ade)
  expect(isShown()).toBe(true)
  expect(readSidebarRowLayout().hidden.map(({ id }) => id)).toEqual(['agents'])
})

it('is one change for two windows, and undone in one it stays undone', async () => {
  const ade = worker(pullRequestFirst)
  vi.resetModules()
  const other = await import('./agent-chat-rows')
  const change = await readAgentRowChanges(ade)
  if (!change) throw new Error('no change')
  // Both ask before either has shown it; the first is through, and undone.
  const first = showAgentRowChanges(change, () => true, ade).then(() => {
    expect(isShown()).toBe(true)
    undoAgentRows()
  })
  let answer = () => {}
  const held = new Promise<void>((resolve) => {
    answer = resolve
  })
  const second = other.showAgentRowChanges(change, () => true, {
    call: async (name, input) => {
      const said = await ade.call(name, input)
      await held
      return said as never
    },
  })
  await first
  answer()
  await second
  expect(ade.said).toHaveLength(2)
  expect(ade.said[1]).toEqual(ade.said[0])
  expect(isShown()).toBe(false)
  // One that hears of it later doesn't ask at all.
  await other.showAgentRowChanges(change, () => true, ade)
  expect(ade.said).toHaveLength(2)
})

it('ignores a change it can not read, and takes the next', async () => {
  const ade = worker(
    { items: [{ item: 'weather', line: 'top' }] },
    { ...pullRequestFirst },
  )
  await ring(ade)
  await ring(worker())
  const broken = worker()
  broken.changes = 7 as never
  await ring(broken)
  expect(ade.said.map(({ change }) => change)).toEqual(['change-2'])
})

const issuesHidden = { items: [{ item: 'issues', line: 'hidden' }] }
const hidden = () => readSidebarRowLayout().hidden.map(({ id }) => id)

it('takes two that came right after each other, in order, each by its name', async () => {
  const ade = worker(pullRequestFirst, issuesHidden)
  await ring(ade)
  expect(ade.said.map(({ change }) => change)).toEqual(['change-1', 'change-2'])
  // The second says what the first left, too.
  expect(ade.said[1]).toMatchObject({
    arrangement: {
      items: expect.arrayContaining([
        { item: 'pull_request', line: 'top', at: 0 },
        { item: 'issues', line: 'hidden', at: 0 },
      ]),
    },
  })
  expect(isShown()).toBe(true)
  expect(hidden()).toEqual(['issues'])
  // One Undo for both, and the next ring brings neither again.
  undoAgentRows()
  await ring(ade)
  expect(ade.said).toHaveLength(2)
  expect(isShown()).toBe(false)
})

it('takes the one it has the chat of, whatever stands before or after it', async () => {
  const ade = worker(
    { ...pullRequestFirst, session_id: 'elsewhere' },
    issuesHidden,
  )
  await ring(ade)
  expect(ade.said.map(({ change }) => change)).toEqual(['change-2'])
  // Another window of this browser has the first one's chat, and reads later.
  await ring(ade, (id) => id === 'elsewhere')
  expect(isShown()).toBe(true)
  expect(hidden()).toEqual(['issues'])
})

it('reaches two browsers, each with a storage of its own', async () => {
  const ade = worker(pullRequestFirst, issuesHidden)
  /** A page of its own; its storage is there while it runs. */
  const browser = async () => {
    vi.resetModules()
    const rows = await import('./agent-chat-rows')
    const store = await import('./sidebar-row-layout-store')
    let kept: [string, string][] = []
    return async <T>(run: (page: typeof store) => T, rings = false) => {
      localStorage.clear()
      for (const [key, value] of kept) localStorage.setItem(key, value)
      if (rings) {
        const changes = await rows.readAgentRowChanges(ade)
        await rows.showAgentRowChanges(changes ?? [], () => true, ade)
      }
      const answer = run(store)
      kept = Object.entries({ ...localStorage })
      return answer
    }
  }
  const laptop = await browser()
  const phone = await browser()
  await phone((page) =>
    page.saveSidebarRowLayout(
      moveSidebarRowToken(DEFAULT_SIDEBAR_ROW_LAYOUT, 'agents', 'hidden', 0),
    ),
  )
  const hiddenIn = (page: { readSidebarRowLayout(): SidebarRowLayout }) =>
    page.readSidebarRowLayout().hidden.map(({ id }) => id)
  // The second change came before the phone had read the first.
  expect(await laptop(hiddenIn, true)).toEqual(['issues'])
  expect(await phone(hiddenIn, true)).toEqual(['agents', 'issues'])
  expect(ade.said.map(({ change }) => change)).toEqual([
    'change-1',
    'change-2',
    'change-1',
    'change-2',
  ])
  // Undone in one, it stays in the other, and each is back at its own.
  await phone((page) => page.undoAgentRows())
  expect(await phone(hiddenIn, true)).toEqual(['agents'])
  expect(await laptop(hiddenIn, true)).toEqual(['issues'])
  expect(ade.said).toHaveLength(4)
})
