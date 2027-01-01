// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import * as decisionHost from '@/components/chat/decision/host'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { PageHeader } from '@/components/ui/PageChrome'
import type {
  ConfigFormProps,
  ConsoleApi,
  DecisionChatHandle,
  SetupFn,
  UiAssetRef,
  UiAssetsEvent,
} from '../types/injectable-ui'
import {
  markComposerUsed,
  onComposerInsert,
  registerComposer,
} from './composer-insert'
import type { EngineConnectionInfo, IiiClient } from './iii-client'
import {
  getPanelContext,
  resetPanelContextForTests,
  subscribeScreenOpen,
} from './panel-context'
import {
  type ConversationAdapter,
  ON_ASSETS_CHANGED_FN,
  startUiLoader,
  UI_ASSETS_FN,
} from './ui-loader'
import {
  getExtConfigForm,
  getExtMessageBlockRenderers,
  getExtObserverActivityRenderers,
  getExtPage,
  getExtProviderConfigForm,
  getUiAssetsStatus,
  getWorkerPagesOff,
  setUiAssetsStatus,
} from './ui-slots'

const wakeLockMocks = vi.hoisted(() => ({ acquire: vi.fn() }))
vi.mock('./screen-wake-lock', () => ({
  acquireScreenWakeLock: wakeLockMocks.acquire,
}))

type UiModule = { default?: SetupFn }

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise
    reject = rejectPromise
  })
  return { promise, reject, resolve }
}

function setupForm(label: string): UiModule {
  return {
    default(host) {
      host.configForms.register('llm-router', () => <p>{label}</p>)
      host.providerConfigForms.register('openai-codex', () => (
        <p>{label} provider</p>
      ))
    },
  }
}

function setupObserverRenderer(label: string): UiModule {
  return {
    default(host) {
      host.observerRenderers.register({
        id: `cron-${label}`,
        isMatch: (functionId) => functionId === 'cron::on-tick',
        tryRender: () => <p>{label}</p>,
      })
    },
  }
}

function setupConfiguredPage(): UiModule {
  return {
    default(host) {
      host.pages.register({
        id: 'configured-page',
        title: 'Configured page',
        configurationId: 'browser',
        render: () => <PageHeader title="Configured page" />,
      })
    },
  }
}

function createHarness({
  conversationAdapter = {
    selectConversation: vi.fn(),
    openConversation: vi.fn(),
    openDraft: vi.fn(),
    composerModel: vi.fn(() => null),
    startChat: vi.fn(async () => 'chat-1'),
  },
  importModule = vi.fn(async () => setupForm('default')),
  manifest = Promise.resolve({ disabled: false }),
  serve,
  call = vi.fn(async (_id: string, payload?: { path?: string }) =>
    serve && payload?.path !== undefined ? serve(payload.path) : manifest,
  ),
  connection,
  assetsViaEngine = serve ? true : undefined,
}: {
  conversationAdapter?: ConversationAdapter
  importModule?: (url: string) => Promise<UiModule>
  manifest?: Promise<{ disabled: boolean }>
  /** Reads assets over the engine, as a saved engine's are, instead of `/ui`. */
  serve?: (path: string) => { content: string } | Promise<{ content: string }>
  call?: (functionId: string, payload?: { path?: string }) => Promise<unknown>
  /** Set: addresses resolve as in production, with no `baseUrl` over them. */
  connection?: EngineConnectionInfo
  assetsViaEngine?: boolean
} = {}) {
  let handler: ((payload: UiAssetsEvent) => void | Promise<void>) | undefined
  const offHandler = vi.fn()
  const offObserver = vi.fn()
  const client = {
    browserId: 'test-browser',
    connection,
    call,
    on: vi.fn((functionId, nextHandler) => {
      expect(functionId).toBe(UI_ASSETS_FN)
      handler = nextHandler
      return offHandler
    }),
    observe: vi.fn((source, target, options) => {
      expect(source).toBe(ON_ASSETS_CHANGED_FN)
      expect(target).toBe(`${UI_ASSETS_FN}::test-browser`)
      // One event at a time, in the order the asset queue sends them.
      expect(options).toEqual({ max_in_flight: 1 })
      return offObserver
    }),
  } as unknown as IiiClient
  const api = {
    iii: client,
    components: {},
    tokens: [],
    uiClasses: {} as ConsoleApi['uiClasses'],
    useTheme: () => 'light',
    useConfirm: () => ({ confirm: async () => true, dialog: null }),
  } as ConsoleApi
  const stop = startUiLoader(client, api, conversationAdapter, {
    ...(connection ? {} : { baseUrl: new URL('http://console.test/base/') }),
    importModule,
    assetsViaEngine,
  })
  return {
    emit(payload: UiAssetsEvent) {
      if (!handler) throw new Error('asset handler was not registered')
      return handler(payload)
    },
    offHandler,
    offObserver,
    client,
    stop,
  }
}

function renderCurrentForm(): string {
  const registration = getExtConfigForm('llm-router')
  if (!registration) return ''
  const props: ConfigFormProps = {
    id: 'llm-router',
    schema: null,
    value: {},
    onChange: vi.fn(),
  }
  return renderToStaticMarkup(<registration.component {...props} />)
}

afterEach(() => {
  setUiAssetsStatus('unavailable')
  vi.restoreAllMocks()
  wakeLockMocks.acquire.mockReset()
})

