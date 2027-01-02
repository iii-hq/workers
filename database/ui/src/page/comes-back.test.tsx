// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { FilterSpec } from '../lib/rpc'

type Look = { filters: FilterSpec[]; sort: unknown }
type PanelProps = {
  db: string
  table: string
  left?: Look
  initialFilters?: FilterSpec[]
  onLook: (look: Look & { db: string; table: string }) => void
  onFollow: (table: string, column: string, value: unknown) => void
}

/** What the table panel was mounted with, newest last. */
const mounted: { db: string; table: string; filters: FilterSpec[] }[] = []
let panel: PanelProps
let databases: string[]
let tables: Promise<{ name: string; kind: string }[]>

vi.mock('./TableDataPanel', async () => {
  const { useEffect, useState } = await import('react')
  return {
    TableDataPanel(props: PanelProps) {
      const { db, table, onLook } = props
      const [filters] = useState(props.initialFilters ?? props.left?.filters ?? [])
      panel = props
      useEffect(() => {
        mounted.push({ db, table, filters })
        onLook({ db, table, filters, sort: null })
      }, [db, table, filters, onLook])
      return null
    },
  }
})
vi.mock('./SchemaTree', () => ({
  SchemaTree: ({ onSelectTable }: { onSelectTable: (table: string) => void }) => (
    <>
      {['orders', 'customers'].map((name) => (
        <button key={name} type="button" data-table={name} onClick={() => onSelectTable(name)} />
      ))}
    </>
  ),
}))
vi.mock('./SqlPanel', () => ({ SqlPanel: () => null }))
vi.mock('./ErdPanel', () => ({ ErdPanel: () => null }))
vi.mock('./HealthPanel', () => ({ HealthPanel: () => null }))
vi.mock('./ChangesPanel', () => ({ ChangesPanel: () => null }))
vi.mock('../lib/capabilities', async (load) => ({
  ...(await load<object>()),
  probe: async () => new Set(),
}))
vi.mock('./db-data', async (load) => ({
  ...(await load<object>()),
  listDbs: async () => databases.map((name) => ({ name, driver: 'sqlite', url: name })),
  listTables: () => tables,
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

const { DatabasePage } = await import('./index')
const byTotal: FilterSpec[] = [{ column: 'total', op: 'gt', value: 100 }]
const list = [
  { name: 'orders', kind: 'table' },
  { name: 'customers', kind: 'table' },
]
let root: Root

async function open(props: Partial<ComponentProps<typeof DatabasePage>> = {}) {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<DatabasePage host={{} as never} paneId="one" {...props} />))
}
async function close() {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  mounted.length = 0
}
const pick = (name: string) => act(async () => document.querySelector<HTMLElement>(`[data-table="${name}"]`)?.click())
const filter = (filters: FilterSpec[]) =>
  act(async () => panel.onLook({ db: panel.db, table: panel.table, filters, sort: null }))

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
  databases = ['shop']
  tables = Promise.resolve(list)
})
afterEach(async () => {
  await close()
  vi.unstubAllGlobals()
})

it('opens its table with its filters again, also while the list is on its way', async () => {
  await open()
  await pick('orders')
  await filter(byTotal)
  await close()
  let arrive = (_: typeof list) => {}
  tables = new Promise((done) => {
    arrive = done
  })
  await open()
  expect(mounted).toEqual([{ db: 'shop', table: 'orders', filters: byTotal }])
  await act(async () => arrive(list))
  expect(mounted).toHaveLength(1)
})

it('is each pane’s own', async () => {
  await open()
  await pick('orders')
  await close()
  await open({ paneId: 'two' })
  expect(mounted).toEqual([])
})

it('opens the table a key led to without that filter, when it is picked afterwards', async () => {
  await open()
  await pick('orders')
  await act(async () => panel.onFollow('customers', 'id', 5))
  expect(mounted.at(-1)?.filters).toEqual([{ column: 'id', op: 'equals', value: 5 }])
  await pick('customers')
  expect(mounted.at(-1)).toEqual({ db: 'shop', table: 'customers', filters: [] })
})

it('gives the filters to the table they belong to only, and only once', async () => {
  await open()
  await pick('orders')
  await filter(byTotal)
  await close()
  await open()
  await pick('customers')
  await pick('orders')
  expect(mounted).toEqual([
    { db: 'shop', table: 'orders', filters: byTotal },
    { db: 'shop', table: 'customers', filters: [] },
    { db: 'shop', table: 'orders', filters: [] },
  ])
})

it('stays on its database when a refresh brings one that sorts first', async () => {
  let commands: { id: string; run: () => void }[] = []
  const register = (next: typeof commands) => {
    commands = next
    return () => {}
  }
  await open({ commands: { register } as never })
  await pick('orders')
  databases = ['analytics', 'shop']
  await act(async () => commands.find(({ id }) => id === 'refresh')?.run())
  expect(mounted.map(({ db }) => db)).toEqual(['shop'])
})

it('shows the list when the table is gone', async () => {
  await open()
  await pick('orders')
  await close()
  tables = Promise.resolve(list.slice(1))
  await open()
  await pick('customers')
  expect(mounted.at(-1)?.table).toBe('customers')
  await close()
  tables = Promise.resolve(list.slice(0, 1))
  await open()
  mounted.length = 0
  await act(async () => {})
  expect(window.localStorage.getItem('database:one:view')).toContain('"table":null')
})

it('comes back to its database when another one comes first', async () => {
  await open()
  await pick('orders')
  await close()
  databases = ['analytics', 'shop']
  await open()
  expect(mounted).toEqual([{ db: 'shop', table: 'orders', filters: [] }])
})

it('leaves a pane alone that comes back after another one answered the request', async () => {
  await open({ paneId: 'two' })
  await pick('orders')
  await close()
  const panelContext = { id: 5, context: { table: 'customers' } } as never
  await open({ panelContext })
  expect(mounted.at(-1)?.table).toBe('customers')
  await close()
  await open({ paneId: 'two', panelContext })
  expect(mounted.map(({ table }) => table)).toEqual(['orders'])
})

it('answers a request to open a table once, not again when it comes back', async () => {
  const panelContext = { id: 7, context: { table: 'customers' } } as never
  await open({ panelContext })
  expect(mounted.at(-1)?.table).toBe('customers')
  await pick('orders')
  await close()
  await open({ panelContext })
  expect(mounted.map(({ table }) => table)).toEqual(['orders'])
})
