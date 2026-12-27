// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from 'vitest'
import { readAgentRowChange, showAgentRowChange } from './agent-chat-rows'
import { CONVERSATION_LIST_VIEW_KEY } from './conversation-view'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
  type SidebarRowLayout,
} from './sidebar-row-layout'
import {
  AGENT_ROW_LAYOUT_KEY,
  lastAgentRowChange,
  readSidebarRowLayout,
  saveSidebarRowLayout,
  undoAgentRows,
} from './sidebar-row-layout-store'

/** What the ADE worker does, as far as a window sees it. */
function worker(change?: Record<string, unknown>) {
  const it = {
    change: change && {
      id: 'change-1',
      session_id: 'chat',
      items: [],
      reset: false,
      ...change,
    },
    waits: true,
    said: [] as Record<string, unknown>[],
    /** What happens while a window waits for the answer. */
    meanwhile: () => {},
    call: async <T>(name: string, input: unknown = {}) => {
      if (name === 'ade::chat-rows::read')
        return structuredClone({ change: it.change }) as T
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
  const change = await readAgentRowChange(ade)
  if (change) await showAgentRowChange(change, hasChat, ade)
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
  expect(lastAgentRowChange()).toBeNull()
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
  expect(lastAgentRowChange()).toBe('change-1')
  expect(localStorage.getItem(AGENT_ROW_LAYOUT_KEY)).not.toContain('top')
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
  const change = await readAgentRowChange(ade)
  if (!change) throw new Error('no change')
  // Both ask before either has shown it; the first is through, and undone.
  const first = showAgentRowChange(change, () => true, ade).then(() => {
    expect(isShown()).toBe(true)
    undoAgentRows()
  })
  let answer = () => {}
  const held = new Promise<void>((resolve) => {
    answer = resolve
  })
  const second = other.showAgentRowChange(change, () => true, {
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
  await other.showAgentRowChange(change, () => true, ade)
  expect(ade.said).toHaveLength(2)
})

it('ignores a change it can not read', async () => {
  const ade = worker({ items: [{ item: 'weather', line: 'top' }] })
  await ring(ade)
  await ring(worker())
  expect(ade.said).toEqual([])
})
