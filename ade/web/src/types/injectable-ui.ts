/**
 * Injectable console UI — the contract between the console SPA and
 * worker-shipped UI scripts (iii/tech-specs/2026-07-17-injectable-ui).
 *
 * A `script` asset (an observer of `ade::ui::asset` with
 * `{ kind: 'script', path }`) is an ESM module whose default export is
 * `setup(host)`. Everything the script registers goes through `host` so the
 * loader can dispose exactly what the script contributed on hot reload,
 * delete, or worker disconnect. These types are mirrored by the workspace
 * package `@iii-dev/console-ui` (packages/console-ui), which is what worker
 * UI projects link against; the conformance test holds the two together.
 */

import type { UiClasses } from '@iii-dev/console-ui/ui-classes'
import type { useConfirm } from '@/components/ui/ConfirmDialog'
import type {
  IIIConnectionState,
  ObserverOptions,
  ObserveSource,
} from '@/lib/iii-client'
import type { FunctionCallMessage } from '@/types/chat'

export type { ObserverOptions, ObserveSource }

/**
 * The SPA's live engine client, narrowed: the client is shared by the whole
 * tab (traces, chat, every extension), so a script must never be able to
 * tear it down — `dispose()` is deliberately not carried.
 */
export interface ExtensionIii {
  /** `console-<uuid>`, per tab. */
  browserId: string
  /** Calls a function and resolves to its result. */
  call<T = unknown>(
    functionId: string,
    payload?: Record<string, unknown>,
    options?: { timeoutMs?: number; namespace?: string },
  ): Promise<T>
  /** @deprecated the same function as `call` */
  trigger: ExtensionIii['call']
  /**
   * Subscribe a browser-local handler. Handlers are namespaced per tab
   * (`<functionId>::<browserId>`) and default `metadata.internal = true` —
   * multi-tab-safe, catalog-invisible.
   */
  on<P = unknown>(
    functionId: string,
    handler: (payload: P) => void | Promise<void>,
  ): () => void
  /**
   * Observes `source` with `target` (a function registered with `on`, by its
   * full id `<functionId>::<browserId>`). Without `capture` the handler
   * receives the event the observed function returned (the host captures
   * `output` and unwraps the envelope); with `capture` it receives the
   * envelope. `deliver` is deprecated and never reaches the engine.
   * Returns its disposer.
   */
  observe(
    source: string | ObserveSource,
    target: string,
    options?: ObserverOptions,
  ): () => void
  addConnectionStateListener(
    handler: (state: IIIConnectionState) => void,
  ): () => void
}

/** What `@iii-dev/console-ui` (the `/vendor/console-ui.js` shim) re-exports. */
export interface ConsoleApi {
  iii: ExtensionIii
  /**
   * Curated component library — pre-styled by the console's own CSS.
   * Everything else in `src/components/ui/` stays console-private until
   * promoted deliberately.
   */
  // biome-ignore lint/suspicious/noExplicitAny: heterogeneous component props
  components: Record<string, React.ComponentType<any>>
  /** `'light' | 'dark'`, reactive (backed by `html[data-theme]`). */
  useTheme(): 'light' | 'dark'
  /** `window.confirm` over `ConfirmDialog`: `{ confirm, dialog }`. */
  useConfirm: typeof useConfirm
  /** Design-token names, for documentation/tooling; styling just uses `var(--color-*)`. */
  tokens: readonly string[]
  /** Stable namespaced CSS recipes for shared visual patterns. */
  uiClasses: UiClasses
}

/**
 * Where the workspace pane hosting the page sits. `'right'` only for the
 * rightmost column of a multi-column tab — a single-column tab is `'left'`,
 * so pages can treat `'left'` as the default orientation.
 */
export type PanelSide = 'left' | 'right'

/** JSON context sent by an injected renderer to an injected page. */
export interface PanelContextEvent<T extends JsonValue = JsonValue> {
  /** Monotonic per-console-tab id; repeated context still produces an event. */
  id: number
  /** Registered page id that owns this context. */
  pageId: string
  context: T
  /** The chat it was sent from. A chat's own panel gets only that chat's. */
  conversationId?: string | null
}

export interface PanelOpenRequest<T extends JsonValue = JsonValue> {
  /** Registered extension page to place or reuse in the workspace. */
  pageId: string
  /** Worker-defined, JSON-serializable context delivered to that page. */
  context?: T
  /**
   * The chat the page is opened for. Leave it out for the chat the person is
   * using, which is right for anything they just clicked.
   */
  conversationId?: string
}

/** A workspace screen placed from this browser, in the tab on screen. */
export interface ScreenOpenRequest {
  /** `traces`, `workers`, `chat`, `chat:<session-id>`, or `ext:<page-id>`. */
  screen: string
  /** Screen the new column goes beside; a named one is looked for in every
   *  tab, the one on screen first. Defaults to chat. */
  relativeTo?: string
  /** Side of `relativeTo`: `right` (default) or `left`. */
  direction?: 'left' | 'right'
  /** Widths of the tab the screen is placed in, one positive number per
   *  column; ignored when the screen is reused or the count does not match. */
  sizes?: number[]
  /** A screen this one takes the place of, where the tab on screen shows it:
   *  the caller's own earlier screen (a side chat swapping one conversation
   *  for the next, so columns never pile up). Absent there, or ignored by an
   *  older console, the screen is placed as usual. */
  replaces?: string
  /** The column directly on `direction`'s side of `relativeTo` takes the
   *  screen when it shows a session chat (`chat:<id>`): a page's side chat
   *  found from the shared layout, whichever browser opened it. The
   *  workspace's own chat column is never taken. */
  reuseBeside?: boolean
  /** `screen` is an unsent chat draft (`chat:<id>` from `chat.openDraft`):
   *  its title and text are kept with the layout, so a reload or another
   *  browser opens the same draft instead of a missing chat. */
  draft?: { title?: string; text: string }
}

