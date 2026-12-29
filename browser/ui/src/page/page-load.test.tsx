// @vitest-environment jsdom
import type { Host, PageRegistration } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from '../../page'
import type { BrowserSessionInfo } from '../lib/browser'
import { browserOverlaySessions, resetBrowserOverlayStore, showBrowserOverlay } from '../overlay/overlay-store'
import { useLiveFrames } from './useLiveFrames'

vi.mock('@iii-dev/console-ui', () => ({
  PageShell: 'div',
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
vi.mock('./SessionView', () => ({
  SessionView({ host, session, enabled }: { host: Host; session: BrowserSessionInfo; enabled: boolean }) {
    const { frame } = useLiveFrames(host, session.session_id, enabled)
    return <output>{frame?.dataUrl}</output>
  },
}))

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
  let answer = Promise.resolve({ sessions })
  const call = vi.fn(async (id: string) => (id === 'browser::sessions::list' ? answer : null))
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
    components: { PageShell: 'div', PageHeader: () => null },
    pages: { register: (page: PageRegistration) => { Page = page.render } },
    configForms: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
    importModule,
  } as unknown as Host)
  const container = document.createElement('div')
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
    expect(container.innerHTML).not.toMatch(/Sign in|pass|code=123|secret/)
    expect(container.querySelector<HTMLButtonElement>('.br-ui-tab-title + button')?.disabled).toBe(true)
    expect(starts()).toHaveLength(1)
    await act(async () => finish())
    expect(starts()).toHaveLength(2)
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    const lifecycle = [...handlers].find(([id]) => id.includes('::lifecycle::'))?.[1]
    await act(async () => lifecycle?.({}))
    expect(container.textContent).toContain('Updating…')
    const frames = [...handlers].find(([id]) => id.includes('::frames::'))?.[1]
    await act(async () => frames?.({ session_id: 'b1', frame_seq: 1, frame: 'AA', width: 1, height: 1, timestamp: 1 }))
    expect(container.querySelector('output')?.textContent).toContain('base64,AA')
    hidden.mockReturnValue(false)
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
    })
    expect(container.textContent).not.toContain('Updating…')
    expect(starts()).toHaveLength(2)
  } finally {
    await act(async () => root.unmount())
    resetBrowserOverlayStore()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  }
})
