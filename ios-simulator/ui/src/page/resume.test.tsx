// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SimulatorsPage } from './index'

vi.mock('@iii-dev/console-ui', async () => {
  const { createContext, useContext } = await import('react')
  type Props = { children?: ReactNode; label?: string; onClick?: () => void; disabled?: boolean }
  const Box = ({ children }: Props) => <div>{children}</div>
  const Empty = () => null
  const Tab = createContext({ value: '', onValueChange: (_value: string) => {} })
  const Button = ({ label, onClick, disabled }: Props) => (
    <button type="button" onClick={onClick} disabled={disabled}>
      {label}
    </button>
  )
  return {
    PageShell: Box,
    PageBody: Box,
    PageMain: Box,
    PageSidebar: Box,
    List: Box,
    ListGroup: Box,
    ListGroupLabel: Box,
    Eyebrow: Box,
    LiveBadge: Empty,
    StatusDot: Empty,
    Skeleton: Empty,
    PageHeader: ({ actions }: { actions: ReactNode }) => actions,
    ListItem: ({ trailing, ...props }: Props & { trailing: ReactNode }) => (
      <>
        <Button {...props} />
        {trailing}
      </>
    ),
    Selector: Empty,
    Dialog: Empty,
    DialogContent: Empty,
    DialogDescription: Empty,
    DialogTitle: Empty,
    SettingsList: Empty,
    SettingsField: Empty,
    StatusPanel: Empty,
    EmptyState: Empty,
    Button,
    IconButton: Button,
    DropdownMenu: Empty,
    DropdownMenuTrigger: Empty,
    DropdownMenuContent: Empty,
    DropdownMenuItem: Empty,
    DropdownMenuSeparator: Empty,
    LiveRegion: Empty,
    StatusBar: Box,
    Toolbar: ({ children, end }: Props & { end: ReactNode }) => (
      <div>
        {children}
        {end}
      </div>
    ),
    useConfirm: () => ({ dialog: null }),
    Tabs: ({ children, value, onValueChange }: Props & { value: string; onValueChange: (v: string) => void }) => (
      <Tab.Provider value={{ value, onValueChange }}>{children}</Tab.Provider>
    ),
    TabsList: Box,
    TabsTrigger: ({ value, children }: Props & { value: string }) => {
      const tabs = useContext(Tab)
      return (
        <button type="button" onClick={() => tabs.onValueChange(value)}>
          {children}
        </button>
      )
    },
    TabsContent: ({ value, children }: Props & { value: string }) => useContext(Tab).value === value ? children : null,
  }
})

const device = { udid: 'phone', name: 'Phone', runtime: 'iOS-26', state: 'Booted' }
const media = { name: 'phone/screen', kind: 'screenshot', bytes: 100, created_ms: 100 }
const el = document.createElement('div')
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  localStorage.clear()
  root = createRoot(el)
})
afterEach(() => {
  act(() => root.unmount())
})

it('resumes Media once and waits for both lists before allowing deletion or live input', async () => {
  const devices = vi.fn(async () => ({ devices: [device] }))
  const files = vi.fn(async () => ({ media: [media] }))
  const handlers = new Set<string>()
  const observers = new Set<string>()
  const register = (set: Set<string>, id: string) => {
    expect(set.has(id)).toBe(false)
    set.add(id)
    return () => set.delete(id)
  }
  const call = vi.fn(async (id: string) => {
    if (id.endsWith('devices::list')) return devices()
    if (id.endsWith('tenants::list')) return { tenants: ['default'] }
    if (id.endsWith('media::list')) return files()
    return {}
  })
  const host = {
    iii: {
      browserId: 'test',
      call,
      on: (id: string) => register(handlers, id),
      observe: ({ function_id }: { function_id: string }) => register(observers, function_id),
    },
  } as unknown as Host
  const render = (mode: 'visible' | 'hidden') =>
    act(async () =>
      root.render(
        <Activity mode={mode}>
          <SimulatorsPage host={host} />
        </Activity>,
      ),
    )
  const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.textContent === label)
  const marker = () => el.querySelector('[data-unmount-when-left]')
  await render('visible')
  expect(devices).toHaveBeenCalledTimes(1)
  expect(marker()).toBeTruthy()
  expect(observers.has('ios-simulator::on-frame-event')).toBe(true)
  await act(async () => button('Media')?.click())
  expect(marker()).toBeNull()
  expect(button('Delete')?.disabled).toBe(false)
  await render('hidden')
  expect(handlers.size + observers.size).toBe(0)
  let answerDevices!: () => void
  let answerFiles!: () => void
  devices.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answerDevices = () => resolve({ devices: [device] })
      }),
  )
  files.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answerFiles = () => resolve({ media: [media] })
      }),
  )
  await render('visible')
  expect(el.textContent).toContain('Updating…')
  expect(button('Delete')?.disabled).toBe(true)
  expect(button('Home')).toBeUndefined()
  expect(handlers.size).toBe(2)
  expect(observers).toEqual(new Set(['ios-simulator::on-device-changed', 'ios-simulator::on-media-changed']))
  await act(async () => answerFiles())
  expect(button('Delete')?.disabled).toBe(true)
  await act(async () => answerDevices())
  expect(button('Delete')?.disabled).toBe(false)
  expect(call.mock.calls.filter(([id]) => id.endsWith('::watch'))).toHaveLength(1)
})