export interface DecisionChatRequest {
  key: string
  sessionId: string
  kind: 'question' | 'held'
  title: string
  agent?: string
  card?: { key: string; title: string }
  board?: { ticket: string; createdAt: string }
  sourceTitle?: string
  createdAt: string
  why?: string
  questionId?: string
  questions?: {
    header: string
    question: string
    options: {
      label: string
      description?: string
      recommended?: boolean
    }[]
  }[]
  held?: {
    functionCallId: string
    functionId: string
    arguments: unknown
  }
  onUseAnswer(
    questionIndex: number,
    proposal: { option?: string; text?: string },
  ): void
}

export interface DecisionChatHandle {
  update(state: { editable: boolean; closed: boolean }): void
  detach(): void
  close(): void
}

/** A page's own tab as the row of its panel shows it. Data only: the console
    draws it. */
export interface LentTab {
  /** The page's own id for it, unique among the tabs it lends. */
  id: string
  /** Shown as plain text. */
  title: string
  /** An image as a `data:image/` address of at most 64 KB. Anything else is
      ignored, and `glyph` shows. */
  icon?: string
  /** Shown without an `icon`. Default: the page's own icon. */
  glyph?: 'globe' | 'private' | 'file' | 'diff' | 'branch' | 'terminal'
  /** In place of the icon: `loading` a circle, `waiting` a raised hand, for a
      tab that needs the person. `asleep` is drawn pale. */
  state?: 'loading' | 'waiting' | 'asleep'
  /** Who has it, beside the title until the pointer is on the tab. */
  mark?: 'agent' | 'agent-resting' | 'person'
  /** What the tooltip and a screen reader add to the title: "An agent works
      here", a file's full path. */
  hint?: string
  /** A small second text after the title, for tabs of the same name: "Staged".
      Plain text. */
  detail?: string
  /** It has unsaved work: a dot where the close is, until one points at it. */
  unsaved?: boolean
  /** The next one opened takes its place, unless the person keeps it
      (`onKeep`). The title is in italics. */
  preview?: boolean
  /** The title's colour, by what Git says of the file. `missing` is struck
      through. */
  tone?: 'added' | 'modified' | 'renamed' | 'deleted' | 'missing'
}

/** A row of a lent tab's right-click menu. */
export interface LentMenuItem {
  /** Unique in the menu. */
  id: string
  label: string
  disabled?: boolean
  /** A line above it. */
  separated?: boolean
  run(): void
}

export interface LentTabs {
  /** `null` while the page is still reading them. With none or `null` the row
      shows the page's own single tab, so there is always a way to the page. */
  tabs: readonly LentTab[] | null
  /** The one the page shows. The row marks it while the page is in front. */
  activeId: string | null
  /** The person picked one. The console brings the page to the front, and after
      a click (not the arrow keys, not a finger) moves the focus to the page's
      `data-autofocus="tab"` once `activeId` is this one: leave both alone.
      `"open tab"` is for an element that also takes it when the page opens. */
  onSelect(id: string): void
  /** The person closes one; the page may ask first. Resolves with whether the
      panel may close, as by its own ×, if that was the last one: `false` when
      the person kept it, or when the page still shows something else, such as
      a terminal below its files. The row shows what `tabs` says either way. A
      list that gets empty in any other way closes nothing. */
  onClose(id: string): Promise<boolean>
  /** Dropped before `beforeId`, or last (`null`). Without it they stay put. */
  onMove?(id: string, beforeId: string | null): void
  /** A double click on a tab with `preview`: it stays. */
  onKeep?(id: string): void
  /** The person gave a tab another name, never an empty one. The row draws the
      field: on a double click (but for a tab with `preview`), and by "Rename"
      in the right-click menu, which it adds. */
  onRename?(id: string, title: string): void
  /** The rows of a tab's right-click menu, asked for when it opens. Holding a
      finger on a tab picks it up instead, so offer them elsewhere too. */
  menu?(id: string): readonly LentMenuItem[]
  /** What the row's + offers for this page. */
  onNew?: { label: string; run(): void }
}

