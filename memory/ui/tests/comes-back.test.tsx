// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

let narrow: boolean
vi.mock('@iii-dev/console-ui/hooks', async (load) => ({
  ...(await load<object>()),
  useContainerNarrow: () => ({ ref: () => {}, narrow }),
}))
vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return new Proxy(
    { useConfirm: () => ({ confirm: async () => true, dialog: null }), uiClasses: new Proxy({}, { get: () => '' }) },
    {
      has: () => true,
      get: (known, name) => (name === 'then' ? undefined : (Reflect.get(known, name) ?? Plain)),
    },
  )
})
vi.mock('../src/page/ProviderNotice', () => ({ ProviderNotice: () => null }))
vi.mock('../src/page/BankRail', () => ({
  BankRail: ({ onSelect }: { onSelect: (bank: string) => void }) => (
    <button type="button" data-rail onClick={() => onSelect('work')} />
  ),
}))
vi.mock('../src/page/RulesPanel', () => ({ RulesPanel: () => null }))
vi.mock('../src/page/MemoryGraph', () => ({ MemoryGraph: () => null }))
vi.mock('../src/page/RecallPanel', () => ({ RecallPanel: () => null }))
vi.mock('../src/page/MemoriesPanel', () => ({
  MemoriesPanel: ({
    bank,
    tag,
    onTagChange,
  }: {
    bank: string
    tag: string | null
    onTagChange: (tag: string) => void
  }) => <button type="button" data-open={`${bank} ${tag ?? '-'}`} onClick={() => onTagChange('food')} />,
}))

const { MemoryPage } = await import('../src/page')
let banks: string[]
/** Bank lists held back until the test lets them go; null answers at once. */
let held: (() => void)[] | null
let failing: boolean
/** What the worker calls when something changed. */
let ring = () => {}
const lists: { bank: string; tag?: string }[] = []
const host = {
  iii: {
    browserId: 'b',
    on: (_: string, changed: () => void) => {
      ring = changed
      return () => {}
    },
    observe: () => () => {},
    call: async (id: string, input: { bank: string; tag?: string }) => {
      if (id === 'memory::list') lists.push({ bank: input.bank, tag: input.tag })
      if (id !== 'memory::bank::list') return {}
      if (failing) throw new Error('engine is away')
      const answer = { banks: banks.map((name) => ({ name, memories: 0, pinned: 0, rules: 0 })) }
      if (held === null) return answer
      return new Promise((done) => held?.push(() => done(answer)))
    },
  },
}
const letGo = () =>
  act(async () => {
    for (const go of held?.splice(0) ?? []) go()
  })
const kept = (pane = 'one') => JSON.parse(window.localStorage.getItem(`memory-ui:${pane}:view`) ?? 'null')
const left = (view: object, pane = 'one') => {
  window.localStorage.setItem(`memory-ui:${pane}:view`, JSON.stringify(view))
  window.localStorage.setItem(`memory-ui:${pane}:panel`, JSON.stringify('memories'))
}
const shown = () => document.querySelector<HTMLElement>('[data-open]')?.dataset.open ?? null
const click = (what: string) => act(async () => document.querySelector<HTMLElement>(what)?.click())
const request = (id: number, bank: string) => ({ id, context: { type: 'memory', bank } }) as never

let root: Root | undefined
async function open(panelContext?: never, paneId = 'one') {
  await act(async () => root?.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root?.render(<MemoryPage host={host as never} paneId={paneId} panelContext={panelContext} />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  banks = ['main', 'work']
  held = null
  failing = false
  narrow = false
  lists.length = 0
})
afterEach(async () => {
  await act(async () => root?.unmount())
  root = undefined
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('comes back to the bank and the tag it was left with', async () => {
  left({ bank: 'main' })
  await open()
  await click('[data-rail]')
  await click('[data-open]')
  expect(shown()).toBe('work food')
  held = []
  await open()
  expect(shown()).toBe('work food')
  await letGo()
  expect(shown()).toBe('work food')
  expect(lists.at(-1)).toEqual({ bank: 'work', tag: 'food' })
})

it('keeps the bank when the list fails', async () => {
  left({ bank: 'work', tag: 'food', drilled: true })
  failing = true
  await open()
  failing = false
  await act(async () => ring())
  expect(shown()).toBe('work food')
})

it('shows the usual bank, without the tag, when the one it was left with is gone', async () => {
  left({ bank: 'old', tag: 'food', drilled: true })
  await open()
  expect(shown()).toBe('main -')
  expect(lists.at(0)).toEqual({ bank: 'main', tag: undefined })
  expect(kept()).toEqual({ bank: 'main', tag: null, includeSuperseded: false, drilled: false })
})

it('opens the bank in a narrow pane, or the list when it is gone', async () => {
  narrow = true
  left({ bank: 'work', drilled: true })
  await open()
  expect(shown()).toBe('work -')
  left({ bank: 'old', drilled: true })
  await open()
  expect(shown()).toBeNull()
  expect(document.querySelector('[data-rail]')).not.toBeNull()
})

it.each([null, 'old'])(
  'stays on the bank it is asked for while the first list is on its way (left at %s)',
  async (bank) => {
    narrow = true
    if (bank) left({ bank, drilled: true })
    held = []
    await open(request(bank ? 2 : 1, 'work'))
    await letGo()
    await letGo()
    expect(shown()).toBe('work -')
  },
)

it('shows a memory it is asked for without the tag it was filtered by', async () => {
  left({ bank: 'work', tag: 'food' })
  await open(request(5, 'work'))
  expect(shown()).toBe('work -')
})

it('answers a request once, and leaves a pane alone that comes back later', async () => {
  left({ bank: 'main' })
  await open(request(9, 'work'))
  expect(shown()).toBe('work -')
  left({ bank: 'main' })
  await open(request(9, 'work'))
  expect(shown()).toBe('main -')
  left({ bank: 'main' }, 'two')
  await open(request(9, 'work'), 'two')
  expect(shown()).toBe('main -')
})