describe('extension screen leases', () => {
  it.each(['stop', 'delete', 'replace'] as const)(
    'blocks new leases before %s cleanup and drains registrations made during teardown',
    async (action) => {
      const order: string[] = []
      const release = vi.fn(() => {
        order.push('lease')
      })
      wakeLockMocks.acquire.mockReturnValue(release)
      const teardown = vi.fn()
      const harness = createHarness({
        importModule: vi
          .fn()
          .mockResolvedValueOnce({
            default: ((host) => {
              host.screen?.keepAwake()
              return () => {
                order.push('teardown')
                host.screen?.keepAwake()
                // Registrations added after the cleanup snapshot still need
                // their own cleanup pass; they must not outlive this script.
                host.configForms.register('teardown-only', () => (
                  <p>temporary</p>
                ))
                teardown()
              }
            }) satisfies SetupFn,
          })
          .mockResolvedValue({ default: () => undefined }),
      })
      harness.emit({
        op: 'sync',
        assets: [{ path: 'voice/page.js', kind: 'script', hash: 'one' }],
      })
      await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
      if (action === 'stop') harness.stop()
      else if (action === 'delete') {
        harness.emit({
          op: 'delete',
          path: 'voice/page.js',
        })
      } else {
        harness.emit({
          op: 'set',
          asset: { path: 'voice/page.js', kind: 'script', hash: 'two' },
        })
      }
      await vi.waitFor(() => expect(teardown).toHaveBeenCalledTimes(1))
      expect(wakeLockMocks.acquire).toHaveBeenCalledTimes(1)
      expect(release).toHaveBeenCalledTimes(1)
      expect(order).toEqual(['teardown', 'lease'])
      expect(getExtConfigForm('teardown-only')).toBeUndefined()
      harness.stop()
    },
  )

  it('blocks reacquisition while cleaning up a failed setup', async () => {
    let keepAwake: (() => () => void) | undefined
    const release = vi.fn(() => {
      keepAwake?.()
    })
    wakeLockMocks.acquire.mockReturnValue(release)
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const harness = createHarness({
      importModule: async () => ({
        default(host) {
          keepAwake = host.screen?.keepAwake
          host.screen?.keepAwake()
          throw new Error('setup failed')
        },
      }),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'voice/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(error).toHaveBeenCalledTimes(1))
    expect(release).toHaveBeenCalledTimes(1)
    keepAwake?.()()
    expect(wakeLockMocks.acquire).toHaveBeenCalledTimes(1)
    harness.stop()
  })

  it('releases unfinished activities on dispose without retaining finished leases', async () => {
    const finished = vi.fn()
    const unfinished = vi.fn()
    let keepAwake: (() => () => void) | undefined
    wakeLockMocks.acquire
      .mockReturnValueOnce(finished)
      .mockReturnValueOnce(unfinished)
    const harness = createHarness({
      importModule: async () => ({
        default(host) {
          keepAwake = host.screen?.keepAwake
          host.screen?.keepAwake()()
          host.screen?.keepAwake()
        },
      }),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'voice/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(finished).toHaveBeenCalledTimes(1))
    expect(unfinished).not.toHaveBeenCalled()
    harness.stop()
    expect(finished).toHaveBeenCalledTimes(1)
    expect(unfinished).toHaveBeenCalledTimes(1)
    keepAwake?.()()
    expect(wakeLockMocks.acquire).toHaveBeenCalledTimes(2)
  })
})

describe('injectable UI loader readiness', () => {
  it('stays loading until the initial sync is fully applied', async () => {
    const candidate = deferred<UiModule>()
    const harness = createHarness({ importModule: () => candidate.promise })

    expect(getUiAssetsStatus()).toBe('loading')
    harness.emit({
      op: 'sync',
      assets: [{ path: 'llm-router/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(renderCurrentForm()).toBe(''))
    expect(getUiAssetsStatus()).toBe('loading')

    candidate.resolve(setupForm('custom form'))
    await vi.waitFor(() => {
      expect(getUiAssetsStatus()).toBe('ready')
      expect(renderCurrentForm()).toContain('custom form')
      expect(getExtProviderConfigForm('openai-codex')).toBeDefined()
    })

    harness.stop()
    expect(renderCurrentForm()).toBe('')
    expect(getExtProviderConfigForm('openai-codex')).toBeUndefined()
  })

  it('falls back when injectable UI is disabled', async () => {
    const harness = createHarness({
      manifest: Promise.resolve({ disabled: true }),
    })

    expect(getUiAssetsStatus()).toBe('loading')
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('unavailable'))

    harness.stop()
  })
})

describe('host.panels.open in the isolated #/worker shell', () => {
  function setupTwoPages(): UiModule {
    return {
      default(host) {
        host.pages.register({ id: 'board', title: 'Board', render: () => null })
        host.pages.register({
          id: 'ticket',
          title: 'Ticket',
          render: () => null,
        })
        host.panels.open({ pageId: 'board', context: { selected: 'b-1' } })
        host.panels.open({ pageId: 'ticket', context: { id: 't-1' } })
      },
    }
  }

  // Only the two members of `window` that `panels.open` reads.
  function stubWindow(hash: string) {
    const open = vi.fn()
    vi.stubGlobal('window', { location: { hash }, open })
    return open
  }

  it('delivers context in place for the page on screen and opens other pages in a new tab', async () => {
    resetPanelContextForTests()
    const open = stubWindow('#/worker/kanban/board')
    const harness = createHarness({
      importModule: vi.fn(async () => setupTwoPages()),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'kanban/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(getExtPage('ticket')).toBeDefined())

    expect(getPanelContext('board')?.context).toEqual({ selected: 'b-1' })
    expect(getPanelContext('ticket')).toBeUndefined()
    expect(open).toHaveBeenCalledWith(
      '#/worker/kanban/ticket?context=%7B%22id%22%3A%22t-1%22%7D',
      '_blank',
    )

    harness.stop()
    vi.unstubAllGlobals()
  })

  it('places every page in the workspace outside the isolated shell', async () => {
    resetPanelContextForTests()
    const open = stubWindow('#/')
    const harness = createHarness({
      importModule: vi.fn(async () => setupTwoPages()),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'kanban/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(getExtPage('ticket')).toBeDefined())

    expect(open).not.toHaveBeenCalled()
    expect(getPanelContext('ticket')?.context).toEqual({ id: 't-1' })

    harness.stop()
    vi.unstubAllGlobals()
  })
})

describe('host.panels.openScreen', () => {
  // Same window stub as above: `openScreen` reads only the location hash.
  async function loadHost(hash: string) {
    vi.stubGlobal('window', { location: { hash }, open: vi.fn() })
    let captured: Parameters<SetupFn>[0] | undefined
    const harness = createHarness({
      importModule: vi.fn(async () => ({
        default(host: Parameters<SetupFn>[0]) {
          captured = host
        },
      })),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'learn-iii/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(captured).toBeDefined())
    return { host: captured as Parameters<SetupFn>[0], harness }
  }

  it('hands a built-in screen and its placement to the workspace', async () => {
    resetPanelContextForTests()
    const opened = vi.fn()
    subscribeScreenOpen(opened)
    const { host, harness } = await loadHost('#/')

    const request = {
      screen: 'traces',
      relativeTo: 'ext:learn-iii',
      direction: 'right' as const,
      sizes: [0.3, 0.4, 0.3],
    }
    host.panels.openScreen(request)
    expect(opened).toHaveBeenCalledWith(request)

    expect(() => host.panels.openScreen({ screen: 'nope' })).toThrow(
      /unknown screen/,
    )
    expect(() =>
      host.panels.openScreen({ screen: 'traces', relativeTo: 'nope' }),
    ).toThrow(/unknown relativeTo/)
    expect(opened).toHaveBeenCalledTimes(1)

    harness.stop()
    vi.unstubAllGlobals()
  })

  it('places nothing in the isolated #/worker shell, which has no workspace', async () => {
    resetPanelContextForTests()
    const opened = vi.fn()
    subscribeScreenOpen(opened)
    const { host, harness } = await loadHost('#/worker/learn-iii/tour')

    host.panels.openScreen({ screen: 'traces' })
    expect(opened).not.toHaveBeenCalled()

    harness.stop()
    vi.unstubAllGlobals()
  })
})

describe('host.chat decision chats', () => {
  const request = {
    key: 'source/question',
    sessionId: 'source',
    kind: 'question' as const,
    title: 'Side chat · Source',
    createdAt: '2026-11-22T12:00:00Z',
    questionId: 'question',
    questions: [
      {
        header: 'Scope',
        question: 'Which scope?',
        options: [{ label: 'Current release' }],
      },
    ],
    onUseAnswer: vi.fn(),
  }

  async function loadHost() {
    let captured: Parameters<SetupFn>[0] | undefined
    const harness = createHarness({
      importModule: vi.fn(async () => ({
        default(host: Parameters<SetupFn>[0]) {
          captured = host
        },
      })),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'control-plane/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(captured).toBeDefined())
    return { host: captured as Parameters<SetupFn>[0], harness }
  }

  it('delegates open and rebind and detaches both handles on script unload', async () => {
    const openedDetach = vi.fn()
    const reboundDetach = vi.fn()
    const opened = {
      update: vi.fn(),
      detach: openedDetach,
      close: vi.fn(),
    }
    const rebound = {
      update: vi.fn(),
      detach: reboundDetach,
      close: vi.fn(),
    }
    const openDecisionChat = vi.fn(async () => opened)
    const rebindDecisionChat = vi.fn(async () => rebound)
    vi.spyOn(decisionHost, 'decisionChatCapabilities').mockReturnValue({
      openDecisionChat,
      rebindDecisionChat,
    })
    const { host, harness } = await loadHost()

    await expect(host.chat.openDecisionChat?.(request)).resolves.toBe(opened)
    await expect(host.chat.rebindDecisionChat?.(request)).resolves.toBe(rebound)
    expect(openDecisionChat).toHaveBeenCalledWith(request)
    expect(rebindDecisionChat).toHaveBeenCalledWith(request)

    harness.stop()
    expect(openedDetach).toHaveBeenCalledOnce()
    expect(reboundDetach).toHaveBeenCalledOnce()
  })

  it('detaches a pending rebind that resolves after its script was disposed', async () => {
    const pending = deferred<DecisionChatHandle>()
    vi.spyOn(decisionHost, 'decisionChatCapabilities').mockReturnValue({
      openDecisionChat: vi.fn(),
      rebindDecisionChat: vi.fn(() => pending.promise),
    })
    const { host, harness } = await loadHost()
    const rebound = host.chat.rebindDecisionChat?.(request)
    harness.stop()

    const handle = {
      update: vi.fn(),
      detach: vi.fn(),
      close: vi.fn(),
    }
    pending.resolve(handle)
    await expect(rebound).resolves.toBe(handle)
    expect(handle.detach).toHaveBeenCalledOnce()
  })
})

describe('host.chat.registerMessageBlockRenderer', () => {
  it('validates the tag, scopes the render and disposes with the script', async () => {
    let host: Parameters<SetupFn>[0] | undefined
    const harness = createHarness({
      importModule: vi.fn(async () => ({
        default(next: Parameters<SetupFn>[0]) {
          host = next
        },
      })),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'workflow/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(host).toBeDefined())
    const chat = (host as Parameters<SetupFn>[0]).chat
    const Block = ({ body }: { body: string }) => <pre>{body}</pre>

    for (const tag of ['Workflow', '1x', 'a b', '', 7]) {
      expect(() =>
        chat.registerMessageBlockRenderer({
          tag: tag as string,
          render: Block,
        }),
      ).toThrow(/registerMessageBlockRenderer/)
    }
    expect(() =>
      chat.registerMessageBlockRenderer({
        tag: 'workflow_input',
      } as unknown as Parameters<typeof chat.registerMessageBlockRenderer>[0]),
    ).toThrow(/render/)
    expect(getExtMessageBlockRenderers().size).toBe(0)

    chat.registerMessageBlockRenderer({ tag: 'workflow_input', render: Block })
    const registered = getExtMessageBlockRenderers().get('workflow_input')
    expect(registered).toMatchObject({
      scope: 'workflow',
      path: 'workflow/page.js',
    })
    const Render = registered?.render ?? (() => null)
    expect(
      renderToStaticMarkup(
        <Render tag="workflow_input" attributes={{}} body="42" />,
      ),
    ).toMatch(/data-iii-ui="workflow".*<pre>42<\/pre>/)

    harness.stop()
    expect(getExtMessageBlockRenderers().size).toBe(0)
  })
})

describe('host.chat.compose', () => {
  async function loadHost(hash: string) {
    vi.stubGlobal('window', { location: { hash }, open: vi.fn() })
    let captured: Parameters<SetupFn>[0] | undefined
    const harness = createHarness({
      importModule: vi.fn(async () => ({
        default(host: Parameters<SetupFn>[0]) {
          captured = host
        },
      })),
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'ide/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(captured).toBeDefined())
    return { host: captured as Parameters<SetupFn>[0], harness }
  }

  it('hands a reference to the one chat open, and only to it', async () => {
    resetPanelContextForTests()
    const opened = vi.fn()
    subscribeScreenOpen(opened)
    const { host, harness } = await loadHost('#/')
    const off = registerComposer('only')
    const seen: string[] = []
    const offInsert = onComposerInsert(
      (insert) => seen.push(insert.text),
      'only',
    )

    const result = host.chat.compose({
      text: '#file(/repo/a.ts:1-2)',
      inline: true,
      beside: 'ext:ide',
      ifUnambiguous: true,
    })
    expect(result).toBe('composed')
    expect(seen).toEqual(['#file(/repo/a.ts:1-2)'])
    // A chat is already open: nothing new is placed.
    expect(opened).not.toHaveBeenCalled()

    offInsert()
    off()
    harness.stop()
    vi.unstubAllGlobals()
  })

  it('leaves the draft alone when several chats are open and the caller must not guess', async () => {
    const { host, harness } = await loadHost('#/')
    const offA = registerComposer('a')
    const offB = registerComposer('b')
    const seen: string[] = []
    const offInsertA = onComposerInsert(
      (insert) => seen.push(`a:${insert.text}`),
      'a',
    )
    const offInsertB = onComposerInsert(
      (insert) => seen.push(`b:${insert.text}`),
      'b',
    )

    expect(
      host.chat.compose({ text: 'ref', inline: true, ifUnambiguous: true }),
    ).toBe('ambiguous')
    expect(seen).toEqual([])

    // A caller that lets the console choose: one chat, the one used last.
    markComposerUsed('b')
    expect(host.chat.compose({ text: 'pick' })).toBe('composed')
    expect(seen).toEqual(['b:pick'])

    offInsertA()
    offInsertB()
    offA()
    offB()
    harness.stop()
    vi.unstubAllGlobals()
  })

  it('sends a card answer into its own chat, not the one used last', async () => {
    const { host, harness } = await loadHost('#/')
    const offA = registerComposer('a', 'session-a')
    const offB = registerComposer('b', 'session-b')
    const seen: string[] = []
    const offInsertA = onComposerInsert(
      (insert) => seen.push(`a:${insert.text}:${insert.submit}`),
      'a',
    )
    const offInsertB = onComposerInsert(
      (insert) => seen.push(`b:${insert.text}:${insert.submit}`),
      'b',
    )

    // The person last typed in chat B; the card in chat A answers.
    markComposerUsed('b')
    expect(
      host.chat.compose({
        text: 'Q: yes',
        submit: true,
        sessionId: 'session-a',
      }),
    ).toBe('composed')
    expect(seen).toEqual(['a:Q: yes:true'])

    // A chat whose composer is not mounted takes nothing, and no other
    // chat does either.
    expect(
      host.chat.compose({
        text: 'Q: no',
        submit: true,
        sessionId: 'session-c',
      }),
    ).toBe('unavailable')
    expect(seen).toEqual(['a:Q: yes:true'])

    offInsertA()
    offInsertB()
    offA()
    offB()
    harness.stop()
    vi.unstubAllGlobals()
  })

  it('still knows the chat used last after its composer was replaced', async () => {
    const { host, harness } = await loadHost('#/')
    const offX = registerComposer('x')
    const offY = registerComposer('y')
    markComposerUsed('y')
    markComposerUsed('x')
    offX()
    const offReplaced = registerComposer('x')
    const seen: string[] = []
    const offs = ['x', 'y'].map((id) =>
      onComposerInsert((insert) => seen.push(`${id}:${insert.text}`), id),
    )

    host.chat.compose({ text: 'pick' })
    expect(seen).toEqual(['x:pick'])

    for (const off of [...offs, offReplaced, offY]) off()
    harness.stop()
    vi.unstubAllGlobals()
  })

  it('opens the chat beside the caller when the workspace shows none', async () => {
    resetPanelContextForTests()
    const opened = vi.fn()
    subscribeScreenOpen(opened)
    const { host, harness } = await loadHost('#/')

    expect(
      host.chat.compose({
        text: 'ref',
        beside: 'ext:ide',
        ifUnambiguous: true,
      }),
    ).toBe('composed')
    expect(opened).toHaveBeenCalledWith({
      screen: 'chat',
      relativeTo: 'ext:ide',
      direction: 'right',
      sizes: [2, 1],
    })
    // Held for the chat that is opening (drained a microtask after the
    // composer subscribes, so all of its listeners get it).
    const seen: string[] = []
    const off = onComposerInsert((insert) => seen.push(insert.text))
    await Promise.resolve()
    off()
    expect(seen).toEqual(['ref'])

    harness.stop()
    vi.unstubAllGlobals()
  })

  it('places no chat in the isolated #/worker shell', async () => {
    resetPanelContextForTests()
    const opened = vi.fn()
    subscribeScreenOpen(opened)
    const { host, harness } = await loadHost('#/worker/ide')

    host.chat.compose({ text: 'ref', beside: 'ext:ide' })
    expect(opened).not.toHaveBeenCalled()
    // Drain what was held so it cannot reach a later test's composer.
    const off = onComposerInsert(() => {})
    await Promise.resolve()
    off()

    harness.stop()
    vi.unstubAllGlobals()
  })
})

describe('injectable page configuration metadata', () => {
  it('provides the page configuration id to console-owned header chrome', async () => {
    const harness = createHarness({
      importModule: vi.fn(async () => setupConfiguredPage()),
    })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'browser/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(getExtPage('configured-page')).toBeDefined())

    const page = getExtPage('configured-page')
    if (!page) throw new Error('configured page was not registered')
    const RegisteredPage = page.render
    const markup = renderToStaticMarkup(
      <TooltipProvider>
        <RegisteredPage
          panelSide="left"
          tabId="tab-1"
          paneId="tab-1:pane:0"
          visible
        />
      </TooltipProvider>,
    )
    expect(markup).toContain('aria-label="Settings"')

    harness.stop()
  })
})

describe('injectable UI script updates', () => {
  it('keeps the last good form until its replacement finishes setup', async () => {
    const candidate = deferred<UiModule>()
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockResolvedValueOnce(setupForm('old form'))
      .mockImplementationOnce(() => candidate.promise)
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const harness = createHarness({ importModule })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'llm-router/page.js', kind: 'script', hash: 'old' }],
    })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('old form'))

    harness.emit({
      op: 'set',
      asset: { path: 'llm-router/page.js', kind: 'script', hash: 'new' },
    })
    await vi.waitFor(() => expect(importModule).toHaveBeenCalledTimes(2))
    expect(renderCurrentForm()).toContain('old form')

    candidate.resolve(setupForm('new form'))
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('new form'))
    expect(warn).not.toHaveBeenCalled()

    harness.stop()
  })

  it('retains the last good form when a replacement fails', async () => {
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockResolvedValueOnce(setupForm('old form'))
      .mockRejectedValueOnce(new Error('broken module'))
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const harness = createHarness({ importModule })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'llm-router/page.js', kind: 'script', hash: 'old' }],
    })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('old form'))

    harness.emit({
      op: 'set',
      asset: { path: 'llm-router/page.js', kind: 'script', hash: 'broken' },
    })
    await vi.waitFor(() => expect(error).toHaveBeenCalledTimes(1))
    expect(renderCurrentForm()).toContain('old form')

    harness.stop()
  })

  it('hot-reloads observer renderers atomically and cleans them up on stop', async () => {
    const candidate = deferred<UiModule>()
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockResolvedValueOnce(setupObserverRenderer('old'))
      .mockImplementationOnce(() => candidate.promise)
    const harness = createHarness({ importModule })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'cron/page.js', kind: 'script', hash: 'old' }],
    })
    await vi.waitFor(() =>
      expect(
        getExtObserverActivityRenderers().map(({ renderer }) => renderer.id),
      ).toEqual(['cron-old']),
    )

    harness.emit({
      op: 'set',
      asset: { path: 'cron/page.js', kind: 'script', hash: 'new' },
    })
    await vi.waitFor(() => expect(importModule).toHaveBeenCalledTimes(2))
    expect(
      getExtObserverActivityRenderers().map(({ renderer }) => renderer.id),
    ).toEqual(['cron-old'])

    candidate.resolve(setupObserverRenderer('new'))
    await vi.waitFor(() =>
      expect(
        getExtObserverActivityRenderers().map(({ renderer }) => renderer.id),
      ).toEqual(['cron-new']),
    )

    harness.stop()
    expect(getExtObserverActivityRenderers()).toEqual([])
  })
})

describe('worker pages at startup', () => {
  const hinted = () =>
    Array.from(
      document.head.querySelectorAll<HTMLLinkElement>(
        'link[rel="modulepreload"]',
      ),
      (link) => link.href.replace('http://console.test/base/ui/', ''),
    )
  const page = (id: string, by: string): UiModule => ({
    default(host) {
      host.pages.register({ id, title: by, render: () => null })
    },
  })

  it('downloads scripts side by side and still sets them up one by one, in order', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const pending = new Map<string, ReturnType<typeof deferred<UiModule>>>()
    const importModule = vi.fn((url: string) => {
      const module = deferred<UiModule>()
      pending.set(new URL(url).pathname.replace('/base/ui/', ''), module)
      return module.promise
    })
    const harness = createHarness({ importModule })
    harness.emit({
      op: 'sync',
      assets: [
        { path: 'a/page.js', kind: 'script', hash: '1' },
        { path: 'a/styles.css', kind: 'style', hash: '2' },
        { path: 'b/heavy.js', kind: 'module', hash: '3' },
        { path: 'b/page.js', kind: 'script', hash: '4' },
        { path: 'c/page.js', kind: 'script', hash: '5' },
      ],
    })

    await vi.waitFor(() => expect(pending.has('a/page.js')).toBe(true))
    // A module waits for the page that wants it: no hint.
    expect(hinted()).toEqual([
      'a/page.js?v=1',
      'b/page.js?v=4',
      'c/page.js?v=5',
    ])
    // Asked for after the sheets, so the first page paints with its own.
    expect(
      Array.from(document.head.querySelectorAll('link'), (link) => link.rel),
    ).toEqual(['stylesheet', ...Array(3).fill('modulepreload')])
    // None runs before the one ahead of it is set up.
    expect(importModule).toHaveBeenCalledTimes(1)

    pending.get('a/page.js')?.resolve(page('shared', 'a'))
    await vi.waitFor(() => expect(pending.has('b/page.js')).toBe(true))
    expect(getExtPage('shared')?.path).toBe('a/page.js')
    expect(importModule).toHaveBeenCalledTimes(2)

    pending.get('b/page.js')?.resolve(page('shared', 'b'))
    await vi.waitFor(() => expect(pending.has('c/page.js')).toBe(true))
    pending.get('c/page.js')?.resolve(page('other', 'c'))
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    // The later path still overrides the earlier one.
    expect(getExtPage('shared')?.path).toBe('b/page.js')
    expect(hinted()).toEqual([])
    harness.stop()
  })

  it('leaves the browser connections for what is not a worker script', async () => {
    const first = deferred<UiModule>()
    const harness = createHarness({ importModule: () => first.promise })
    harness.emit({
      op: 'sync',
      assets: Array.from({ length: 9 }, (_, i) => ({
        path: `w${i}/page.js`,
        kind: 'script' as const,
        hash: '1',
      })),
    })
    await vi.waitFor(() => expect(hinted()).toHaveLength(4))

    // The next one goes out when one is in, or has failed.
    const links = document.head.querySelectorAll('link[rel="modulepreload"]')
    links[1]?.dispatchEvent(new Event('load'))
    links[0]?.dispatchEvent(new Event('error'))
    expect(hinted().slice(4)).toEqual(['w4/page.js?v=1', 'w5/page.js?v=1'])

    first.resolve(page('p', 'p'))
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(hinted()).toEqual([])
    harness.stop()
  })

  it('hints only what a reconnect changed', async () => {
    const second = deferred<UiModule>()
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockResolvedValueOnce(page('a', 'a'))
      .mockResolvedValueOnce(page('b', 'b'))
      .mockImplementationOnce(() => second.promise)
    const harness = createHarness({ importModule })
    const sync = (hash: string) =>
      harness.emit({
        op: 'sync',
        assets: [
          { path: 'a/page.js', kind: 'script', hash: '1' },
          { path: 'b/page.js', kind: 'script', hash },
        ],
      })
    sync('1')
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))

    sync('2')
    await vi.waitFor(() => expect(importModule).toHaveBeenCalledTimes(3))
    expect(hinted()).toEqual(['b/page.js?v=2'])
    second.resolve(page('b', 'b'))
    await vi.waitFor(() => expect(hinted()).toEqual([]))
    harness.stop()
  })
})

describe('module assets (ade::ui::asset kind module)', () => {
  const base = 'http://console.test/base/ui'
  // Lets queued `delete`/`sync` pushes apply; neither has a visible effect.
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

  it('never imports a module at mount', async () => {
    const importModule = vi.fn(async () => ({}))
    const harness = createHarness({ importModule })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'w/heavy.js', kind: 'module', hash: 'one' }],
    })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(importModule).not.toHaveBeenCalled()
    harness.stop()
  })

  it('imports a module on demand, unversioned once it is gone', async () => {
    const heavy: UiModule = {}
    let host: Parameters<SetupFn>[0] | undefined
    let imported: Promise<unknown> | undefined
    const importModule = vi.fn(async (url: string) => {
      if (!url.includes('/page.js')) return heavy
      return {
        default(next: Parameters<SetupFn>[0]) {
          host = next
          imported = next.importModule?.('w/heavy.js')
        },
      }
    })
    const harness = createHarness({ importModule })
    // Listed after the script: its setup still sees the module's hash.
    harness.emit({
      op: 'sync',
      assets: [
        { path: 'w/page.js', kind: 'script', hash: 'one' },
        { path: 'w/heavy.js', kind: 'module', hash: 'one' },
      ],
    })
    await vi.waitFor(() => expect(imported).toBeDefined())
    expect(importModule).toHaveBeenLastCalledWith(`${base}/w/heavy.js?v=one`)
    await expect(imported).resolves.toBe(heavy)

    harness.emit({
      op: 'delete',
      path: 'w/heavy.js',
    })
    await settle()
    await host?.importModule?.('w/heavy.js')
    expect(importModule).toHaveBeenLastCalledWith(`${base}/w/heavy.js`)

    harness.emit({
      op: 'set',
      asset: { path: 'w/heavy.js', kind: 'module', hash: 'two' },
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'w/page.js', kind: 'script', hash: 'one' }],
    })
    await settle()
    await host?.importModule?.('w/heavy.js')
    expect(importModule).toHaveBeenLastCalledWith(`${base}/w/heavy.js`)
    harness.stop()
  })

  it('disposes a script whose path becomes a module', async () => {
    const teardown = vi.fn()
    const harness = createHarness({
      importModule: vi.fn(async () => ({ default: () => teardown })),
    })
    harness.emit({
      op: 'set',
      asset: { path: 'w/heavy.js', kind: 'script', hash: 'one' },
    })
    harness.emit({
      op: 'set',
      asset: { path: 'w/heavy.js', kind: 'module', hash: 'two' },
    })
    await vi.waitFor(() => expect(teardown).toHaveBeenCalledOnce())
    harness.stop()
  })
})