/** Props the host passes to every registered page render component. */
export interface PageRenderProps {
  panelSide: PanelSide
  /** Whether the workspace shows this page. Always true in the standalone shell. */
  visible: boolean
  /**
   * Stable id of the workspace tab whose pane hosts this render — the key
   * for per-tab UI state (workspace tabs persist across reloads). Empty
   * string when the page renders outside a workspace tab.
   */
  tabId: string
  /**
   * Stable id of the pane (column) hosting this render inside that tab —
   * two panes of the same page in one tab get different ids, so state a
   * page keeps per instance (its own folder, its own terminals) keys on
   * this. Persists with the workspace. Empty string outside a workspace
   * tab.
   */
  paneId: string
  /**
   * Close the pane hosting this page (a split drops the column; a
   * single-column tab detaches back to the attach affordance). Pass it to
   * `PageHeader`'s `onClose` — every page header carries the standard ✕.
   * Absent when the page renders outside a closable pane.
   */
  onRequestClose?: () => void
  /**
   * The working directory of the chat in `conversationId`, live: the page
   * re-renders with the new value when the user picks another folder in
   * chat, so filesystem-shaped pages can follow along. `null`/absent when
   * no conversation is active or none is set.
   */
  workingDir?: string | null
  /**
   * Latest context sent through `host.panels.open()` for this page. The event
   * id changes even when the context value is identical, so pages can respond
   * to every user action. Ephemeral: workspace persistence stores the page,
   * not this payload.
   */
  panelContext?: PanelContextEvent
  /**
   * The chat this page belongs to. A page opened from a chat is that chat's:
   * it is on screen only beside it, and this never changes under it. A page
   * every chat shares (`PageRegistration.belongsTo: 'workspace'`, or pinned
   * by the person) gets the chat used last, which does change.
   *
   * Show what belongs to this chat first (its tabs, its terminals, its
   * files), and never another chat's as if it were this one's. It says what
   * to show, not what is allowed.
   */
  conversationId?: string | null
  /**
   * Report unsaved work: `true` or a short label (e.g. the file name) while
   * the page holds something the user would lose, `false` once it is saved
   * or discarded. Closing the pane, its workspace, or the browser tab then
   * asks first. Absent on older consoles; feature-detect before calling.
   */
  setDirty?: (dirty: boolean | string) => void
  /**
   * Contribute commands while mounted: rows in the command palette, and keys
   * that fire only while focus is inside this pane. Register in an effect and
   * return its remover. Absent on older consoles; feature-detect.
   */
  commands?: PageCommandsApi
  /**
   * Lend the page's tabs to the row of its panel, where they stand beside the
   * other pages' tabs, or take them back (`null`). The page then draws neither
   * a strip of its own nor its header: split, expand and close are at the end
   * of the row. Call it from an effect, at once with `tabs: null` and again
   * whenever something shown changes; the last call counts. Absent on older
   * consoles and where no panel is around the page: it draws its own tabs.
   */
  lendTabs?: (tabs: LentTabs | null) => void
  /**
   * Open this page's own settings (`PageRegistration.configurationId`), as the
   * gear of `PageHeader` does: for a page that draws no header, because it
   * lends its tabs. Absent without a `configurationId` and on older consoles.
   */
  openConfiguration?: () => void
  /**
   * Bring this page to the front of its panel, before it asks the person
   * something about one of its lent tabs. It takes no focus. Absent on older
   * consoles and where no panel is around the page.
   */
  bringToFront?: () => void
}

/** A binding in the console's shortcut syntax: `Mod+S`, `Shift+Enter`, or a
    sequence of chords separated by a space, `G L`. */
export type PageShortcut =
  | string
  | { mac: readonly string[]; other: readonly string[] }

/**
 * One thing a page can do for the keyboard. The palette lists it as
 * `Page: Title` with its key on the right, so the key is learned in passing.
 */
export interface PageCommand {
  /** Unique within the page; the console namespaces it with the page id. */
  id: string
  title: string
  detail?: string
  keywords?: readonly string[]
  /** Keys are honoured for commands registered by a mounted page only, and
      only while focus is inside its pane. A key the console already uses is
      refused with a warning; the row stays. */
  shortcut?: PageShortcut
  /** Fire while the caret is in a field. Default false. */
  firesWhileTyping?: boolean
  /** Checked when the palette opens and again before the command runs; false
      hides the row and ignores the key. */
  enabled?: () => boolean
  run: () => void
}

export interface PageCommandsApi {
  register(commands: readonly PageCommand[]): () => void
}

/** One answer a palette source gives for a query. */
export interface PaletteSourceRow {
  /** Unique within the source for this query; the console namespaces it. */
  id: string
  title: string
  detail?: string
  /** Right-hand tag; defaults to the source's title. */
  meta?: string
  keywords?: readonly string[]
  run: () => void
}

export interface PaletteSearchContext {
  /** The active chat session, for data that lives per conversation. */
  conversationId: string | null
  /** The active chat's working directory, when one is set. */
  workingDir: string | null
  /** Set when the palette has moved past this query; drop the answer. */
  signal: AbortSignal
}

/**
 * A live palette source: rows computed per query by a worker, the way an
 * editor's quick open lists files as you type. Registered from a script's
 * setup, so it exists only while the worker is connected.
 */
export interface PaletteSource {
  /** Unique within the script. */
  id: string
  /** Group label in the palette: "Files". */
  title: string
  /** Which kind its rows are; `file` rows get the file icon and answer the
      `#` prefix, `item` is anything else. */
  kind: 'file' | 'item'
  /** A one-character prefix that selects this source alone: `#`. */
  prefix?: string
  /** Fewest characters before the source is asked without its prefix. Default 1. */
  minQuery?: number
  /**
   * Answer a typed query in the unfiltered palette too, beside pages and
   * commands. For a small inventory people look up by name (agents, skills);
   * a large one (tables, files) stays behind its prefix. Default false.
   */
  bare?: boolean
  search(
    query: string,
    context: PaletteSearchContext,
  ): Promise<readonly PaletteSourceRow[]>
}

export interface PaletteOpenOptions {
  /** Text to open with; a prefix (`#`) lands the palette in that mode. */
  query?: string
}

export interface PageRegistration {
  /** kebab-case, unique per tab; convention `<worker>-<name>`. Opened as the `ext:<id>` screen; alone at `#/worker/<scope>/<id>`. */
  id: string
  /** Nav label. */
  title: string
  /**
   * Configuration entry owned by this page. When present, the Console adds
   * the standard configure action to PageHeader and routes it to the global
   * settings modal. Pages must not render a second configuration button.
   */
  configurationId?: string
  /**
   * Whose page this is. `workspace` (the default): the same page whatever
   * chat is on screen, for content that is no chat's (a board, a schedule, a
   * database). `chat`: opened from a chat it belongs to that chat and comes
   * back with it, for a page that shows what one chat is working on (its
   * browser, its files, its terminals). The person can change either for one
   * panel. An older console ignores this and shares every page.
   */
  belongsTo?: 'chat' | 'workspace'
  /** The page body (right pane). Receives `PageRenderProps` — a plain
      `() => <Page />` render stays valid and simply ignores them. */
  render: React.ComponentType<PageRenderProps>
}

