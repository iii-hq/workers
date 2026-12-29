// @vitest-environment jsdom
import type { Host, PageRegistration } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from '../../page'
import { browserOverlaySessions, resetBrowserOverlayStore, showBrowserOverlay } from '../overlay/overlay-store'
import type { LiveFrame } from './useLiveFrames'

let confirm: (() => void) | undefined
let menuAction: (() => void) | undefined

vi.mock('@iii-dev/console-ui', () => ({
  PageShell: 'div',
  Badge: 'span',
  Button: ({ children, onClick, disabled }: ComponentProps<'button'>) => (
    <button type="button" onClick={onClick} disabled={disabled}>
      {children}
    </button>
  ),
  Toolbar: 'div',
  SegmentedControl: () => null,
  StatusPanel: () => null,
  Input: ({ onChange, preserveCase: _, ...props }: Omit<ComponentProps<'input'>, 'onChange'> & {
    onChange(value: string): void
    preserveCase: boolean
  }) => <input {...props} onChange={(event) => onChange(event.target.value)} />,
  DropdownMenu: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  DropdownMenuTrigger: ({ children }: { children: ReactNode }) => children,
  DropdownMenuContent: ({ children }: { children: ReactNode }) => createPortal(<div role="menu">{children}</div>, document.body),
  DropdownMenuSeparator: () => null,
  DropdownMenuItem: ({ children, onSelect }: { children: ReactNode; onSelect(): void }) => {
    if (children === 'Clear cookies and site data…') menuAction = onSelect
    return <button type="button" onClick={onSelect}>{children}</button>
  },
  ConfirmDialog: ({ open, onConfirm }: { open: boolean; onConfirm(): void }) => {
    if (!open) return null
    confirm = onConfirm
    return createPortal(<button type="button" onClick={onConfirm}>Clear</button>, document.body)
  },
  PageHeader: ({ description }: { description?: string }) => <header>{description}</header>,
  IconButton: ({ label, children, disabled, onClick }: ComponentProps<'button'> & { label: string }) => (
    <button type="button" aria-label={label} disabled={disabled} onClick={onClick}>
      {children}
    </button>
  ),
}))
vi.mock('../configuration', () => ({ BrowserConfigForm: () => null }))
vi.mock('../function-call-message', () => ({
  createBrowserRenderer: vi.fn(),
  createBrowserScreenshotRenderer: vi.fn(),
}))
vi.mock('../function-call-message/scrapling', () => ({ createScraplingRenderer: vi.fn() }))
vi.mock('../overlay/BrowserOverlay', () => ({ BrowserOverlay: () => null }))
vi.mock('./SavedSetsDialog', () => ({ SavedSetsDialog: () => null }))
vi.mock('./Viewport', () => ({
  Viewport: ({ frame }: { frame: LiveFrame | null }) => <output>{frame?.dataUrl}</output>,
}))
vi.mock('./useLiveStream', () => ({ useLiveStream: () => ({ live: false, stream: null }) }))
vi.mock('./DownloadsPanel', () => ({ useDownloadCount: () => 0 }))
vi.mock('./DoctorDialog', () => ({ DoctorDialog: () => null }))

