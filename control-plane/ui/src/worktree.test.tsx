// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { ActivitySummary } from './types'
import { type TreeCtx, WorkRow } from './worktree'

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: React.ReactNode }) => <span>{children}</span>
  return new Proxy({ __esModule: true } as Record<string, unknown>, { get: (known, key) => (key === 'then' ? undefined : (known[key as string] ?? Plain)), has: () => true })
})

const NOW = 1_000_000_000
const ended = (o: Partial<ActivitySummary>) =>
  ({ id: 'a', kind: 'agent.session', label: 'Agent session', name: 'Load it again', management: 'managed', observed_state: 'completed', capabilities: [], attention_count: 0, cp_rev: 1, finished_at: NOW - 5 * 60_000, ...o }) as ActivitySummary
const ctx = (narrow: boolean) =>
  ({
    byId: new Map(),
    all: [],
    known: [],
    together: new Map(),
    flags: { orphans: new Set(), heavy: new Map(), waits: new Map(), terminalWaits: new Set() },
    now: NOW,
    cpuCount: 4,
    selectedId: null,
    tight: false,
    narrow,
    handlers: {},
  }) as unknown as TreeCtx
const text = (a: ActivitySummary, narrow: boolean) => {
  const box = document.createElement('div')
  box.innerHTML = renderToStaticMarkup(<WorkRow a={a} parent={null} ctx={ctx(narrow)} columns={['name', 'status']} dim />)
  return box.textContent
}

describe('the row of an agent that ended (D-145)', () => {
  it.each([false, true])('says what the agent said last, and that the work was left undone (narrow: %s)', (narrow) => {
    const undone = text(ended({ unfinished: true, line: "I didn't change anything." }), narrow)
    expect(undone).toContain("I didn't change anything.")
    expect(undone).toContain('Unfinished')
    expect(undone).not.toContain('Finished')
    expect(text(ended({ line: 'The tests passed.' }), narrow)).toMatch(/Finished.*5 min ago/)
    expect(text(ended({}), narrow)).not.toContain('null')
  })
})

describe('works in the same folder (D-184)', () => {
  it.each([false, true])('are one calm line on the row of the first, with the way to the other (narrow: %s)', async (narrow) => {
    ;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
    const [a, b] = [ended({ observed_state: 'running', name: 'Fix the cart' }), ended({ id: 'b', observed_state: 'running', name: 'New checkout' })]
    const onOpen = vi.fn()
    const box = document.createElement('div')
    const root = createRoot(box)
    const show = async (others: string[]) => {
      const now = { ...ctx(narrow), byId: new Map([a, b].map((x) => [x.id, x])), together: new Map([['a', others]]), handlers: { onOpen } } as unknown as TreeCtx
      await act(async () => root.render([a, b].map((x) => <WorkRow key={x.id} a={x} parent={null} ctx={now} columns={['name', 'status']} />)))
      return [...box.querySelectorAll('.cp-wk-said')].map((line) => line.textContent)
    }
    expect(await show(['b'])).toEqual(['Works in the same folder as New checkout · Open'])
    const open = box.querySelector<HTMLButtonElement>('.cp-wk-said button')
    await act(async () => open?.click())
    expect(onOpen).toHaveBeenCalledWith('b')
    expect(await show(['b', 'gone'])).toEqual(['Works in the same folder as New checkout and 1 more · Open'])
    expect(await show(['gone'])).toEqual(['Works in the same folder as another agent · Open'])
    await act(async () => root.unmount())
  })
})