describe('settings forms (ade::ui::asset kind form)', () => {
  const base = 'http://console.test/base/ui'
  const asset = (hash: string) => ({
    path: 'llm-router/settings.js',
    kind: 'form' as const,
    hash,
  })
  const open = async () => await getExtConfigForm('llm-router')?.load?.()

  it('is listed at startup and imported once, when its settings open', async () => {
    const importModule = vi.fn(async () => setupForm('opened'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(getExtConfigForm('llm-router')).toBeDefined()
    expect(importModule).not.toHaveBeenCalled()

    const load = getExtConfigForm('llm-router')?.load
    await expect(Promise.all([load?.(), load?.()])).resolves.toEqual([
      true,
      true,
    ])
    expect(importModule).toHaveBeenCalledExactlyOnceWith(
      `${base}/llm-router/settings.js?v=one`,
    )
    expect(getExtConfigForm('llm-router')?.load).toBeUndefined()
    expect(renderCurrentForm()).toContain('opened')

    await harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')).toBeUndefined(),
    )
    harness.stop()
  })

  it('never waits behind a script, nor is downloaded with the scripts', async () => {
    const page = deferred<UiModule>()
    const harness = createHarness({ importModule: () => page.promise })
    harness.emit({
      op: 'sync',
      assets: [
        { path: 'a/page.js', kind: 'script', hash: 'one' },
        asset('one'),
      ],
    })
    await vi.waitFor(() => expect(getExtConfigForm('llm-router')).toBeDefined())
    const hinted = [
      ...document.head.querySelectorAll<HTMLLinkElement>(
        'link[rel=modulepreload]',
      ),
    ].map((link) => link.href)
    expect(hinted).toEqual([`${base}/a/page.js?v=one`])
    page.resolve({ default: () => undefined })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    harness.stop()
  })

  it('replaces an open form in place and leaves an unopened one alone', async () => {
    const importModule = vi.fn(async (url: string) =>
      setupForm(url.endsWith('three') ? 'new' : 'old'),
    )
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    harness.emit({ op: 'set', asset: asset('two') })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(importModule).not.toHaveBeenCalled()

    await open()
    expect(importModule).toHaveBeenCalledExactlyOnceWith(
      `${base}/llm-router/settings.js?v=two`,
    )
    harness.emit({ op: 'set', asset: asset('three') })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('new'))
    harness.stop()
    expect(getExtConfigForm('llm-router')).toBeUndefined()
  })

  it('says when no form came of it and imports again on the next try', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockRejectedValueOnce(new Error('404'))
      .mockResolvedValueOnce({ default: () => undefined })
      .mockResolvedValue(setupForm('third time'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    await expect(open()).resolves.toBe(false)
    expect(error).toHaveBeenCalledOnce()
    // A script that registers nothing leaves nothing to draw either.
    await expect(open()).resolves.toBe(false)
    await expect(open()).resolves.toBe(true)
    expect(renderCurrentForm()).toContain('third time')
    // An address can stay failed in the browser: each try is a new one.
    expect(importModule.mock.calls.map(([url]) => url)).toEqual([
      `${base}/llm-router/settings.js?v=one`,
      `${base}/llm-router/settings.js?v=one&retry=1`,
      `${base}/llm-router/settings.js?v=one&retry=2`,
    ])
    harness.stop()
  })

  it('takes a new version of a form that failed, without another click', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockRejectedValueOnce(new Error('broken'))
      .mockResolvedValue(setupForm('fixed'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    await expect(open()).resolves.toBe(false)
    harness.emit({ op: 'set', asset: asset('two') })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('fixed'))
    harness.stop()
  })

  it('gives a restarted worker with the same file an address of its own', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockRejectedValueOnce(new Error('404'))
      .mockResolvedValue(setupForm('back'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    const before = getExtConfigForm('llm-router')
    await expect(open()).resolves.toBe(false)
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    harness.emit({ op: 'set', asset: asset('one') })
    await vi.waitFor(() => {
      expect(getExtConfigForm('llm-router')?.load).toBeDefined()
      expect(getExtConfigForm('llm-router')).not.toBe(before)
    })
    await expect(open()).resolves.toBe(true)
    expect(importModule).toHaveBeenLastCalledWith(
      `${base}/llm-router/settings.js?v=one&retry=1`,
    )
    expect(renderCurrentForm()).toContain('back')
    harness.stop()
  })

  it('never sets up a script whose asset was replaced while it loaded', async () => {
    const old = deferred<UiModule>()
    const oldSetup = vi.fn()
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockReturnValueOnce(old.promise)
      .mockResolvedValue(setupForm('new'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    const before = getExtConfigForm('llm-router')
    const first = open()
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    harness.emit({ op: 'set', asset: asset('two') })
    await vi.waitFor(() => {
      expect(getExtConfigForm('llm-router')?.load).toBeDefined()
      expect(getExtConfigForm('llm-router')).not.toBe(before)
    })
    await expect(open()).resolves.toBe(true)
    old.resolve({ default: oldSetup })
    await expect(first).resolves.toBe(false)
    expect(oldSetup).not.toHaveBeenCalled()
    expect(renderCurrentForm()).toContain('new')
    harness.stop()
  })

  it('keeps the open form when its replacement fails, and tries again on a reconnect', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const importModule = vi
      .fn<(url: string) => Promise<UiModule>>()
      .mockResolvedValueOnce(setupForm('old'))
      .mockRejectedValueOnce(new Error('404'))
      .mockResolvedValue(setupForm('new'))
    const harness = createHarness({ importModule })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    await open()
    harness.emit({ op: 'set', asset: asset('two') })
    await vi.waitFor(() => expect(importModule).toHaveBeenCalledTimes(2))
    expect(renderCurrentForm()).toContain('old')
    harness.emit({ op: 'sync', assets: [asset('two')] })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('new'))
    harness.stop()
  })

  it('drops a form whose worker left while it was loading', async () => {
    const script = deferred<UiModule>()
    const harness = createHarness({ importModule: () => script.promise })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    const opened = open()
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')).toBeUndefined(),
    )
    script.resolve(setupForm('too late'))
    await expect(opened).resolves.toBe(false)
    expect(getExtConfigForm('llm-router')).toBeUndefined()
    harness.stop()
  })

  it('is read over the engine only once it is opened, where assets come that way', async () => {
    const urls = {
      createObjectURL: vi.fn(() => 'blob:form'),
      revokeObjectURL: vi.fn(),
    }
    Object.assign(URL, urls)
    const serve = vi.fn(() => ({ content: 'export default () => {}' }))
    const importModule = vi.fn(async () => setupForm('over the engine'))
    const harness = createHarness({ importModule, serve })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(serve).not.toHaveBeenCalled()
    await open()
    expect(serve).toHaveBeenCalledExactlyOnceWith('llm-router/settings.js')
    expect(importModule).toHaveBeenCalledExactlyOnceWith('blob:form')
    expect(renderCurrentForm()).toContain('over the engine')
    harness.stop()
    expect(urls.revokeObjectURL).toHaveBeenCalledWith('blob:form')
  })

  it('leaves nothing of a worker that left while its form was read over the engine', async () => {
    const urls = {
      createObjectURL: vi.fn(() => 'blob:form'),
      revokeObjectURL: vi.fn(),
    }
    Object.assign(URL, urls)
    const answer = deferred<{ content: string }>()
    const importModule = vi.fn(async () => setupForm('gone'))
    const harness = createHarness({
      importModule,
      serve: () => answer.promise,
    })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    const opened = open()
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')).toBeUndefined(),
    )
    answer.resolve({ content: 'export default () => {}' })
    await expect(opened).resolves.toBe(false)
    expect(urls.createObjectURL).not.toHaveBeenCalled()
    expect(importModule).not.toHaveBeenCalled()
    harness.stop()
  })

  it('undoes the setup of a form whose worker left during it', async () => {
    const settingUp = deferred<void>()
    const teardown = vi.fn()
    const setup = vi.fn(async (host: Parameters<SetupFn>[0]) => {
      host.configForms.register('llm-router', () => <p>gone</p>)
      await settingUp.promise
      return teardown
    })
    const harness = createHarness({
      importModule: async () => ({ default: setup }),
    })
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    const opened = open()
    await vi.waitFor(() => expect(setup).toHaveBeenCalledOnce())
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    await new Promise((resolve) => setTimeout(resolve, 0))
    settingUp.resolve()
    await expect(opened).resolves.toBe(false)
    expect(teardown).toHaveBeenCalledOnce()
    expect(getExtConfigForm('llm-router')).toBeUndefined()
    harness.stop()
  })

  it('drops a form nobody opened when a reconnect no longer lists it', async () => {
    const harness = createHarness()
    harness.emit({ op: 'sync', assets: [asset('one')] })
    await vi.waitFor(() => expect(getExtConfigForm('llm-router')).toBeDefined())
    harness.emit({ op: 'sync', assets: [] })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')).toBeUndefined(),
    )
    harness.stop()
  })

  it('follows a path that changes between script and form', async () => {
    const harness = createHarness({
      importModule: vi.fn(async () => setupForm('drawn')),
    })
    harness.emit({ op: 'set', asset: { ...asset('one'), kind: 'script' } })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('drawn'))
    harness.emit({ op: 'set', asset: asset('one') })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')?.load).toBeDefined(),
    )
    harness.emit({ op: 'set', asset: { ...asset('one'), kind: 'script' } })
    await vi.waitFor(() => expect(renderCurrentForm()).toContain('drawn'))
    harness.emit({ op: 'delete', path: 'llm-router/settings.js' })
    await vi.waitFor(() =>
      expect(getExtConfigForm('llm-router')).toBeUndefined(),
    )
    harness.stop()
  })
})

