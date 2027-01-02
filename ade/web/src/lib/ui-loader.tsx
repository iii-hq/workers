/**
 * The browser loader for injectable UI — Vite HMR semantics without Vite
 * (iii/tech-specs/2026-07-17-injectable-ui/hot-reload.md).
 *
 * Boot is one step: observe `ade::ui::on-assets-changed` with this tab's
 * own handler as the target. Once the observer is active the ADE worker calls
 * the function for it alone with a `sync` event (the observer IS the seed)
 * and follows with incremental `set`/`delete` events; every event arrives in
 * the same shape. The loader diffs every event against
 * loaded state — new/changed
 * hash ⇒ cache-busted import + `setup(host)` + atomic swap; missing path ⇒
 * dispose. Styles are `<link>` swaps; scripts are ES modules; modules are
 * only recorded, and imported when a script calls `host.importModule`.
 */

import { decisionChatCapabilities } from '@/components/chat/decision/host'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { hashForWorkerPage, workerRouteFromHash } from '@/hooks/use-hash-route'
import { listSavedFolders, recentFolderPaths } from '@/lib/backend/folders'
import {
  attachToComposer,
  composerForSession,
  insertIntoComposer,
  mountedComposerCount,
  requestComposerFocus,
} from '@/lib/composer-insert'
import { hasUnsavedWork, onEngineReturned } from '@/lib/engine-return'
import type { IiiClient } from '@/lib/iii-client'
import { MESSAGE_BLOCK_TAG } from '@/lib/message-blocks'
import { registerPageCommands } from '@/lib/page-commands'
import { requestPaletteOpen } from '@/lib/palette/open-request'
import { registerPaletteSource } from '@/lib/palette/providers'
import { PaneConfigurationProvider } from '@/lib/pane-configuration'
import {
  forgetPanelContext,
  requestPanelOpen,
  requestScreenOpen,
} from '@/lib/panel-context'
import { acquireScreenWakeLock } from '@/lib/screen-wake-lock'
import { requestThinkingLevelChange } from '@/lib/thinking-level-request'
import { ExtensionScopeProvider } from '@/lib/ui-scope'
import {
  getExtPage,
  registerExtComposerAction,
  registerExtComposerControl,
  registerExtConfigForm,
  registerExtContextSection,
  registerExtMentionRenderer,
  registerExtMessageBlockRenderer,
  registerExtObserverActivityRenderer,
  registerExtOverlay,
  registerExtPage,
  registerExtProviderConfigForm,
  registerExtRenderer,
  registerExtSessionChip,
  registerExtSessionTurnSummary,
  setUiAssetsStatus,
  setWorkerPagesOff,
  WORKER_PAGES_OFF,
} from '@/lib/ui-slots'
import { requestWorkingDirectoryChange } from '@/lib/working-directory-request'
import { CHAT_SCREEN, isValidScreen } from '@/lib/workspace-tabs'
import type {
  ComposerActionProps,
  ComposerControlProps,
  ConfigFormProps,
  ConsoleApi,
  ContextSectionProps,
  DecisionChatHandle,
  Host,
  MessageBlockProps,
  ProviderConfigFormProps,
  SessionChipProps,
  SessionTurnSummaryProps,
  SetupFn,
  UiAssetKind,
  UiAssetRef,
  UiAssetsEvent,
} from '@/types/injectable-ui'

/** The per-tab push handler id; `client.on` namespaces it `::<browserId>`.
 *  The `iii::` prefix keeps rebuild-loop pushes span-suppressed. */
export const UI_ASSETS_FN = 'iii::console::ui-assets'
/** The first wait before a page whose setup failed after a break tries again. */
const SETUP_AGAIN_MS = 5_000
/** The console worker's feed of asset changes this tab observes. */
export const ON_ASSETS_CHANGED_FN = 'ade::ui::on-assets-changed'

/**
 * Worker scripts downloaded side by side at startup. A browser opens six
 * connections to a host over HTTP/1.1: hinting every script would keep the
 * `/vendor/*` files all of them import, and whatever the person opens
 * meanwhile, waiting behind the last one.
 */
const SCRIPTS_AT_ONCE = 4