/** The collapsed row's words, from `FunctionCallRenderer.rowSummary`. */
export interface FunctionCallRowSummary {
  /** Replaces the function id as the row's title. */
  title: string
  /** Replaces the line under the title, including a failed call's error digest. */
  subtitle?: string
  /**
   * The settled call failed though its output is no `{ error }` envelope (a
   * command that exited nonzero): the row shows the error status. Ignored
   * while the call is pending or running.
   */
  failed?: boolean
}

/**
 * A function-call renderer — the runtime version of the first-party
 * FunctionView families. Dispatch order: injected renderers first (registration
 * order), then the first-party families, then the JSON fallback; first
 * non-null wins, `null` always means "fall through". Host semantics stay
 * host-owned: errors parse before success, the approval bar is never
 * renderer-rendered.
 */
export interface FunctionCallRenderer {
  /** e.g. `state/page.js#renderer` */
  id: string
  /** The host calls `tryRender*` only for function ids claimed here. */
  isMatch(functionId: string): boolean
  tryRender(message: FunctionCallMessage): React.ReactNode | null
  tryRenderRunning?(message: FunctionCallMessage): React.ReactNode | null
  tryRenderPreview?(message: FunctionCallMessage): React.ReactNode | null
  /** Compact settled-state surface shown directly in the chat feed. */
  tryRenderDisplay?(message: FunctionCallMessage): React.ReactNode | null
  FunctionIdLabel?: React.ComponentType<{ functionId: string }>
  primaryTabLabel?: string
  /**
   * Presentation hints owned by the worker. `display` makes a successful
   * non-null render visible in the chat flow while the function's raw
   * request/response details remain collapsed.
   */
  metadata?: {
    display?: boolean
    /** Keep the display as the card header and expand details underneath it. */
    displayAction?: 'expand'
  }
  /**
   * Redact the raw request/response before the card DISPLAYS OR COPIES it —
   * the `raw json` tab renders `message.input` / `message.output` verbatim
   * and its copy button copies the same value, which a renderer's own card
   * cannot contain. The console applies this to both exits (see
   * `rawRedactor` in components/function-call/renderer-registry.tsx);
   * what counts as secret stays the worker's to declare, never the host's.
   *
   * A call that waits for approval is decided on its whole request, so its
   * "Show raw" shows, on a click, what this hides. Until then it is not in
   * the page.
   *
   * Consulted only for messages this renderer's `isMatch` claims (first
   * claiming renderer that declares it wins), once for the request and once
   * for the response.
   *
   * Receives an arbitrary JSON-ish value and returns the redacted copy. Must
   * be pure and total: no mutation, no I/O, no throw for any shape (cycles
   * included). Called during the card's render and fenced — a throw fails
   * CLOSED to a placeholder, never back to the raw value.
   */
  redactRaw?(value: unknown): unknown
  /**
   * Words for the collapsed row of a call this renderer claims. `title`
   * replaces the function id (an agent's own `description` still wins);
   * `subtitle` replaces the line under it, a failed call's error digest
   * included (a pending approval and a gate denial keep theirs). Plain text:
   * the host makes both one line and clips them. Receives the message after
   * `redactRaw`. Pure; a throw or `null` keeps the host's row.
   */
  rowSummary?(message: FunctionCallMessage): FunctionCallRowSummary | null
}

/**
 * A host-normalized observer activity: an observer registered, fired, or
 * retired. The host owns the surrounding message chrome, raw details, and
 * lifecycle controls; observer renderers receive this common shape only to
 * render the source-specific section.
 */
export interface ObserverActivityMessage {
  /** Stable activity/message id. */
  id: string
  kind: 'registration' | 'fired' | 'retirement'
  /** The observed function, e.g. `cron::on-tick`, `state::on-changed`, or a worker's own event source. */
  functionId: string
  /** The observer's args (`{ expression }` for `cron::on-tick`). */
  args?: Record<string, unknown>
  /** The observer's filters (`{ 'input.scope': { $eq: 'orders' } }`). */
  filters?: Record<string, unknown>
  label?: string
  /** What this event means in user-facing prose (`metadata.action`). */
  action?: string
  conditions?: readonly unknown[]
  delivery: { kind: 'notify' } | { kind: 'call'; functionId: string }
  lifecycle: {
    /** Whether the observer remains usable after this activity. */
    state: 'active' | 'retired'
    once: boolean
    maxFires?: number
    expiresAt?: number
    fires: number
  }
  observerId?: string
  payload?: unknown
  firedAt?: number
  note?: string
  outcome?:
    | 'delivered'
    | 'delivery_failed'
    | 'skipped'
    | 'expired'
    | 'unregistered'
    | 'invalidated'
  retirementReason?:
    | 'once_consumed'
    | 'max_fires'
    | 'expired'
    | 'unregistered'
    | 'invalidated'
    | 'exhausted'
}

/** Worker-owned presentation hooks for the observers of one function. The
 * base `tryRender` is the source-section hook. The optional detail and
 * display hooks can replace the expanded Terminal surface and compact
 * timeline row, matching the freedom function-call renderers have while
 * the host retains disclosure behavior and a raw-data escape hatch. */