describe('worker pages of another engine', () => {
  const ownUi = new URL('ui/', document.baseURI).href
  const cloudBase = new URL(
    'cloud/teams/t/computers/c/console/',
    document.baseURI,
  ).href
  const engine = (trusted: boolean): EngineConnectionInfo => ({
    wsUrl: 'ws://127.0.0.1:1',
    saved: { id: 'engine-b', name: 'Engine B', trusted },
  })
  const computer = (trusted: boolean): EngineConnectionInfo => ({
    ...engine(trusted),
    assetBase: cloudBase,
  })
  const announced: UiAssetRef[] = [
    { path: 'harness/page.js', kind: 'script', hash: '1' },
    { path: 'harness/styles.css', kind: 'style', hash: '2' },
    { path: 'other/page.js', kind: 'script', hash: '3' },
    { path: 'other/styles.css', kind: 'style', hash: '4' },
    { path: 'other/heavy.js', kind: 'module', hash: '5' },
    { path: '../ui-files/x/y.js', kind: 'script', hash: '6' },
    { path: 'other/settings.js', kind: 'form', hash: '7' },
  ]
  const served = () =>
    vi.fn(async (functionId: string) =>
      functionId === 'ade::ui::serve' ? { content: '' } : { disabled: false },
    )

  /** Every link the loader adds to the page, also those it takes out again. */
  function watchLinks() {
    const added: string[] = []
    const note = (records: MutationRecord[]) => {
      for (const { addedNodes } of records) {
        for (const node of addedNodes) {
          if (node instanceof HTMLLinkElement) added.push(node.href)
        }
      }
    }
    const observer = new MutationObserver(note)
    observer.observe(document.head, { childList: true })
    return () => {
      note(observer.takeRecords())
      observer.disconnect()
      return added
    }
  }

  it.each([
    ['a saved engine', engine(false), undefined],
    ['a saved engine read over its socket', engine(false), true],
    ['a cloud computer', computer(false), undefined],
  ])(
    '%s loads only the console’s own files until it is trusted',
    async (_name, connection, assetsViaEngine) => {
      const links = watchLinks()
      const call = served()
      const importModule = vi.fn(async (_url: string) => ({ default() {} }))
      const harness = createHarness({
        connection,
        assetsViaEngine,
        call,
        importModule,
      })
      harness.emit({ op: 'sync', assets: announced })
      await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
      for (const asset of announced) harness.emit({ op: 'set', asset })
      harness.emit({
        op: 'set',
        asset: { path: 'harness/page.js', kind: 'script', hash: '7' },
      })
      await vi.waitFor(() =>
        expect(importModule).toHaveBeenLastCalledWith(
          `${ownUi}harness/page.js?v=7`,
        ),
      )

      expect(importModule.mock.calls).toEqual([
        [`${ownUi}harness/page.js?v=1`],
        [`${ownUi}harness/page.js?v=7`],
      ])
      // The sheet, and the hint that downloads the one script ahead.
      expect(links()).toEqual([
        `${ownUi}harness/styles.css?v=2`,
        `${ownUi}harness/page.js?v=1`,
      ])
      expect(call).not.toHaveBeenCalledWith(
        'ade::ui::serve',
        expect.anything(),
        expect.anything(),
      )
      expect(getWorkerPagesOff()).toBe(true)
      // Not offered at all, so nothing can load it by opening its settings.
      expect(getExtConfigForm('other')).toBeUndefined()
      harness.stop()
      expect(getWorkerPagesOff()).toBe(false)
    },
  )

  it('refuses a module another file asks for', async () => {
    let imported: Promise<unknown> | undefined
    const importModule = vi.fn(async (_url: string) => ({
      default(host: Parameters<SetupFn>[0]) {
        imported = host.importModule?.('other/heavy.js')
        imported?.catch(() => undefined)
      },
    }))
    const harness = createHarness({ connection: engine(false), importModule })
    harness.emit({ op: 'sync', assets: announced })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))

    await expect(imported).rejects.toThrow('Worker pages are off')
    expect(importModule).toHaveBeenCalledTimes(1)
    harness.stop()
  })

  it('loads every page of a trusted engine over its socket', async () => {
    const call = served()
    const importModule = vi.fn(async (_url: string) => ({ default() {} }))
    const harness = createHarness({
      connection: engine(true),
      call,
      importModule,
    })
    expect(getWorkerPagesOff()).toBe(false)
    harness.emit({
      op: 'sync',
      assets: [{ path: 'other/page.js', kind: 'script', hash: '3' }],
    })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(call).toHaveBeenCalledWith(
      'ade::ui::serve',
      { path: 'other/page.js' },
      expect.anything(),
    )
    expect(importModule).toHaveBeenCalledWith(expect.stringMatching(/^blob:/))
    harness.stop()
  })

  it('loads every page of a trusted cloud computer from its console', async () => {
    const importModule = vi.fn(async (_url: string) => ({ default() {} }))
    const harness = createHarness({
      connection: computer(true),
      importModule,
    })
    harness.emit({
      op: 'sync',
      assets: [{ path: 'other/page.js', kind: 'script', hash: '3' }],
    })
    await vi.waitFor(() => expect(getUiAssetsStatus()).toBe('ready'))
    expect(importModule).toHaveBeenCalledWith(
      `${cloudBase}ui/other/page.js?v=3`,
    )
    harness.stop()
  })
})

