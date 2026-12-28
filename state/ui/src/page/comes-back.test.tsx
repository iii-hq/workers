// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('./ValueEditor', () => ({
  ValueEditor: ({ scope, itemKey }: { scope: string; itemKey: string }) => <output>{`${scope}/${itemKey}`}</output>,
}))
vi.mock('./NewEntryDialog', () => ({ NewEntryDialog: () => null }))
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

const { StateBrowser } = await import('./browser')
let store: Record<string, string[]>
/** Lists that are held back until the test lets them go. */
let held: { of: string; go: () => void }[]
let hold: boolean
const host = {
  iii: {
    call: (id: string, input: { scope?: string }) => {
      const answer = id === 'state::list_groups' ? { groups: Object.keys(store) } : { keys: store[input.scope ?? ''] ?? [] }
      if (!hold) return Promise.resolve(answer)
      return new Promise((done) => held.push({ of: input.scope ?? 'scopes', go: () => done(answer) }))
    },
  },
}
const letGo = (of: string) =>
  act(async () => {
    for (const list of held.filter((one) => one.of === of)) list.go()
  })
const kept = (pane = 'one') => JSON.parse(window.localStorage.getItem(`state:${pane}:place`) ?? 'null')
const left = (scope: string | null, key: string | null, pane = 'one') =>
  window.localStorage.setItem(`state:${pane}:place`, JSON.stringify({ scope, key }))
const request = (id: number, scope: string, key: string) => ({ id, context: { scope, key } }) as never

let root: Root | undefined
async function open(panelContext?: never, paneKey = 'one') {
  await act(async () => root?.unmount())
  root = createRoot(document.createElement('div'))
  await act(async () =>
    root?.render(
      <StateBrowser host={host as never} subscribe={() => () => {}} paneKey={paneKey} panelContext={panelContext} />,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  window.localStorage.clear()
  store = { orders: ['o-1', 'o-2'], customers: ['c-1'] }
  held = []
  hold = false
})
afterEach(async () => {
  await act(async () => root?.unmount())
  root = undefined
  vi.unstubAllGlobals()
})

it('stays where it was left, also while the lists are on their way', async () => {
  left('orders', 'o-1')
  hold = true
  await open()
  expect(kept()).toEqual({ scope: 'orders', key: 'o-1' })
  await letGo('orders')
  await letGo('scopes')
  expect(kept()).toEqual({ scope: 'orders', key: 'o-1' })
})

it('goes back as far as something is gone', async () => {
  left('orders', 'o-9')
  await open()
  expect(kept()).toEqual({ scope: 'orders', key: null })
  left('invoices', 'i-1')
  await open()
  expect(kept()).toEqual({ scope: null, key: null })
})

it('opens the key it is asked for in another scope, whichever list comes first', async () => {
  left('orders', 'o-1')
  hold = true
  await open(request(1, 'customers', 'c-1'))
  await letGo('orders')
  await letGo('scopes')
  await letGo('customers')
  expect(kept()).toEqual({ scope: 'customers', key: 'c-1' })
})

it('answers a request once, and leaves a pane alone that comes back later', async () => {
  left('orders', 'o-2', 'two')
  await open(request(2, 'customers', 'c-1'))
  expect(kept()).toEqual({ scope: 'customers', key: 'c-1' })
  left('orders', 'o-1')
  await open(request(2, 'customers', 'c-1'))
  expect(kept()).toEqual({ scope: 'orders', key: 'o-1' })
  await open(request(2, 'customers', 'c-1'), 'two')
  expect(kept('two')).toEqual({ scope: 'orders', key: 'o-2' })
})