export interface ObserverActivityRenderer {
  /** e.g. `cron/page.js#observer-activity` */
  id: string
  /** The observed function id (`cron::on-tick`). */
  isMatch(functionId: string): boolean
  /** Source-specific content used by the host's generic detail view. */
  tryRender(activity: ObserverActivityMessage): React.ReactNode | null
  /** Complete expanded Terminal tab. `null` keeps the generic detail view. */
  tryRenderDetails?(activity: ObserverActivityMessage): React.ReactNode | null
  /** Compact clickable timeline content. Do not return interactive children. */
  tryRenderDisplay?(activity: ObserverActivityMessage): React.ReactNode | null
  /** Redact registration/fire raw values before display or copy. */
  redactRaw?(value: unknown): unknown
}

export type JsonValue =
  | null
  | boolean
  | number
  | string
  | JsonValue[]
  | { [key: string]: JsonValue }

/**
 * Props for a configuration form (the `configForms` slot). Every configurable
 * worker has a deliberate interface inside global Settings. The schema
 * validates drafts but does not generate UI; modal chrome, dirty tracking,
 * save/reset, and error mapping stay host-owned.
 */
export interface ConfigFormProps {
  /** Configuration id, e.g. `state`. */
  id: string
  /**
   * `null` means the worker registered a configuration value without a JSON
   * Schema. Forms must still provide a usable interface for that value.
   */
  schema: Record<string, unknown> | null
  value: JsonValue
  onChange(next: JsonValue): void
  /** JSON-pointer → message, merged client + server validation. */
  errors?: ReadonlyMap<string, string>
  /**
   * Deep-link focus request: the decoded fieldPath segments from
   * `#/configuration/workers/<id>/<fieldPath>`. Honoring it is the form's
   * responsibility. Absent when the editor was not opened via a field link.
   */
  focusField?: readonly string[]
  /**
   * Ask workspace Settings to close with the usual unsaved changes prompt.
   * This does not wait for a pane to open. Standalone pages, embedded
   * forms and older hosts omit this callback.
   */
  requestCloseSettings?(): void
}

/** Layout the Console should reserve for a configuration-form override. */
export type ConfigFormLayout = 'contained' | 'full'

export interface ConfigFormRegistrationOptions {
  /**
   * `contained` keeps the standard centered form column and host scroll.
   * `full` gives the override all available width and height; the override
   * must then manage any scrolling inside its own layout.
   */
  layout?: ConfigFormLayout
}

/**
 * Props for a provider-specific editor inside the chat model picker. Provider
 * workers own authentication nuances while the console keeps the router
 * slice, validation, dirty tracking, and save/reset lifecycle authoritative.
 */
export interface ProviderConfigFormProps {
  providerId: string
  schema: Record<string, unknown> | null
  value: JsonValue
  onChange(next: JsonValue): void
  errors?: ReadonlyMap<string, string>
  configured?: boolean
  available?: boolean
  modelCount: number
}

/**
 * Props a session chip receives from the chat host. Chips fetch their own
 * data through `host.iii`; the host only identifies the session and what
 * it already knows about the resolved model.
 */
export interface SessionChipProps {
  sessionId: string
  /** Resolved model id for the session, when known. */
  modelId?: string
  /** Context window (tokens) of the resolved model, from the catalog. */
  contextWindow?: number
  /**
   * A turn is running in this session (the chat's working indicator).
   * Absent from older consoles.
   */
  isStreaming?: boolean
}

/**
 * A per-session status chip rendered in the chat header's right cluster
 * (the `chat` slot). Duplicate `id`: last registration wins — and some
 * ids also supersede a built-in affordance (`context` replaces the
 * host's estimate-based context meter).
 */
export interface SessionChipRegistration {
  /** kebab-case, e.g. `context`; convention `<worker>-<name>` otherwise. */
  id: string
  render: React.ComponentType<SessionChipProps>
}

/**
 * Props a chat footer turn-summary receives. The extension owns the summary
 * data; the host supplies only the active session and its live turn state.
 */
export interface SessionTurnSummaryProps {
  sessionId: string
  isStreaming: boolean
}

/**
 * A compact per-session summary rendered immediately above the composer.
 * Duplicate `id`: last registration wins.
 */
export interface SessionTurnSummaryRegistration {
  /** kebab-case; convention `<worker>-<name>`. */
  id: string
  render: React.ComponentType<SessionTurnSummaryProps>
}

/** What a worker's Context section shows in its header. */
export interface ContextSectionSummary {
  /** Shown beside the title. */
  count?: number
  /** One line kept in the header while the section is folded. */
  brief?: string
  /** A status dot before the brief. */
  tone?: 'accent' | 'alert' | 'warn' | 'ok'
  /** Nothing to show: the section is left out until this turns false. */
  empty?: boolean
  /** Work under way (`2 running`), with a pulsing dot, folded or not. */
  live?: string
}

/** Props a worker's section in the chat's Context panel receives. */
export interface ContextSectionProps {
  sessionId: string
  /** The chat's project folder, when it has one. */
  workingDir?: string
  /** The panel is open: read only while it is. */
  active: boolean
  /** The section is unfolded; absent (older consoles) means it is. */
  open?: boolean
  /** A turn is running; read again when it ends. */
  isStreaming: boolean
  /** The header's count and brief; `empty` leaves the section out. */
  setSummary(summary: ContextSectionSummary): void
}

/**
 * A section of the chat's Context side panel. The console draws its header
 * (title, worker unless it reads the same, count, brief, live mark, fold and
 * drag handle) and keeps where the user put it, folded or hidden; the
 * render draws the body, and stays mounted while folded so its summary
 * keeps up. Duplicate `id`: last registration wins.
 */