describe('injectable UI conversation adapters', () => {
  it('opens an editable investigation draft without selecting or sending a session', async () => {
    const openDraft = vi.fn()
    const selectConversation = vi.fn()
    const harness = createHarness({
      conversationAdapter: {
        openDraft,
        selectConversation,
        openConversation: vi.fn(),
        composerModel: () => null,
        startChat: vi.fn(async () => 'chat-1'),
      },
      importModule: async () => ({
        default(host) {
          host.chat.openDraft({
            text: 'Investigate execution 123',
            title: 'Execution investigation',
          })
        },
      }),
    })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'harness-e2e/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(openDraft).toHaveBeenCalledOnce())
    expect(openDraft).toHaveBeenCalledWith({
      text: 'Investigate execution 123',
      title: 'Execution investigation',
    })
    expect(selectConversation).not.toHaveBeenCalled()
    expect(harness.client.call).not.toHaveBeenCalledWith(
      expect.stringMatching(/session::|harness::send/),
      expect.anything(),
    )
    harness.stop()
  })

  it('opens a session in a new pane, apart from selecting it', async () => {
    const selectConversation = vi.fn()
    const openConversation = vi.fn()
    const harness = createHarness({
      conversationAdapter: {
        selectConversation,
        openConversation,
        openDraft: vi.fn(),
        composerModel: () => null,
        startChat: vi.fn(async () => 'chat-1'),
      },
      importModule: async () => ({
        default(host) {
          host.chat.openConversation?.('node-session')
        },
      }),
    })

    harness.emit({
      op: 'sync',
      assets: [{ path: 'workflow/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() =>
      expect(openConversation).toHaveBeenCalledWith('node-session'),
    )
    expect(selectConversation).not.toHaveBeenCalled()
    harness.stop()
  })

  it('keeps concurrent loader hosts isolated through teardown and reload', async () => {
    const selectA = vi.fn()
    const selectB = vi.fn()
    const modelA = vi.fn(() => 'provider::model-a')
    const modelB = vi.fn(() => 'provider::model-b')
    const observed: string[] = []
    const moduleFor = (sessionId: string): UiModule => ({
      default(host) {
        host.chat.selectConversation?.(sessionId)
        observed.push(host.chat.composerModel?.('draft') ?? 'missing')
      },
    })
    const first = createHarness({
      conversationAdapter: {
        selectConversation: selectA,
        openConversation: vi.fn(),
        openDraft: vi.fn(),
        composerModel: modelA,
        startChat: vi.fn(async () => 'chat-a'),
      },
      importModule: async () => moduleFor('session-a'),
    })
    const second = createHarness({
      conversationAdapter: {
        selectConversation: selectB,
        openConversation: vi.fn(),
        openDraft: vi.fn(),
        composerModel: modelB,
        startChat: vi.fn(async () => 'chat-b'),
      },
      importModule: async () => moduleFor('session-b'),
    })

    first.emit({
      op: 'sync',
      assets: [{ path: 'first/page.js', kind: 'script', hash: 'one' }],
    })
    second.emit({
      op: 'sync',
      assets: [{ path: 'second/page.js', kind: 'script', hash: 'one' }],
    })
    await vi.waitFor(() => expect(observed).toHaveLength(2))
    expect(selectA).toHaveBeenCalledWith('session-a')
    expect(selectA).not.toHaveBeenCalledWith('session-b')
    expect(selectB).toHaveBeenCalledWith('session-b')
    expect(selectB).not.toHaveBeenCalledWith('session-a')
    expect(observed).toEqual(['provider::model-a', 'provider::model-b'])

    first.stop()
    second.emit({
      op: 'set',
      asset: { path: 'second/page.js', kind: 'script', hash: 'two' },
    })
    await vi.waitFor(() => expect(selectB).toHaveBeenCalledTimes(2))
    expect(selectA).toHaveBeenCalledTimes(1)
    expect(modelB).toHaveBeenCalledTimes(2)
    second.stop()
  })
})
