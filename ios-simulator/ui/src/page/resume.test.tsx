// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import setup from '../../page'

vi.mock('@iii-dev/console-ui', async () => {
  const { createContext, useContext } = await import('react')
  type Props = { children?: ReactNode; label?: string; onClick?: () => void; disabled?: boolean }
  const Box = ({ children }: Props) => <div>{children}</div>
  const Empty = () => null
  const Tab = createContext({ value: '', onValueChange: (_value: string) => {} })
  const Button = ({ label, onClick, disabled, children }: Props) => (
    <button type="button" onClick={onClick} disabled={disabled}>
      {label ?? children}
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
    StatusDot: ({ pulse }: { pulse?: boolean }) => (pulse ? <span>Active</span> : null),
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
    StatusPanel: ({ detail, action }: { detail: string; action: ReactNode }) => (
      <div role="alert">
        {detail}
        {action}
      </div>
    ),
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

const device = { udid: 'phone', name: 'Phone', runtime: 'iOS-26', state: 'Booted', recording: true }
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
  let deviceChanged!: (event: unknown) => void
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
    pages: { register: vi.fn() },
    configForms: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
    iii: {
      browserId: 'test',
      call,
      on(id: string, handler: (event: unknown) => void) {
        if (id.includes('::devices::')) deviceChanged = handler
        return register(handlers, id)
      },
      observe: ({ function_id }: { function_id: string }) => register(observers, function_id),
    },
  } as unknown as Host
  setup(host)
  const registration = vi.mocked(host.pages.register).mock.calls[0][0]
  expect(registration.resumable).toBe(true)
  const Page = registration.render
  const render = (mode: 'visible' | 'hidden') =>
    act(async () =>
      root.render(
        <Activity mode={mode}>
          <Page panelSide="left" tabId="test" />
        </Activity>,
      ),
    )
  const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.textContent === label)
  const marker = () => el.querySelector('[data-unmount-when-left]')
  await render('visible')
  expect(devices).toHaveBeenCalledTimes(1)
  expect(marker()).toBeTruthy()
  expect(el.textContent).toContain('REC')
  expect(el.textContent).toContain('Active')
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
        answerDevices = () => resolve({ devices: [{ ...device, recording: false }] })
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
  expect(el.textContent).not.toContain('REC')
  expect(el.textContent).not.toContain('Active')
  expect(button('Delete')?.disabled).toBe(true)
  expect(button('Home')).toBeUndefined()
  expect(handlers.size).toBe(2)
  expect(observers).toEqual(new Set(['ios-simulator::on-device-changed', 'ios-simulator::on-media-changed']))
  await act(async () => answerFiles())
  expect(button('Delete')?.disabled).toBe(true)
  await act(async () => answerDevices())
  expect(button('Delete')?.disabled).toBe(false)
  expect(call.mock.calls.filter(([id]) => id.endsWith('::watch'))).toHaveLength(1)
  expect(el.textContent).not.toContain('REC')

  await render('hidden')
  devices.mockRejectedValueOnce(Object.assign(new Error('Device read timed out'), { code: 'TIMEOUT' }))
  files.mockRejectedValueOnce(new Error('Could not fetch media'))
  await render('visible')
  expect(el.textContent).toContain('Device read timed out')
  expect(el.textContent).toContain('Could not fetch media')
  const retry = [...el.querySelectorAll<HTMLButtonElement>('[role=alert] button')]
  expect(retry).toHaveLength(2)
  await act(async () => {
    for (const action of retry) action.click()
  })
  expect(button('Delete')?.disabled).toBe(false)
  expect(el.querySelector('[role=alert]')).toBeNull()

  await act(async () => root.render(null))
  devices.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answerDevices = () => resolve({ devices: [device] })
      }),
  )
  await render('visible')
  expect(button('Phone')).toBeUndefined()
  await act(async () => answerDevices())
  expect(button('Phone')).toBeTruthy()
  expect(observers.has('ios-simulator::on-frame-event')).toBe(true)
  devices.mockRejectedValueOnce(new Error('Device list unavailable'))
  await act(async () => deviceChanged({ tenant: 'default', udid: device.udid }))
  expect(el.textContent).toContain('Device list unavailable')
  expect(el.textContent).not.toContain('REC')
  expect(observers.has('ios-simulator::on-frame-event')).toBe(false)
  expect(button('Home')).toBeUndefined()
  await act(async () => button('Media')?.click())
  expect(button('Delete')?.disabled).toBe(true)
  await act(async () => button('Retry')?.click())
  expect(button('Delete')?.disabled).toBe(false)
})