export interface ContextSectionRegistration {
  /** kebab-case; convention `<worker>-<name>`. */
  id: string
  title: string
  /**
   * Its first place among the panel's sections, whose own run from 100
   * (Project) to 800 (Tracking) in steps of 100; 1000 when left out. The
   * order the user drags wins.
   */
  order?: number
  render: React.ComponentType<ContextSectionProps>
}

/** One `<tag …>` block the console cut out of a user message for its renderer. */
export interface MessageBlockProps {
  /** The block's tag, as registered. */
  tag: string
  /** The opening tag's `name="value"` attributes, values as written. */
  attributes: Readonly<Record<string, string>>
  /** The text between the tags, without the newlines that frame it. */
  body: string
  /** The chat session the message belongs to, when the console knows it. */
  sessionId?: string
}

/**
 * A worker's renderer for a block it writes into a user message: a
 * `<tag attr="…">`, its body and `</tag>`, each on its own line, standing as
 * its own paragraph (a workflow node's `<workflow_input>`). The console cuts
 * every block of a registered tag out of the bubble and renders it below,
 * in order; the bubble keeps the rest of the text. A tag nobody registered,
 * or one inside code, stays text. Duplicate `tag`: last registration wins.
 */
export interface MessageBlockRendererRegistration {
  /** The tag name the worker writes; matches `^[a-z][a-z0-9_-]*$`. */
  tag: string
  render: React.ComponentType<MessageBlockProps>
}

/**
 * Props a composer action receives. The host supplies the active session
 * and its live turn state; the action owns everything else and hands text
 * back through `host.chat.compose`.
 */
export interface ComposerActionProps {
  /** Active session id, or `null` while the conversation has none yet. */
  sessionId: string | null
  isStreaming: boolean
}

/**
 * The keyboard and palette face of a composer action: the console lists it
 * as `Chat: Title` and fires it while focus is in the chat pane, the same
 * way a page's own commands work. `run` must not need the rendered
 * component: it runs from the palette too, with nothing hovered or pressed.
 */
export type ComposerActionCommand = Pick<
  PageCommand,
  | 'title'
  | 'detail'
  | 'keywords'
  | 'shortcut'
  | 'firesWhileTyping'
  | 'enabled'
  | 'run'
>

/**
 * An icon-sized action rendered in the composer's toolbar, beside the
 * attach button. Duplicate `id`: last registration wins.
 */
export interface ComposerActionRegistration {
  /** kebab-case; convention `<worker>-<name>`. */
  id: string
  render: React.ComponentType<ComposerActionProps>
  /** Optional palette row and shortcut for the same action. */
  command?: ComposerActionCommand
}

/**
 * Props a composer control receives: the active session, its live turn
 * state, and that session's metadata with a writer. The console persists
 * `setMetadata` through its own session-metadata writer (drafts included:
 * the keys land when the session is created), so the control never calls
 * `session::set-meta` itself.
 */
export interface ComposerControlProps {
  /** Active conversation id (a draft's id until its first send). */
  sessionId: string
  isStreaming: boolean
  /** The session's stored metadata. */
  metadata: Readonly<Record<string, unknown>>
  /** Merge keys into the metadata; an `undefined` value removes the key. */
  setMetadata(patch: Record<string, unknown>): void
  /**
   * The session's working directory; `null` when it has none. A control
   * moves it with `host.chat.requestWorkingDirectoryChange`. Absent on
   * consoles that predate it.
   */
  workingDir?: string | null
  /**
   * The composer's options are locked, as the folder beside them is: a turn
   * is running or the harness is unavailable. Absent on consoles that
   * predate it; `isStreaming` is the fallback.
   */
  locked?: boolean
  /**
   * The chat's selected Directory agent profile. A draft's is included: a draft's
   * profile is not in `metadata` until its first send. Absent when the chat has
   * none, and on consoles that predate it; then read `metadata.agent_profile`.
   */
  agentProfile?: { id: string; name?: string; icon?: string; color?: string }
}

/**
 * A compact per-session control rendered in the composer: beside the model
 * picker (a value that applies to the session from its next turn on, the way
 * the model does), or with `placement: 'project'` in the working-directory
 * strip after the folder. Duplicate `id`: last registration wins.
 */
export interface ComposerControlRegistration {
  /** kebab-case; convention `<worker>-<name>`. */
  id: string
  render: React.ComponentType<ComposerControlProps>
  /**
   * `footer` (the default) sits beside the model picker. `project` sits in
   * the working-directory strip above the composer, right after the folder,
   * for what belongs to that folder (its git branch); it shows only where
   * the console shows that strip. `agent` sits right after the agent
   * picker, for what belongs to the chat's agent profile (its run
   * settings); a chat without that picker shows it in the footer.
   * Consoles that predate a placement render the control in the footer.
   */
  placement?: 'footer' | 'project' | 'agent'
  /**
   * The control's name when the composer folds its pickers into a list
   * (a row too narrow for every pill): "Judge" beside the judge's own pill.
   * A control without one fills its row alone, and takes no row when it
   * renders `null`.
   */
  label?: string
}

/**
 * A floating surface the console renders above the workspace whatever page
 * or tab is showing — a live thumbnail, a recording indicator. The
 * component positions itself (`position: fixed`) and opts back into
 * pointer events (the layer itself lets clicks through); it renders for as
 * long as the script is loaded, so it decides on its own when to show
 * something and when to render nothing. Duplicate `id`: last registration
 * wins.
 */
