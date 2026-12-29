// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

type Props = Record<string, unknown> & { children?: ReactNode }

let editing: unknown
let edit: (next: unknown) => void
const here = [{ observerId: 'o1', sessionId: 's', expression: '0 0 9 * * *', fires: 0 }]
let reminders: Promise<unknown[]>
vi.mock('../saved', () => ({
  SavedSchedules: (props: Props) => {
    editing = props.editing
    edit = props.onEdit as typeof edit
    return null
  },
  useNow: () => 0,
  useSavedSchedules: () => ({ schedules: [], loading: false, refresh: () => {} }),
}))
vi.mock('./rows', () => ({ cadenceLabel: () => '', TaskListRow: () => null, TaskRow: () => null }))
vi.mock('./detail', () => ({ TaskDetail: () => <p>reminder</p>, ObserverDetail: () => null }))
vi.mock('./manual-form', () => ({ ManualTaskForm: () => null }))
vi.mock('../lib/api', async (load) => ({
  ...(await load<object>()),
  listAllSchedules: () => reminders,
  listFunctions: async () => [],
  listSystemCronObservers: async () => [],
  resolveModel: () => 'm',
}))
vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: Props) => <div>{children}</div>
  const known: Record<string, unknown> = {
    uiClasses: {},
    SearchField: ({ value, onChange }: Props) => (
      <input
        data-search
        value={value as string}
        onChange={(event) => (onChange as (v: string) => void)(event.target.value)}
      />
    ),
    SegmentedControl: ({ value, onChange }: Props) => (
      <button type="button" data-status={value as string} onClick={() => (onChange as (v: string) => void)('ending')} />
    ),
    ShadcnTabs: ({ value, onValueChange, children }: Props) => (
      <div data-view={value as string}>
        <button type="button" data-reminders onClick={() => (onValueChange as (v: string) => void)('tasks')} />
        {children}
      </div>
    ),
  }
  return new Proxy(known, {
    has: () => true,
    get: (_, name) => (name === 'then' ? undefined : (Reflect.get(known, name) ?? Plain)),
  })
})

const { CronSchedulesPage } = await import('./index')
const host = { iii: { browserId: 'tab', call: async () => ({}), on: () => () => {}, observe: () => () => {} } } as never
let root: Root

async function open(props: Partial<ComponentProps<typeof CronSchedulesPage>> = {}) {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<CronSchedulesPage host={host} paneId="one" {...props} />))
}
async function close() {
  await act(async () => root.unmount())
  document.body.replaceChildren()
}
const find = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector) as T
const press = (selector: string) => act(async () => find(selector).click())
const search = (text: string) =>
  act(async () => {
    const field = find<HTMLInputElement>('[data-search]')
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
const stands = () => [
  find('[data-view]').dataset.view,
  find<HTMLInputElement>('[data-search]').value,
  document.querySelector<HTMLElement>('[data-status]')?.dataset.status,
]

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
  reminders = Promise.resolve(here)
})
afterEach(async () => {
  await close()
  vi.unstubAllGlobals()
})

it('comes back with its list, its search and its filter, each pane with its own', async () => {
  await open()
  expect(stands()).toEqual(['saved', '', undefined])
  await press('[data-reminders]')
  await press('[data-status]')
  await search('nightly')
  await close()
  await open({ paneId: 'two' })
  expect(stands()).toEqual(['saved', '', undefined])
  await close()
  await open()
  expect(stands()).toEqual(['tasks', 'nightly', 'ending'])
})

it('opens the editor it was asked for once, not again when it comes back', async () => {
  const panelContext = { id: 11, context: { action: 'saved', id: 'a' } } as never
  await open({ panelContext })
  expect(editing).toEqual({ id: 'a' })
  await close()
  await open({ panelContext })
  expect(editing).toBeNull()
})

it('keeps what it is asked for while an editor is open until that one is closed', async () => {
  const asks = (id: number, saved: string) => ({ id, context: { action: 'saved', id: saved } }) as never
  const ask = (panelContext: never) =>
    act(async () => root.render(<CronSchedulesPage host={host} paneId="one" panelContext={panelContext} />))
  await open({ panelContext: asks(12, 'a') })
  await ask(asks(13, 'b'))
  expect(editing).toEqual({ id: 'a' })
  await act(async () => edit(null))
  expect(editing).toEqual({ id: 'b' })
  // The one that is open already is not opened again after it.
  await ask(asks(14, 'b'))
  await act(async () => edit(null))
  expect(editing).toBeNull()
})

it('leaves what another pane was asked for alone, also as a new one', async () => {
  const edit = (id: number) => ({ id, context: { action: 'saved', id: `s${id}` } }) as never
  await open({ panelContext: edit(20) })
  await close()
  await open({ paneId: 'two', panelContext: edit(21) })
  expect(editing).toEqual({ id: 's21' })
  await close()
  for (const paneId of ['one', 'three']) {
    await open({ paneId, panelContext: edit(21) })
    expect(editing).toBeNull()
    await close()
  }
  await open()
})

it('leaves a request to the page that is in sight', async () => {
  const panelContext = { id: 30, context: { action: 'new' } } as never
  await open({ panelContext, visible: false })
  expect(editing).toBeNull()
  // The person goes there, and nobody has answered it.
  await act(async () => root.render(<CronSchedulesPage host={host} paneId="one" panelContext={panelContext} visible />))
  expect(editing).toEqual({})
})

it('still opens a reminder when it was left before the list had come', async () => {
  const panelContext = { id: 40, context: { action: 'schedule', observerId: 'o1' } } as never
  reminders = new Promise(() => {})
  await open({ panelContext })
  await close()
  reminders = Promise.resolve(here)
  await open({ panelContext })
  expect(document.body.textContent).toContain('reminder')
})

it('leaves out nothing of what it was asked for', async () => {
  await open()
  await press('[data-reminders]')
  await press('[data-status]')
  await search('nightly')
  await close()
  await open({ panelContext: { id: 50, context: { action: 'schedule', observerId: 'o1' } } as never })
  expect(stands()).toEqual(['tasks', '', 'all'])
  expect(document.body.textContent).toContain('reminder')
})
