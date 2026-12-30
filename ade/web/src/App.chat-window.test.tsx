// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { App } from '@/App'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { onChatDialogRequest } from '@/lib/chat-requests'
import {
  chatWindowSession,
  setChatWindowSessionForTests,
} from '@/lib/chat-window-identity'
import { leaveWindow } from '@/lib/chat-window-leaving'
import { useConversationsCtx } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import { usePaneActions } from '@/lib/pane-actions'
import { requestScreenOpen } from '@/lib/panel-context'
import type { ConversationAdapter } from '@/lib/ui-loader'

const mocks = vi.hoisted(() => ({
  /** What the palette was given last. */
  palette: {} as { workspace?: { canCreate: boolean } },
  /** How a worker's page opens chats. */
  adapter: null as ConversationAdapter | null,
  traces: 0,
  /** How the chat's composer reports what is written. */
  setDraftText: (_id: string, _text: string): void => {},
  /** The window turns into another one. */
  become: vi.fn(),
}))
vi.mock('@/lib/chat-window-target', async (original) => ({
  ...(await original<object>()),
  becomeWindow: mocks.become,
}))

/** The pane's own controls: what can't open beside, and "Close others". */
function PaneControls() {
  const actions = usePaneActions()
  return (
    <button
      type="button"
      data-open={actions?.openScreens.join(' ')}
      disabled={!actions?.closeOthers}
      onClick={() => actions?.closeOthers?.()}
    >
      close others
    </button>
  )
}

// The app around one chat, with the pages and the engine left out.
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: vi.fn(),
}))
vi.mock('@/hooks/use-tab-limit', () => ({ useTabLimit: () => 5 }))
vi.mock('@/lib/telemetry', () => ({ trackScreens: vi.fn() }))
vi.mock('@/components/chat/ChatPanel', () => ({
  ChatPanel: ({
    conversationId,
    onRequestClose,
  }: {
    conversationId?: string
    onRequestClose?: () => void
  }) => {
    const { openConversation, openConversationInPanel, setDraftText } =
      useConversationsCtx()
    mocks.setDraftText = setDraftText
    return (
      <div data-chat={conversationId ?? 'list'} data-closes={!!onRequestClose}>
        <button type="button" onClick={() => openConversation('other')}>
          link
        </button>
        <button type="button" onClick={() => openConversationInPanel('side')}>
          side chat
        </button>
        <PaneControls />
      </div>
    )
  },
}))
vi.mock('@/components/EmailPrompt', () => ({
  EmailPrompt: () => <div data-email-prompt="" />,
}))
vi.mock('@/components/onboarding/OnboardingWizard', () => ({
  OnboardingWizardHost: () => <div data-onboarding="" />,
}))
vi.mock('@/components/PaletteHost', () => ({
  PaletteHost: (props: typeof mocks.palette) => {
    mocks.palette = props
    return null
  },
}))
vi.mock('@/lib/ui-loader', () => ({
  startUiLoader: (
    _client: unknown,
    _api: unknown,
    adapter: ConversationAdapter,
  ) => {
    mocks.adapter = adapter
    return () => {}
  },
}))
vi.mock('@/components/engine/EngineHost', async (original) => ({
  ...(await original<typeof import('@/components/engine/EngineHost')>()),
  EngineHost: () => null,
}))
vi.mock('@/components/EngineDisconnectOverlay', () => ({
  EngineDisconnectOverlay: () => null,
}))
vi.mock('@/components/ConnectionNotice', () => ({
  ConnectionNotice: () => null,
}))
vi.mock('@/pages/Configuration', () => ({ Configuration: () => null }))
vi.mock('@/pages/TracesV2', () => ({
  TracesV2: () => {
    mocks.traces += 1
    return (
      <div data-traces="">
        <PaneControls />
      </div>
    )
  },
}))
vi.mock('@/pages/Workers', () => ({
  Workers: () => <div data-workers="" />,
}))

const call = vi.fn()
const runtime = Promise.resolve({ client: {}, api: {} } as never)
let host: HTMLElement
let root: Root