export interface OverlayRegistration {
  /** kebab-case; convention `<worker>-<name>`. */
  id: string
  render: React.ComponentType<OverlayRenderProps>
}

/** What the console hands an overlay on every render. */
export interface OverlayRenderProps {
  /** Active chat session id, as pages get it; absent on older consoles. */
  conversationId?: string | null
}

/** One labelled value of a mention preview card. */
export interface MentionField {
  label: string
  value: string
  /** `neutral` | `info` | `success` | `warning` | `danger`. */
  tone?: string
}

/** What clicking a mention opens: a page, a chat session or an http(s) URL. */
export type MentionOpen =
  | { page: string; context?: JsonValue }
  | { session: string }
  | { url: string }

/**
 * What a worker's mention get function answers for one id — see
 * `crates/mention-contract` (`MentionView`).
 */
export interface MentionView {
  id: string
  label: string
  hint?: string
  description?: string
  icon?: string
  color?: string
  fields?: MentionField[]
  open?: MentionOpen
  /** One line for an agent. */
  summary?: string
  /** The worker's domain object (what its own preview renders from). */
  data?: unknown
  updated_at?: string
}

export interface MentionRendererProps {
  /** The provider's token name, e.g. `kanban`. */
  provider: string
  view: MentionView
  /** Open the mention's target, as clicking its pill does. */
  open(): void
}

/**
 * A worker's own drawing of its mentions. The console's generic card
 * (icon, label, description, fields) is used whenever this is absent or
 * throws.
 */
export interface MentionRendererRegistration {
  /** Token name the renderer draws: `@<provider>(id="…")`. */
  provider: string
  /** Replaces the preview card the pill shows on hover (about 22rem wide). */
  Preview: React.ComponentType<MentionRendererProps>
}

/**
 * What `setup(host)` receives. Every registrar returns an unregister fn AND
 * is auto-tracked: the loader runs all of them on dispose.
 */
/** What `host.chat.compose` did: handed the draft to a composer (or held it
    for the chat being opened), or, with `ifUnambiguous`, left it alone
    because several chats are open, or, with `sessionId`, left it alone
    because that chat's composer is not mounted. */
export type ComposeResult = 'composed' | 'ambiguous' | 'unavailable'