/**
 * What a tab still loads on an engine the person has not marked as trusted,
 * always from this ADE's own `/ui`: the harness's question and permission
 * cards, folder proposals and the settings forms the ADE ships.
 */
const OWN_ASSETS: ReadonlySet<string> = new Set([
  'harness/page.js',
  'harness/styles.css',
  'console/config-form.js',
  'console/styles.css',
  'console/workspace-proposal.js',
])

interface LoadedScript {
  kind: 'script'
  path: string
  hash: string
  /** The script's own, to run again after a break in the connection. */
  setup: SetupFn
  /** Set before any teardown, so callbacks cannot reacquire a screen lease. */
  screenDisposed: boolean
  /** While it is set up again, what it registers waits here: it takes the
   *  place of what is there all at once, when nobody writes in a page. */
  waiting?: Array<() => void>
  /** Every host registration + any setup() teardown, run LIFO on dispose. */
  cleanups: Array<() => void>
}

interface LoadedStyle {
  kind: 'style'
  path: string
  hash: string
  link: HTMLLinkElement
}

type Loaded = LoadedScript | LoadedStyle

interface UiLoaderOptions {
  /** Test seam; production resolves assets against the document base. */
  baseUrl?: URL
  /** Test seam; production uses a cache-busted dynamic import. */
  importModule?: (url: string) => Promise<{ default?: SetupFn }>
  /**
   * Read each asset over the engine (`ade::ui::serve`) into a blob URL
   * instead of from this origin's `/ui`. Defaults to on for a trusted saved
   * engine (the engine switcher): this origin's ADE worker serves its own
   * engine's assets, not the ones this tab's engine announces. Never on for
   * an engine that is not trusted.
   */
  assetsViaEngine?: boolean
}

/** What `ade::ui::serve` answers. */
interface ServedAsset {
  content: string
  content_type?: string
}

const SERVE_ASSET_FN = 'ade::ui::serve'

export interface ConversationAdapter {
  selectConversation(sessionId: string): void
  /** The session in a new pane beside the chat. */
  openConversation(sessionId: string): void
  openDraft(
    draft: { text: string; title?: string },
    options?: { show?: boolean },
  ): string
  composerModel(conversationId?: string | null): string | null
  /**
   * A new chat that sends `text` the way a setup example prompt does: the
   * agent profile selected (the default one when absent or not served; an
   * unserved profile leaves the text as a draft), the first listed model
   * this machine has chosen, then the chat shown. Resolves to its id.
   */
  startChat(request: {
    text: string
    agent?: string
    models?: { provider: string; model: string; effort?: string }[]
    effort?: string
  }): Promise<string>
}

/**
 * The scope wrapper every injected render mounts inside: `data-iii-ui`
 * carries the first segment of the script's path (worker CSS compiles
 * selector-scoped under it); `display: contents` keeps it out of layout.
 * Render-time crashes degrade to a chip naming the script, never a white
 * screen.
 */
export function ScopedExtension({
  scope,
  path,
  children,
}: {
  scope: string
  path: string
  children: React.ReactNode
}) {
  return (
    <ExtensionScopeProvider scope={scope}>
      <div data-iii-ui={scope} style={{ display: 'contents' }}>
        <ErrorBoundary
          fallback={(error) => <ExtErrorChip path={path} error={error} />}
        >
          {children}
        </ErrorBoundary>
      </div>
    </ExtensionScopeProvider>
  )
}

export function ExtErrorChip({ path, error }: { path: string; error: Error }) {
  return (
    <span
      data-ext-error=""
      className="inline-flex items-center gap-1 rounded-sm bg-alert-muted px-2 py-0.5 font-mono text-meta text-alert"
      title={error.message}
    >
      extension crashed · {path}
    </span>
  )
}