it('loads once, keeps the preview and page in sync and starts frames only for a confirmed tab', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('Image', undefined)
  const handlers = new Map<string, (event: unknown) => void>()
  const tab = {
    session_id: 'b1',
    url: 'https://user:pass@example.com/login?code=123#secret',
    title: 'Sign in',
    created_ms: 1,
    last_used_ms: 1,
    console_entries: 0,
    headless: true,
  }
  const sessions = [tab, { ...tab, session_id: 'b2', incognito: true }]
  let answer: Promise<{ sessions: typeof sessions }> = Promise.resolve({
    sessions: sessions.map((row) => ({ ...row, read_only: true })),
  })
  const call = vi.fn(async (id: string) => {
    if (id === 'browser::sessions::list') return answer
    if (id === 'browser::zoom') return { ok: true, level: 100 }
    return null
  })
  const importModule = vi.fn(() => import('../../page-body'))
  let Page!: PageRegistration['render']
  setup({
    iii: {
      call,
      on(id: string, handler: (event: unknown) => void) {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe: () => () => {},
      addConnectionStateListener: () => () => {},
    },
    components: { PageShell: 'div', PageHeader: () => null, EmptyState: () => null },
    pages: { register: (page: PageRegistration) => { Page = page.render } },
    configForms: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
    importModule,
  } as unknown as Host)
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const render = (node: ReactNode) => act(async () => root.render(node))
  const starts = () => call.mock.calls.filter(([id]) => id === 'browser::screencast::start')
  try {
    expect(importModule).not.toHaveBeenCalled()
    showBrowserOverlay('b1')
    expect(browserOverlaySessions()).toEqual(['b1'])
    await render(<Page panelSide="left" tabId="test" />)
    await act(async () => vi.dynamicImportSettled())
    expect(importModule).toHaveBeenCalledWith('browser/page-body.js')
    expect(browserOverlaySessions()).toEqual([])
    expect(starts()).toHaveLength(1)
    expect(container.textContent).toContain('read-only')
    await render(null)
    expect(browserOverlaySessions()).toEqual([])

    let finish!: () => void
    answer = new Promise((resolve) => {
      finish = () => resolve({ sessions })
    })
    await render(<Page panelSide="left" tabId="test" />)
    expect(importModule).toHaveBeenCalledTimes(1)
    expect(container.querySelectorAll('[role="tab"]')).toHaveLength(1)
    expect(container.textContent).toContain('example.com')
    expect(container.innerHTML).not.toMatch(/Sign in|pass|code=123|secret|read-only/)
    expect(container.querySelector<HTMLButtonElement>('.br-ui-tab-title + button')?.disabled).toBe(true)
    expect(starts()).toHaveLength(1)
    await act(async () => finish())
    expect(container.textContent).not.toContain('read-only')
    expect(starts()).toHaveLength(2)
    const clearButton = () => Array.from(document.querySelectorAll('button')).find((button) => button.textContent === 'Clear')
    const previousMenu = menuAction
    await act(async () => previousMenu?.())
    expect(clearButton()).toBeDefined()
    const previousConfirm = confirm
    const address = container.querySelector<HTMLInputElement>('[name="browser-url"]')!
    await act(async () => {
      address.focus()
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(address, 'draft address')
      address.dispatchEvent(new Event('input', { bubbles: true }))
    })
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    const lifecycle = [...handlers].find(([id]) => id.includes('::lifecycle::'))?.[1]
    await act(async () => lifecycle?.({}))
    expect(container.textContent).toContain('Updating…')
    expect(document.querySelector('[role="menu"]')).toBeNull()
    expect(clearButton()).toBeUndefined()
    await act(async () => {
      address.blur()
      previousMenu?.()
      previousConfirm?.()
    })
    expect(address.value).toBe('draft address')
    const frames = [...handlers].find(([id]) => id.includes('::frames::'))?.[1]
    await act(async () => frames?.({ session_id: 'b1', frame_seq: 1, frame: 'AA', width: 1, height: 1, timestamp: 1 }))
    expect(container.querySelector('output')?.textContent).toContain('base64,AA')
    answer = Promise.resolve({ sessions: [{ ...tab, url: 'https://other.example/' }] })
    hidden.mockReturnValue(false)
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
    })
    expect(container.textContent).not.toContain('Updating…')
    expect(starts()).toHaveLength(2)
    expect(address.value).toBe('draft address')
    expect(clearButton()).toBeUndefined()
    await act(async () => menuAction?.())
    expect(clearButton()).toBeDefined()
    answer = Promise.resolve({ sessions: [tab] })
    await act(async () => lifecycle?.({}))
    expect(clearButton()).toBeUndefined()
    expect(call.mock.calls.some(([id]) => id === 'browser::clear-data')).toBe(false)
    await act(async () => menuAction?.())
    await act(async () => clearButton()?.click())
    expect(call.mock.calls.filter(([id]) => id === 'browser::clear-data')).toHaveLength(1)
  } finally {
    await act(async () => root.unmount())
    container.remove()
    resetBrowserOverlayStore()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  }
})