export interface Host {
  iii: ExtensionIii
  components: ConsoleApi['components']
  useTheme: ConsoleApi['useTheme']
  uiClasses: ConsoleApi['uiClasses']
  /** The script's asset path, e.g. `state/page.js`. */
  path: string
  /**
   * Import a module asset (`ade::ui::asset` of kind `module`) on demand, e.g.
   * `host.importModule<typeof import('./xterm')>('ide/xterm.js')`. The
   * console serves modules but never imports them at mount, so code only
   * one view needs stays out of every tab's first load. Resolves to the
   * module namespace; rejects when nothing is served at `/ui/<path>`.
   * Absent on older consoles; feature-detect.
   */
  importModule?<T = unknown>(path: string): Promise<T>
  workspace?: { recentDirectories(): string[] }
  /** Best-effort visible-screen lease for finite foreground work (e.g. dictation).
   * Release on completion/error/cancel; also auto-released on script dispose. */
  screen?: { keepAwake(): () => void }
  pages: {
    register(page: PageRegistration): () => void
  }
  commands: {
    /**
     * Palette rows for a page this script owns, alive exactly as long as the
     * script: removed with its other registrations when the worker leaves.
     * For a page that may not be open yet; `run` usually calls
     * `panels.open`. Keys are not honoured here, only on a mounted page.
     */
    register(pageId: string, commands: readonly PageCommand[]): () => void
  }
  palette: {
    /** A live source of rows, alive as long as the script. */
    registerSource(source: PaletteSource): () => void
    /** Open the palette, optionally on a query or a prefix such as `#`. */
    open(options?: PaletteOpenOptions): void
  }
  functionCalls: {
    register(renderer: FunctionCallRenderer): () => void
  }
  observerRenderers: {
    register(renderer: ObserverActivityRenderer): () => void
  }
  panels: {
    /** Place/reuse a registered page and deliver its worker-defined context. */
    open(request: PanelOpenRequest): void
    /** Place/reuse any workspace screen locally: no bus round trip. */
    openScreen(request: ScreenOpenRequest): void
  }
  overlays: {
    /** A floating surface above the workspace, alive as long as the script. */
    register(overlay: OverlayRegistration): () => void
  }
  configForms: {
    register(
      configurationId: string,
      component: React.ComponentType<ConfigFormProps>,
      options?: ConfigFormRegistrationOptions,
    ): () => void
  }
  providerConfigForms: {
    register(
      providerId: string,
      component: React.ComponentType<ProviderConfigFormProps>,
    ): () => void
  }
  /**
   * Chat mentions (`@<provider>(id="…")`). Providers are declared by the
   * worker's backend (function metadata); this slot only lets a worker draw
   * its own preview. Absent on older consoles; feature-detect.
   */
  mentions?: {
    registerRenderer(renderer: MentionRendererRegistration): () => void
  }
  chat: {
    /**
     * Open a new, editable human chat draft without sending or creating a
     * session. Returns the draft's conversation id (older consoles return
     * nothing). With `show: false` it is not brought up in the main chat:
     * the caller shows it itself (e.g. `panels.openScreen({ screen:
     * 'chat:<id>' })` beside its page).
     */
    openDraft(
      draft: { text: string; title?: string },
      options?: { show?: boolean },
      // biome-ignore lint/suspicious/noConfusingVoidType: an older console's openDraft returns nothing
    ): string | void
    /**
     * Hand text and files to a chat's composer, the way a drop or a paste
     * would, and put the caret there: the only chat open, else the one used
     * last (never several at once). Files become attachments. `inline`
     * appends the text to the end of the draft's last line (a
     * `#file(path:from-to)` reference, say) instead of starting a paragraph
     * of its own.
     */
    compose(draft: {
      text?: string
      files?: File[]
      inline?: boolean
      /**
       * Send the draft once the text lands, rather than leaving it for the
       * user to send. For a surface handing over a whole prompt, where the
       * click already WAS the decision to send. Ignored by a composer that
       * cannot send right now (streaming, blocked): the text stays a draft.
       * Ignored without `sessionId`: a chat the console picked for the
       * caller is sent nothing the person has not seen there.
       */
      submit?: boolean
      /**
       * A screen (such as `ext:ide`) to open the chat beside when the
       * workspace on screen shows none, so the text lands where the person
       * can see it. Ignored where there is no workspace (`#/worker/…`).
       */
      beside?: string
      /**
       * Hand over only when the composer is beyond doubt. With more than
       * one chat open nothing is inserted and `'ambiguous'` comes back, so
       * the caller can offer another way (the clipboard) instead of
       * guessing which chat was meant. Without it, the chat used last gets
       * the text.
       */
      ifUnambiguous?: boolean
      /**
       * The chat session the draft belongs to (a card inside that chat
       * answering for it). Only that chat's composer takes it; when it is
       * not mounted nothing lands and `'unavailable'` comes back. Wins over
       * `beside` and `ifUnambiguous`. Older consoles ignore it and hand the
       * draft to the chat used last.
       */
      sessionId?: string
    }): ComposeResult
    registerSessionChip(chip: SessionChipRegistration): () => void
    registerTurnSummary(summary: SessionTurnSummaryRegistration): () => void
    registerContextSection(section: ContextSectionRegistration): () => void
    registerMessageBlockRenderer(
      renderer: MessageBlockRendererRegistration,
    ): () => void
    registerComposerAction(action: ComposerActionRegistration): () => void
    registerComposerControl(control: ComposerControlRegistration): () => void
    /** Jump the sidebar to this session. Feature-detect on older consoles. */
    selectConversation?(sessionId: string): void
    /**
     * Open or reuse a pane pinned to this session, the way a sub-agent row
     * does: a workspace tab already showing it is activated, otherwise a pane
     * opens beside the chat. A host without workspace panes selects the
     * session instead. Feature-detect on older consoles.
     */
    openConversation?(sessionId: string): void
    /** Create or reuse a decision copy beside the calling page. */
    openDecisionChat?(request: DecisionChatRequest): Promise<DecisionChatHandle>
    /** Bind an existing copy; never creates a copy or opens a column. */
    rebindDecisionChat?(
      request: DecisionChatRequest,
    ): Promise<DecisionChatHandle | null>
    /**
     * Ask the mounted conversation to adopt a validated working directory.
     * Call this only from an explicit user action, such as the user picking
     * a folder in a page that sits beside the chat.
     */
    requestWorkingDirectoryChange?(request: {
      sessionId: string
      path: string
    }): boolean
    /**
     * Ask the mounted conversation to adopt a reasoning effort — one of
     * `THINKING_LEVELS`; anything else is refused. The page cannot write this
     * itself: the level lives on the console's conversation record and is
     * sent from there on every turn, so a write into session metadata would
     * never reach the next one.
     *
     * Returns whether a mounted conversation took it.
     */
    requestThinkingLevelChange?(request: {
      sessionId: string
      level: string
    }): boolean
    /**
     * Start a new chat that sends `text`, the way a setup example prompt
     * does: `agent` (a profile id; the default profile when absent) is
     * selected, the first of `models` this machine serves is chosen with its
     * effort (the chat's usual model when none is), and the chat is shown.
     * A profile that is not served falls back to the chat's default one;
     * the text is sent either way. Resolves to the chat's session id.
     * Absent on older consoles; feature-detect.
     */
    startChat?(request: {
      text: string
      agent?: string
      models?: { provider: string; model: string; effort?: string }[]
    }): Promise<string>
    /**
     * The model the chat would send with: the conversation's (or, with no id,
     * the open chat's) live composer pick, including unsaved drafts, else the
     * model a new chat starts on. `null` only when no model is known at all.
     */
    composerModel?(conversationId?: string | null): string | null
  }
}

/** The ONLY required export of a script asset. */
export type SetupFn = (
  host: Host,
) => void | (() => void) | Promise<void | (() => void)>

export type UiAssetKind = 'script' | 'style' | 'module'

export interface UiAssetRef {
  path: string
  kind: UiAssetKind
  hash: string
}

/**
 * The events of `ade::ui::on-assets-changed`, delivered to the tab's
 * `iii::console::ui-assets` handler: `sync` once, in a call for the tab's
 * observer alone when it is accepted, then `set` and `delete` for every
 * change.
 */
export type UiAssetsEvent =
  | { op: 'sync'; assets: UiAssetRef[] }
  | { op: 'set'; asset: UiAssetRef }
  | { op: 'delete'; path: string }

declare global {
  interface Window {
    __III_CONSOLE__?: {
      React: unknown
      ReactDOM: unknown
      ReactDOMClient: unknown
      JsxRuntime: unknown
      /** `lucide-react`, served as /vendor/lucide-react.js for worker pages
       *  built outside this repo. Nothing in this repo imports it. */
      Lucide: unknown
      /** `@iii-workers/icons`, served as /vendor/icons.js. */
      Icons: unknown
      api: ConsoleApi | null
    }
  }
}