/** The page's own clock, a moment on; for what must not have happened. */
const moment = () => act(async () => vi.advanceTimersByTimeAsync(1_000))
/** As soon as it is so. */
const until = async (check: () => void) => {
  for (let tries = 0; ; tries += 1) {
    try {
      check()
      return
    } catch (error) {
      if (tries === 100) throw error
    }
    await act(async () => vi.advanceTimersByTimeAsync(10))
  }
}

async function boot(hash: string) {
  window.history.replaceState(null, '', `/${hash}`)
  setChatWindowSessionForTests(undefined)
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <App injectableUiRuntime={runtime} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
  await until(() => expect(chats()).not.toEqual([]))
  await moment()
}
const chats = () =>
  [...host.querySelectorAll<HTMLElement>('[data-chat]')].map(
    (node) => node.dataset.chat,
  )
const layoutCalls = () =>
  call.mock.calls.filter(([fn]) => String(fn).startsWith('ade::workspace::'))
const press = (label: string) =>
  act(async () => {
    const found = [...host.querySelectorAll('button')].find(
      (candidate) => candidate.textContent === label,
    )
    found?.click()
    await vi.advanceTimersByTimeAsync(1_000)
  })

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      // A desktop, holding still.
      matches: /prefers-reduced-motion|min-width/.test(query),
    }),
  )
  HTMLElement.prototype.scrollTo = vi.fn()
  localStorage.clear()
  sessionStorage.clear()
  mocks.traces = 0
  mocks.become.mockReset()
  call.mockReset().mockImplementation(async (fn: string) =>
    fn === 'ade::workspace::get'
      ? {
          value: {
            tabs: [{ id: 't', columns: 2, screens: ['chat', 'traces'] }],
            activeTabId: 't',
          },
        }
      : {},
  )
  vi.mocked(getIiiClient).mockResolvedValue({
    call,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
    browserId: 'b',
  } as never)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatWindowSessionForTests(null)
  window.history.replaceState(null, '', '/')
  window.name = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe("the app in a chat's own window", () => {
  it('is the chat alone, and leaves the shared layout alone', async () => {
    await boot('#/chat/s%2F1')
    expect(chatWindowSession()).toBe('s/1')
    expect(chats()).toEqual(['s/1'])
    // Nothing else to close it by than the window itself.
    expect(host.querySelector<HTMLElement>('[data-chat]')?.dataset.closes).toBe(
      'false',
    )
    for (const gone of [
      'header',
      '[data-traces]',
      '[data-email-prompt]',
      '[data-onboarding]',
    ])
      expect(host.querySelector(gone)).toBeNull()
    expect(layoutCalls()).toEqual([])
  })

  it('opens a side chat and a page beside it, still in this window', async () => {
    await boot('#/chat/s_1')
    await press('side chat')
    expect(chats()).toEqual(['s_1', 'side'])
    await act(async () => {
      requestScreenOpen({ screen: 'traces' } as never)
    })
    await until(() =>
      expect(host.querySelector('[data-traces]')).not.toBeNull(),
    )
    expect(chats()).toContain('s_1')
    expect(layoutCalls()).toEqual([])
  })

  const openScreen = (screen: string) =>
    act(async () => {
      requestScreenOpen({ screen } as never)
      await vi.advanceTimersByTimeAsync(1_000)
    })

  it('never draws the shared layout, which this browser keeps a copy of', async () => {
    localStorage.setItem(
      'iii-workspace-tabs',
      JSON.stringify({
        tabs: [{ id: 't', columns: 1, screens: ['traces'] }],
        activeTabId: 't',
      }),
    )
    await boot('#/chat/s_1')
    expect(mocks.traces).toBe(0)
  })

  it('has one workspace, without a chat list to put beside the chat', async () => {
    await boot('#/chat/s_1')
    expect(mocks.palette.workspace?.canCreate).toBe(false)
    const controls = host.querySelector<HTMLElement>('[data-open]')
    expect(controls?.dataset.open?.split(' ')).toEqual(['chat:s_1', 'chat'])
    // Whoever asks for the chat pane gets this chat.
    await openScreen('chat')
    expect(chats()).toEqual(['s_1'])
  })

  it('closes what is beside the chat, never the chat', async () => {
    await boot('#/chat/s_1')
    await openScreen('traces')
    await until(() =>
      expect(host.querySelector('[data-traces]')).not.toBeNull(),
    )
    const closeOthers = (pane: string) =>
      host.querySelector<HTMLButtonElement>(`${pane} button[data-open]`)
    expect(closeOthers('[data-traces]')?.disabled).toBe(true)
    await act(async () => {
      closeOthers('[data-chat]')?.click()
    })
    await until(() => expect(host.querySelector('[data-traces]')).toBeNull())
    expect(chats()).toEqual(['s_1'])
  })

  it('puts a chat started from it beside it', async () => {
    await boot('#/chat/s_1')
    let id: string | undefined
    await act(async () => {
      id = mocks.adapter?.openDraft?.({ text: 'Look into this' })
    })
    await until(() => expect(chats()).toEqual(['s_1', id]))
    // Also when it is asked for by its id: it has no address yet.
    await act(async () => mocks.adapter?.selectConversation(id ?? ''))
    await moment()
    expect(mocks.become).not.toHaveBeenCalled()
    expect(chats()).toEqual(['s_1', id])
  })

  it('goes to another chat at its address, and shows a page beside', async () => {
    await boot('#/chat/s_1')
    await press('link')
    expect(mocks.become).toHaveBeenLastCalledWith('#/chat/other')
    expect(chats()).toEqual(['s_1'])
    await act(async () => {
      window.location.hash = '#/workers'
    })
    await until(() =>
      expect(host.querySelector('[data-workers]')).not.toBeNull(),
    )
    expect(chats()).toEqual(['s_1'])
    expect(window.location.hash).toBe('#/chat/s_1')
  })

  it('saves what was written before it goes anywhere', async () => {
    const session = {
      session_id: 's_1',
      title: 'Fix the parser',
      description: '',
      status: 'idle',
      metadata: {},
      created_at: 1,
      updated_at: 1,
      message_count: 1,
    }
    call.mockImplementation(async (fn: string) =>
      fn === 'engine::workers::list'
        ? { workers: [{ name: 'session-manager', status: 'connected' }] }
        : fn === 'session::list'
          ? { sessions: [session] }
          : {},
    )
    vi.mocked(getIiiClient).mockResolvedValue({
      ...(await getIiiClient()),
      addConnectionStateListener: (listener: (state: string) => void) => {
        listener('connected')
        return () => {}
      },
    } as never)
    await boot('#/chat/s_1')
    const drafts = () =>
      call.mock.calls.filter(([fn]) => fn === 'session::set-draft')
    let before = -1
    await act(async () => {
      mocks.setDraftText('s_1', 'half a sent')
      await leaveWindow(() => {
        before = drafts().length
      })
    })
    expect(before).toBe(1)
    expect(drafts()[0][1]).toEqual({ session_id: 's_1', draft: 'half a sent' })
  })

  it('goes on as the main window for a new chat', async () => {
    await boot('#/chat/s_1')
    await act(async () => {
      window.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'O',
          code: 'KeyO',
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
        }),
      )
    })
    expect(mocks.become).toHaveBeenLastCalledWith('#/', {
      kind: 'dialog',
      dialog: 'new-chat',
    })
  })
})

it('a main window has its header and the shared layout, as before', async () => {
  await boot('')
  expect(chats()).toEqual(['list'])
  expect(host.querySelector('[data-traces]')).not.toBeNull()
  expect(host.querySelector('header')).not.toBeNull()
  expect(host.querySelector('[data-onboarding]')).not.toBeNull()
  expect(layoutCalls().map(([fn]) => fn)).toContain('ade::workspace::get')
})

it("a main window that was a chat's a moment ago opens what it left for it", async () => {
  const shown = vi.fn()
  const stop = onChatDialogRequest(shown)
  sessionStorage.setItem(
    'iii-chat-window-next',
    JSON.stringify({ kind: 'dialog', dialog: 'add-project' }),
  )
  await boot('')
  expect(shown).toHaveBeenCalledExactlyOnceWith('add-project')
  stop()
})