/** Bind extension APIs and screen leases to one script candidate's lifecycle. */
function makeHost(
  api: ConsoleApi,
  conversationAdapter: ConversationAdapter,
  path: string,
  entry: LoadedScript,
  importModule: (path: string) => Promise<unknown>,
): Host {
  const scope = path.split('/')[0]
  const { cleanups } = entry
  const track = (off: () => void): (() => void) => {
    cleanups.push(off)
    return off
  }
  /** Register something, now or with the rest of its script. */
  const show = (register: () => () => void, pageId?: string): (() => void) => {
    const { waiting } = entry
    if (!waiting) return track(register())
    let isOff = false
    let off: (() => void) | undefined
    waiting.push(() => {
      if (isOff) return
      // Leave a request that the old page could not take for its replacement.
      if (pageId !== undefined) forgetPanelContext(pageId)
      off = register()
    })
    return track(() => {
      isOff = true
      off?.()
    })
  }
  const decisionChat = decisionChatCapabilities(api.iii)
  const trackDecisionChat = async <T extends DecisionChatHandle | null>(
    pending: Promise<T>,
  ): Promise<T> => {
    const handle = await pending
    if (handle) {
      if (entry.screenDisposed) handle.detach()
      else {
        const detach = handle.detach
        handle.detach = () => {
          detach()
          const index = cleanups.indexOf(handle.detach)
          if (index !== -1) cleanups.splice(index, 1)
        }
        track(handle.detach)
      }
    }
    return handle
  }
  return {
    iii: api.iii,
    components: api.components,
    useTheme: api.useTheme,
    uiClasses: api.uiClasses,
    path,
    importModule<T>(modulePath: string) {
      return importModule(modulePath) as Promise<T>
    },
    pages: {
      register(page) {
        const Body = page.render
        return show(
          () =>
            registerExtPage({
              ...page,
              scope,
              path,
              render: (renderProps) => (
                <PaneConfigurationProvider
                  configurationId={page.configurationId}
                >
                  <ScopedExtension scope={scope} path={path}>
                    <Body {...renderProps} />
                  </ScopedExtension>
                </PaneConfigurationProvider>
              ),
            }),
          page.id,
        )
      },
    },
    commands: {
      register(pageId, commands) {
        return show(() =>
          registerPageCommands({ pageId, source: 'worker', commands }),
        )
      },
    },
    screen: {
      keepAwake() {
        // An async extension operation may finish after its script unloads.
        if (entry.screenDisposed) return () => undefined
        const release = acquireScreenWakeLock()
        const off = () => {
          release()
          const index = cleanups.indexOf(off)
          if (index !== -1) cleanups.splice(index, 1)
        }
        return track(off)
      },
    },
    workspace: {
      recentDirectories() {
        return recentFolderPaths()
      },
    },
    palette: {
      registerSource(source) {
        return show(() => registerPaletteSource(scope, source))
      },
      open(options) {
        requestPaletteOpen(options)
      },
    },
    functionCalls: {
      register(renderer) {
        return show(() => registerExtRenderer({ renderer, scope, path }))
      },
    },
    observerRenderers: {
      register(renderer) {
        return show(() =>
          registerExtObserverActivityRenderer({ renderer, scope, path }),
        )
      },
    },
    panels: {
      open(request) {
        // The isolated `#/worker/…` shell has no workspace to place a pane
        // in: the page on screen just receives its context, any other page
        // opens in a new browser tab (synchronously, so the click's gesture
        // still covers the popup).
        const isolated = workerRouteFromHash(window.location.hash)
        if (isolated && isolated.pageId !== request.pageId) {
          const scope = getExtPage(request.pageId)?.scope ?? request.pageId
          window.open(
            hashForWorkerPage(scope, request.pageId, request.context),
            '_blank',
          )
          return
        }
        requestPanelOpen(request)
      },
      openScreen(request) {
        const { screen, relativeTo, direction, replaces, draft } = request
        if (replaces !== undefined && !isValidScreen(replaces)) {
          throw new Error(`panels.openScreen: unknown replaces '${replaces}'`)
        }
        if (
          draft !== undefined &&
          (typeof draft?.text !== 'string' ||
            !screen.startsWith('chat:') ||
            (draft.title !== undefined && typeof draft.title !== 'string'))
        ) {
          throw new Error(
            'panels.openScreen: draft needs a chat:<id> screen and { text, title? }',
          )
        }
        if (!isValidScreen(screen)) {
          throw new Error(`panels.openScreen: unknown screen '${screen}'`)
        }
        if (relativeTo !== undefined && !isValidScreen(relativeTo)) {
          throw new Error(
            `panels.openScreen: unknown relativeTo '${relativeTo}'`,
          )
        }
        if (
          direction !== undefined &&
          direction !== 'left' &&
          direction !== 'right'
        ) {
          throw new Error(
            `panels.openScreen: direction must be 'left' or 'right'`,
          )
        }
        // The isolated `#/worker/…` shell has no workspace to place it in.
        if (workerRouteFromHash(window.location.hash)) return
        requestScreenOpen(request)
      },
    },
    overlays: {
      register(overlay) {
        const Overlay = overlay.render
        return show(() =>
          registerExtOverlay({
            ...overlay,
            scope,
            path,
            render: (renderProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Overlay {...renderProps} />
              </ScopedExtension>
            ),
          }),
        )
      },
    },
    configForms: {
      register(configurationId, component, options) {
        const Form = component
        return show(() =>
          registerExtConfigForm({
            configurationId,
            layout: options?.layout ?? 'contained',
            scope,
            path,
            component: (props: ConfigFormProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Form {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
    },
    providerConfigForms: {
      register(providerId, component) {
        const Form = component
        return show(() =>
          registerExtProviderConfigForm({
            providerId,
            scope,
            path,
            component: (props: ProviderConfigFormProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Form {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
    },
    mentions: {
      registerRenderer(renderer) {
        if (
          !renderer ||
          typeof renderer.provider !== 'string' ||
          !renderer.Preview
        ) {
          throw new Error(
            'mentions.registerRenderer: provider and Preview are required',
          )
        }
        return show(() =>
          registerExtMentionRenderer({
            provider: renderer.provider,
            Preview: renderer.Preview,
            scope,
            path,
          }),
        )
      },
    },
    chat: {
      async openDecisionChat(request) {
        return trackDecisionChat(decisionChat.openDecisionChat(request))
      },
      rebindDecisionChat(request) {
        return trackDecisionChat(decisionChat.rebindDecisionChat(request))
      },
      openDraft(draft, options) {
        return options
          ? conversationAdapter.openDraft(draft, options)
          : conversationAdapter.openDraft(draft)
      },
      registerSessionChip(chip) {
        const Chip = chip.render
        return show(() =>
          registerExtSessionChip({
            ...chip,
            scope,
            path,
            render: (props: SessionChipProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Chip {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      registerTurnSummary(summary) {
        const Summary = summary.render
        return show(() =>
          registerExtSessionTurnSummary({
            ...summary,
            scope,
            path,
            render: (props: SessionTurnSummaryProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Summary {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      registerContextSection(section) {
        const Body = section.render
        return show(() =>
          registerExtContextSection({
            ...section,
            scope,
            path,
            render: (props: ContextSectionProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Body {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      registerMessageBlockRenderer(renderer) {
        if (
          !renderer?.render ||
          typeof renderer.tag !== 'string' ||
          !MESSAGE_BLOCK_TAG.test(renderer.tag)
        ) {
          throw new Error(
            'chat.registerMessageBlockRenderer: render and a tag matching ^[a-z][a-z0-9_-]*$ are required',
          )
        }
        const Block = renderer.render
        return show(() =>
          registerExtMessageBlockRenderer({
            tag: renderer.tag,
            scope,
            path,
            render: (props: MessageBlockProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Block {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      registerComposerAction(action) {
        const Action = action.render
        return show(() =>
          registerExtComposerAction({
            ...action,
            scope,
            path,
            render: (props: ComposerActionProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Action {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      registerComposerControl(control) {
        const Control = control.render
        return show(() =>
          registerExtComposerControl({
            ...control,
            scope,
            path,
            render: (props: ComposerControlProps) => (
              <ScopedExtension scope={scope} path={path}>
                <Control {...props} />
              </ScopedExtension>
            ),
          }),
        )
      },
      compose(draft) {
        // Addressed to one chat (a card inside it): that chat's composer or
        // nothing. Never the chat used last, which may be another session.
        if (draft.sessionId !== undefined) {
          const target = composerForSession(draft.sessionId)
          if (target === null) return 'unavailable'
          if (draft.files && draft.files.length > 0)
            attachToComposer(draft.files, target)
          if (draft.text) {
            insertIntoComposer(draft.text, {
              inline: draft.inline === true,
              submit: draft.submit === true,
              composerId: target,
            })
          }
          requestComposerFocus(target)
          return 'composed'
        }
        // The console picks the chat here, so nothing is sent (`submit`): the
        // text waits in the composer for the person, who sees which chat it is.
        const open = mountedComposerCount()
        // Several chats and a caller that must not guess: nothing lands.
        if (draft.ifUnambiguous === true && open > 1) return 'ambiguous'
        // No chat to see it land in: the chat opens beside the caller's
        // screen, at a third of the room, and takes the draft as it mounts.
        // The isolated `#/worker/…` shell has no workspace to place it in.
        if (
          open === 0 &&
          draft.beside !== undefined &&
          isValidScreen(draft.beside) &&
          !workerRouteFromHash(window.location.hash)
        ) {
          requestScreenOpen({
            screen: CHAT_SCREEN,
            relativeTo: draft.beside,
            direction: 'right',
            sizes: [2, 1],
          })
        }
        if (draft.files && draft.files.length > 0) attachToComposer(draft.files)
        if (draft.text) {
          insertIntoComposer(draft.text, { inline: draft.inline === true })
        }
        requestComposerFocus()
        return 'composed'
      },
      selectConversation(sessionId) {
        conversationAdapter.selectConversation(sessionId)
      },
      openConversation(sessionId) {
        conversationAdapter.openConversation(sessionId)
      },
      requestWorkingDirectoryChange(request) {
        return requestWorkingDirectoryChange(request)
      },
      requestThinkingLevelChange(request) {
        return requestThinkingLevelChange(request)
      },
      composerModel(conversationId) {
        return conversationAdapter.composerModel(conversationId)
      },
      startChat(request) {
        return conversationAdapter.startChat(request)
      },
    },
  }
}

/**
 * Start the loader against the shared client. Returns a teardown that
 * unsubscribes and disposes every loaded asset (tests; the real tab never
 * calls it).
 */
export function startUiLoader(
  client: IiiClient,
  api: ConsoleApi,
  conversationAdapter: ConversationAdapter,
  options: UiLoaderOptions = {},
): () => void {
  const loaded = new Map<string, Loaded>()
  /** `module` asset hashes by path; never imported at mount. */
  const modules = new Map<string, string>()
  /**
   * Imports that failed, by path. A module that threw stays failed at its
   * address, and before Chrome 156 and Firefox 155 so does one that could not
   * be fetched, so the next try needs an address of its own. Kept when the
   * asset goes away: a restarted worker comes back with the same bytes.
   */
  const failures = new Map<string, number>()
  let active = true
  let receivedInitialSync = false
  setUiAssetsStatus('loading')
  // Keep the synchronous injected-UI compatibility view backed by the same
  // durable harness catalog as the first-party project picker.
  void listSavedFolders(client).catch(() => undefined)
  // A worker page runs with the console's own rights, so another engine's
  // pages load only once the person marked that engine as trusted.
  // shortcut: a trusted engine's pages still share the console's page, until they get a frame of their own.
  const saved = client.connection?.saved
  const pagesOff = saved !== undefined && !saved.trusted
  const mayLoad = (path: string) => !pagesOff || OWN_ASSETS.has(path)
  setWorkerPagesOff(pagesOff)
  // Asset URLs resolve against the DOCUMENT base (the console supports
  // arbitrary subpath mounting); the loader itself lives in a Vite chunk
  // under assets/, so module-relative resolution would be wrong.
  const assetBase = pagesOff ? undefined : client.connection?.assetBase
  const base =
    options.baseUrl ??
    (assetBase ? new URL(assetBase) : new URL('.', document.baseURI))
  const importModule =
    options.importModule ??
    ((url: string) =>
      import(/* @vite-ignore */ url) as Promise<{
        default?: SetupFn
      }>)

  /** Revoke screen access before LIFO cleanup, draining teardown registrations. */
  function disposeEntry(entry: Loaded) {
    if (entry.kind === 'style') {
      entry.link.remove()
      return
    }
    entry.screenDisposed = true
    while (entry.cleanups.length > 0) {
      // Remove the current batch before invoking callbacks. Registrations
      // made by a teardown are drained in the next pass, not left behind.
      for (const cleanup of entry.cleanups.splice(0).reverse()) {
        try {
          cleanup()
        } catch (err) {
          console.error(`[iii-ui] cleanup for ${entry.path} threw`, err)
        }
      }
    }
  }

  // A saved engine's assets come over the engine, unless they have a base of
  // their own (an iii Cloud computer's console, read through this worker).
  const viaEngine =
    !pagesOff &&
    (options.assetsViaEngine ??
      (saved !== undefined && assetBase === undefined))
  /** Blob URLs of assets read over the engine, by path. */
  const blobs = new Map<string, string>()

  function releaseBlob(path: string) {
    const url = blobs.get(path)
    if (url === undefined) return
    blobs.delete(path)
    URL.revokeObjectURL(url)
  }

  /**
   * Where to load `path` from: this origin's `/ui`, or a blob of what the
   * engine serves. Everything the loader imports or links asks here, so this
   * is where an engine that is not trusted is refused.
   */
  async function assetHref(
    path: string,
    hash?: string,
    retries?: number,
  ): Promise<string> {
    if (!mayLoad(path)) throw new Error(`${WORKER_PAGES_OFF.title}: ${path}`)
    if (!viaEngine) return assetUrl(path, hash, retries)
    const served = await client.call<ServedAsset>(
      SERVE_ASSET_FN,
      { path },
      { timeoutMs: 15_000 },
    )
    const type =
      served.content_type ??
      (path.endsWith('.css') ? 'text/css' : 'text/javascript')
    // Stopped while the engine answered: nothing to allocate, nothing left.
    if (!active) throw new Error('ui loader stopped')
    const url = URL.createObjectURL(new Blob([served.content], { type }))
    releaseBlob(path)
    blobs.set(path, url)
    return url
  }

  function dispose(path: string) {
    releaseBlob(path)
    modules.delete(path)
    const entry = loaded.get(path)
    if (!entry) return
    loaded.delete(path)
    disposeEntry(entry)
  }

  /** `retries` gives each try after a failed one an address of its own. */
  function assetUrl(path: string, hash?: string, retries = 0): string {
    const url = new URL(`ui/${path}`, base)
    if (hash !== undefined) url.searchParams.set('v', hash)
    if (retries > 0) url.searchParams.set('retry', String(retries))
    return url.href
  }

  /** A module whose push has not arrived yet still resolves unversioned;
   *  the server 404s an unregistered path, so the import rejects. */
  async function importAsset(path: string): Promise<unknown> {
    try {
      return await importModule(
        await assetHref(path, modules.get(path), failures.get(path)),
      )
    } catch (err) {
      failures.set(path, (failures.get(path) ?? 0) + 1)
      throw err
    }
  }

  async function applyScript(path: string, hash: string) {
    let setup: SetupFn
    try {
      const mod = await importModule(await assetHref(path, hash))
      if (typeof mod.default !== 'function') {
        throw new Error('no default setup() export')
      }
      setup = mod.default
    } catch (err) {
      console.error(`[iii-ui] failed to load ${path}@${hash}`, err)
      return
    }
    await setUp(path, hash, setup)
  }

  /** Whether the script is set up; the one before it stays when not. */
  async function setUp(
    path: string,
    hash: string,
    setup: SetupFn,
    isAgain = false,
  ): Promise<boolean> {
    const previous = loaded.get(path)
    const cleanups: Array<() => void> = []
    const entry: LoadedScript = {
      kind: 'script',
      path,
      hash,
      setup,
      cleanups,
      screenDisposed: false,
      ...(isAgain ? { waiting: [] } : {}),
    }
    try {
      const host = makeHost(api, conversationAdapter, path, entry, importAsset)
      const teardown = await setup(host)
      if (typeof teardown === 'function') cleanups.push(teardown)
      // The loader stopped while this was set up.
      if (!active) {
        disposeEntry(entry)
        return false
      }
      const { waiting = [] } = entry
      // The workspace is in use while the scripts are set up again one after
      // another, and a setup may wait for its worker.
      if (waiting.length > 0 && hasUnsavedWork())
        throw new Error('unsaved work: set up again later')
      entry.waiting = undefined
      for (const put of waiting) put()
      loaded.set(path, entry)
      if (previous) disposeEntry(previous)
      return true
    } catch (err) {
      // Non-fatal and atomic: discard only the failed candidate. The last
      // good version stays registered until a replacement finishes setup.
      disposeEntry(entry)
      console.error(`[iii-ui] failed to load ${path}@${hash}`, err)
      return false
    }
  }

  async function applyStyle(path: string, hash: string) {
    let href: string
    try {
      href = await assetHref(path, hash)
    } catch (err) {
      if (active) {
        console.error(`[iii-ui] failed to read stylesheet ${path}@${hash}`, err)
      }
      return
    }
    // The loader stopped while this was read: no link outlives its cleanup.
    if (!active) {
      if (href.startsWith('blob:')) URL.revokeObjectURL(href)
      return
    }
    const previous = loaded.get(path)
    const link = document.createElement('link')
    link.rel = 'stylesheet'
    link.dataset.iiiUiAsset = path
    link.href = href
    if (previous?.kind === 'style') {
      // Vite's link-swap: remove the old sheet only once the new one is in,
      // so there is no flash of unstyled extension.
      loaded.delete(path)
      link.addEventListener('load', () => previous.link.remove())
      link.addEventListener('error', () => {
        console.error(`[iii-ui] failed to load stylesheet ${path}@${hash}`)
        link.remove()
      })
      previous.link.after(link)
    } else {
      document.head.appendChild(link)
    }
    loaded.set(path, { kind: 'style', path, hash, link })
  }

  async function applySet(path: string, kind: UiAssetKind, hash: string) {
    // A path that changes kind (script ⇄ module) gets only a `set`: drop
    // what it was first.
    if (kind === 'module') {
      dispose(path)
      modules.set(path, hash)
      return
    }
    modules.delete(path)
    const current = loaded.get(path)
    if (current?.hash === hash) return // dedupe (replay, reconnect sync)
    if (kind === 'style') {
      await applyStyle(path, hash)
    } else {
      await applyScript(path, hash)
    }
  }

  /**
   * Download the scripts a sync is about to import, several at once. A hint
   * only fetches: `applySync` still imports and sets up one script after
   * another, since the last registration of an id wins and two workers may
   * share one. A browser that ignores the hint loads them in turn, as before.
   */
  function hintScripts(scripts: UiAssetRef[]): () => void {
    const waiting = scripts.filter(
      ({ path, hash }) => loaded.get(path)?.hash !== hash,
    )
    const links: HTMLLinkElement[] = []
    const next = () => {
      const script = waiting.shift()
      if (!script) return
      const link = document.createElement('link')
      link.rel = 'modulepreload'
      link.href = assetUrl(script.path, script.hash)
      link.onload = next
      link.onerror = next
      links.push(link)
      document.head.append(link)
    }
    for (let i = 0; i < SCRIPTS_AT_ONCE; i++) next()
    return () => {
      waiting.length = 0
      for (const link of links) link.remove()
    }
  }

  async function applySync(assets: UiAssetRef[]) {
    const advertised = new Set(assets.map((a) => a.path))
    for (const path of [...loaded.keys(), ...modules.keys()]) {
      if (!advertised.has(path)) dispose(path)
    }
    // Modules first, so a script's setup can import them; styles before
    // scripts, so a script's first paint has its sheet.
    const order: Record<UiAssetKind, number> = {
      module: 0,
      style: 1,
      script: 2,
    }
    const ordered = [...assets].sort((a, b) => order[a.kind] - order[b.kind])
    const firstScript = ordered.findIndex((asset) => asset.kind === 'script')
    let dropHints: (() => void) | undefined
    for (const [i, asset] of ordered.entries()) {
      if (i === firstScript) dropHints = hintScripts(ordered.slice(i))
      await applySet(asset.path, asset.kind, asset.hash)
    }
    dropHints?.()
  }

  // Pushes can arrive while a previous import is still in flight; a simple
  // promise chain keeps application ordered per tab.
  let queue: Promise<void> = Promise.resolve()
  const enqueue = (work: () => Promise<void> | void) => {
    queue = queue.then(work).catch((err) => {
      console.error('[iii-ui] loader event failed', err)
    })
  }

  const offHandler = client.on<UiAssetsEvent>(UI_ASSETS_FN, (payload) => {
    enqueue(() => {
      if (!payload || typeof payload !== 'object') return
      switch (payload.op) {
        // What may not load is dropped here too: a sync's download hints
        // don't ask `assetHref`, and each refusal would log an error.
        case 'sync':
          return applySync(
            (Array.isArray(payload.assets) ? payload.assets : []).filter(
              (asset) => mayLoad(asset.path),
            ),
          ).then(() => {
            receivedInitialSync = true
            if (active) setUiAssetsStatus('ready')
          })
        case 'set':
          if (!payload.asset || !mayLoad(payload.asset.path)) return
          return applySet(
            payload.asset.path,
            payload.asset.kind,
            payload.asset.hash,
          )
        case 'delete':
          return void dispose(payload.path)
        default:
          return
      }
    })
  })

  let againTimer: ReturnType<typeof setTimeout> | undefined
  // A setup may ask its worker, which can be slow right after a break. The
  // page from before it stays until then, so it has to be tried again.
  const setUpAgain = async (entries: Loaded[], wait: number) => {
    const failed: Loaded[] = []
    for (const entry of entries) {
      if (!active) return
      if (entry.kind !== 'script' || loaded.get(entry.path) !== entry) continue
      const isDone =
        !hasUnsavedWork() &&
        (await setUp(entry.path, entry.hash, entry.setup, true))
      if (!isDone) failed.push(entry)
    }
    if (!active || failed.length === 0) return
    clearTimeout(againTimer)
    const tryAgain = () => {
      // The page from before works meanwhile: nothing begun in it is lost.
      if (hasUnsavedWork()) {
        againTimer = setTimeout(tryAgain, wait)
        return
      }
      enqueue(() => setUpAgain(failed, Math.min(wait * 2, 60_000)))
    }
    againTimer = setTimeout(tryAgain, wait)
  }
  // What the workers' pages, chips and overlays know may be old after a
  // break. Set up anew they read it again, as they do after a reload, and none
  // of them has to notice the break itself.
  const offReturned = onEngineReturned((briefly) => {
    // Set up anew a page loses what was typed into it and not saved, and a
    // dictation ends: too much for a blink of the connection.
    if (briefly) return
    enqueue(() => {
      // Also a try that the run before this one still ordered: this one
      // covers every page.
      clearTimeout(againTimer)
      return setUpAgain([...loaded.values()], SETUP_AGAIN_MS)
    })
  })

  // One event at a time, in the order the ADE's asset queue sends them: a
  // `sync` applied after a newer `set` would dispose that asset.
  const offObserver = client.observe(
    ON_ASSETS_CHANGED_FN,
    `${UI_ASSETS_FN}::${client.browserId}`,
    { max_in_flight: 1 },
  )

  // With injectable UI disabled, the ADE worker intentionally does not host
  // `ade::ui::on-assets-changed`, so the observer stays pending and no
  // initial sync will arrive. The manifest remains registered specifically
  // to expose that kill switch and lets built-in forms fall back instead of
  // waiting forever.
  void client
    .call<{ disabled?: boolean }>(
      'ade::ui-manifest',
      {},
      // An engine elsewhere (an iii Cloud computer is ~250ms a call away)
      // answers late while the page boots; don't call it unavailable early.
      { timeoutMs: client.connection?.saved ? 15_000 : 5_000 },
    )
    .then((manifest) => {
      if (active && !receivedInitialSync && manifest.disabled) {
        setUiAssetsStatus('unavailable')
      }
    })
    .catch((err) => {
      if (!active || receivedInitialSync) return
      setUiAssetsStatus('unavailable')
      console.warn('[iii-ui] availability check failed', err)
    })

  return () => {
    active = false
    clearTimeout(againTimer)
    offReturned()
    offObserver()
    offHandler()
    for (const path of [...loaded.keys()]) dispose(path)
    for (const path of [...blobs.keys()]) releaseBlob(path)
    setWorkerPagesOff(false)
    setUiAssetsStatus('unavailable')
  }
}
