/**
 * @iii-dev/console-ui — the module surface injected worker UI imports.
 *
 * At runtime the console's import map resolves this specifier to
 * `/vendor/console-ui.js`, which re-exports the running SPA's engine
 * client, curated component library, and theme hook from
 * `window.__III_CONSOLE__` — one React tree, zero bytes bundled per
 * worker. This package is the compile-time face of that module: keep it
 * `external` in every worker UI build (the js entry throws if bundled).
 *
 * Component prop types are hand-modeled on the console's real components
 * (ade/web/src/components/ui, lib/markdown, lib/syntax) and checked
 * against them by ade/web/src/lib/console-ui-conformance.test.ts —
 * declared props must stay accepted by the real components. The console's
 * own components may accept more (Radix pass-through props); this file
 * declares the supported authoring surface.
 */

import type * as React from 'react'

/* ── the engine client ──────────────────────────────────────────────── */

/**
 * The tab's live engine client, narrowed for extensions: shared by the
 * whole tab, so `dispose()` is deliberately not carried.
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
   * Registers a browser-local handler as `<functionId>::<browserId>`
   * (`metadata.internal = true`): handlers are namespaced per tab. Returns
   * its unregister function.
   */
  on<P = unknown>(functionId: string, handler: (payload: P) => void | Promise<void>): () => void
  /**
   * Observes `source` with `target` (a function registered with `on`, by its
   * full id `<functionId>::<browserId>`). Without `capture` the handler
   * receives the event the observed function returned (the host captures
   * `output` and unwraps the envelope); with `capture` it receives the
   * `Observed` envelope. `deliver` is deprecated and never reaches the engine.
   * Returns its disposer.
   */
  observe(source: string | ObserveSource, target: string, options?: ObserverOptions): () => void
  addConnectionStateListener(handler: (state: unknown) => void): () => void
}

/** The function an extension observes, with its args and filters. */
export interface ObserveSource {
  function_id: string
  /** Unset, the namespace resolves as for a call. */
  namespace?: string
  /** For a function that takes args; its worker's README lists them. */
  args?: Record<string, unknown>
  /**
   * Select calls by `input`, `output`, `error`, `caller` and `metadata`,
   * each with an explicit operator: `{ 'input.session_id': { $eq: id } }`.
   */
  filters?: Record<string, unknown>
  /** What the target receives: the event (`'output'`, the default), the call's `'input'`, or the `'envelope'`. */
  deliver?: 'envelope' | 'input' | 'output'
}

/** Observer options: an explicit id, the metadata sidecar the target receives, and the policy. */
export interface ObserverOptions {
  id?: string
  metadata?: Record<string, unknown>
  max_fires?: number
  expires_in_ms?: number
  max_in_flight?: number
}

/* ── slot contracts ─────────────────────────────────────────────────── */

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

/** What `host.chat.compose` did: handed the draft to a composer (or held it
    for the chat being opened), or, with `ifUnambiguous`, left it alone
    because several chats are open, or, with `sessionId`, left it alone
    because that chat's composer is not mounted. */
export type ComposeResult = 'composed' | 'ambiguous' | 'unavailable'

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
  onUseAnswer(questionIndex: number, proposal: { option?: string; text?: string }): void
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
  /**
   * Whether the console shows this page. Updates while mounted when the
   * user switches pane tabs or mobile columns. Always true in the standalone
   * shell. Independent of window focus and document visibility. Older
   * consoles omit this prop.
   */
  visible?: boolean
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
   * tab; absent on consoles older than this declaration.
   */
  paneId?: string
  /**
   * Close the pane hosting this page (a split drops the column; a
   * single-column tab detaches back to the attach affordance). Pass it to
   * `PageHeader`'s `onClose` — every page header carries the standard ✕.
   * Absent when the page renders outside a closable pane.
   */
  onRequestClose?: () => void
  /**
   * The active chat conversation's working directory, live: the page
   * re-renders with the new value when the user picks another folder in
   * chat, so filesystem-shaped pages can follow along. `null`/absent when
   * no conversation is active or none is set.
   */
  workingDir?: string | null
  /** Latest context sent through `host.panels.open()` for this page. */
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
  /**
   * Contribute commands while mounted: rows in the command palette, and keys
   * that fire only while focus is inside this pane. Register in an effect and
   * return its remover. Absent on older consoles; feature-detect.
   */
  commands?: PageCommandsApi
}

/** A binding in the console's shortcut syntax: `Mod+S`, `Shift+Enter`, or a
    sequence of chords separated by a space, `G L`. */
export type PageShortcut = string | { mac: readonly string[]; other: readonly string[] }

/** One thing a page can do for the keyboard; the palette lists it as
    `Page: Title` with its key on the right. */
export interface PageCommand {
  /** Unique within the page; the console namespaces it with the page id. */
  id: string
  title: string
  detail?: string
  keywords?: readonly string[]
  /** Honoured for commands registered by a mounted page only, while focus is
      inside its pane. A key the console already uses is refused with a
      warning; the row stays. */
  shortcut?: PageShortcut
  /** Fire while the caret is in a field. Default false. */
  firesWhileTyping?: boolean
  /** Checked when the palette opens and before the command runs; false hides
      the row and ignores the key. */
  enabled?: () => boolean
  run: () => void
}

export interface PageCommandsApi {
  register(commands: readonly PageCommand[]): () => void
}

/** One answer a palette source gives for a query. */
export interface PaletteSourceRow {
  id: string
  title: string
  detail?: string
  meta?: string
  keywords?: readonly string[]
  run: () => void
}

export interface PaletteSearchContext {
  /** The active chat session, for data that lives per conversation. */
  conversationId: string | null
  workingDir: string | null
  signal: AbortSignal
}

/** A live palette source: rows computed per query by a worker, registered
    from setup, alive only while the worker is connected. */
export interface PaletteSource {
  id: string
  title: string
  kind: 'file' | 'item'
  prefix?: string
  minQuery?: number
  /**
   * Answer a typed query in the unfiltered palette too, beside pages and
   * commands. For a small inventory people look up by name; a large one
   * stays behind its prefix. Default false.
   */
  bare?: boolean
  search(query: string, context: PaletteSearchContext): Promise<readonly PaletteSourceRow[]>
}

export interface PaletteOpenOptions {
  query?: string
}

export interface PageRegistration {
  /** kebab-case, unique per tab; convention `<worker>-<name>`. Opened as the `ext:<id>` screen; alone at `#/worker/<scope>/<id>`. */
  id: string
  /** Nav label. */
  title: string
  /**
   * Configuration id whose standard action the Console injects into the page
   * header. Pages declare the relationship here instead of duplicating a
   * configuration button.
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

/**
 * A function-call message as renderers receive it (the fields a worker
 * renderer should rely on; the console may carry more).
 */
export interface FunctionCallMessage {
  id: string
  role: 'function-call'
  functionId: string
  /** Short user-facing action supplied by the agent_call wrapper. */
  description?: string
  input: unknown
  output?: unknown
  durationMs?: number
  running?: boolean
  pendingApproval?: boolean
  createdAt: number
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
 * A function-call renderer. Injected renderers dispatch before the
 * first-party families; `null` always means "fall through".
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
   * non-null render visible in chat without opening the raw call details.
   */
  metadata?: {
    display?: boolean
    /** Keep the display as the card header and expand details underneath it. */
    displayAction?: 'expand'
  }
  /**
   * Redact the raw request/response before the console DISPLAYS OR COPIES
   * it. The card's `raw json` tab renders `message.input` / `message.output`
   * verbatim and its copy button puts the same value on the clipboard, so a
   * card that hides a secret in its own rendering has not contained it —
   * declare the secret here and the host applies it at both exits.
   *
   * A call that waits for approval is decided on its whole request, so its
   * "Show raw" shows, on a click, what this hides. Until then it is not in
   * the page.
   *
   * Consulted only for messages this renderer's `isMatch` claims (the first
   * claiming renderer that declares it wins), once for the request and once
   * for the response.
   *
   * Receives an arbitrary JSON-ish value (object, array, string, number,
   * boolean, `null`, or `undefined` — whatever rode on the wire) and returns
   * the redacted copy. Must be PURE and TOTAL: never mutate the input, never
   * do I/O, never throw for any shape (cycles included). It runs inside the
   * host card's render; a throw is fenced and fails CLOSED — the pane shows
   * a "redaction failed" placeholder rather than the raw value, so a bug
   * here costs you the view, never the secret.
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
  outcome?: 'delivered' | 'delivery_failed' | 'skipped' | 'expired' | 'unregistered' | 'invalidated'
  retirementReason?: 'once_consumed' | 'max_fires' | 'expired' | 'unregistered' | 'invalidated' | 'exhausted'
}

/** Worker-owned presentation hooks for the observers of one function. The
 * base `tryRender` is the source-section hook. Optional detail and display
 * hooks replace the expanded Terminal surface and compact timeline content
 * while the host keeps disclosure and raw-data access. */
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

export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue }

/**
 * Props for a configuration form (the `configForms` slot). Every configurable
 * worker supplies its own interface; JSON Schema validates drafts but never
 * generates UI. Dirty tracking, save/reset, and error mapping stay host-owned.
 */
export interface ConfigFormProps {
  /** Configuration id, e.g. `state`. */
  id: string
  /** `null` = the worker registered a value but no JSON schema. */
  schema: Record<string, unknown> | null
  value: JsonValue
  onChange(next: JsonValue): void
  /** JSON-pointer → message, merged client + server validation. */
  errors?: ReadonlyMap<string, string>
  /** Deep-link focus request; honoring it is the override's job. */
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

/** Provider-owned editor rendered inside the chat model picker. */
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

/** Props a chat footer turn-summary receives. */
export interface SessionTurnSummaryProps {
  sessionId: string
  /** Whether this session is currently producing a turn. */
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

/** Props a composer toolbar action receives. */
export interface ComposerActionProps {
  /** Active session id, or `null` while the conversation has none yet. */
  sessionId: string | null
  /** Whether this session is currently producing a turn. */
  isStreaming: boolean
}

/**
 * An icon-sized action rendered in the composer's toolbar, beside the
 * attach button. Duplicate `id`: last registration wins.
 */
/**
 * The keyboard and palette face of a composer action: the console lists it
 * as `Chat: Title` and fires it while focus is in the chat pane, the same
 * way a page's own commands work. `run` must not need the rendered
 * component: it runs from the palette too, with nothing hovered or pressed.
 * Ignored by consoles before this field existed; feature-detect nothing,
 * the action still renders.
 */
export type ComposerActionCommand = Pick<
  PageCommand,
  'title' | 'detail' | 'keywords' | 'shortcut' | 'firesWhileTyping' | 'enabled' | 'run'
>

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

/** Props for a worker-owned annotation detail rendered in the transcript. */
export interface TranscriptAnnotationProps {
  version: number
  summary: string
  data: JsonValue
}

/** A transcript annotation renderer, selected by its exact annotation id. */
export interface TranscriptRendererRegistration {
  id: string
  render: React.ComponentType<TranscriptAnnotationProps>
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

/**
 * What `setup(host)` receives. Every registrar returns an unregister fn AND
 * is auto-tracked: the loader runs all of them on dispose.
 */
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

/** What a worker's mention get function answers for one id. */
export interface MentionView {
  id: string
  label: string
  hint?: string
  description?: string
  icon?: string
  color?: string
  fields?: MentionField[]
  open?: MentionOpen
  summary?: string
  /** The worker's domain object — what its own preview renders from. */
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
 * A worker's own drawing of its mentions: the preview card a pill shows on
 * hover (about 22rem wide). The generic card covers the rest.
 */
export interface MentionRendererRegistration {
  provider: string
  Preview: React.ComponentType<MentionRendererProps>
}

export interface Host {
  iii: ExtensionIii
  /** The curated component record — same components as the named exports below. */
  components: Record<string, React.ComponentType<any>>
  useTheme(): 'light' | 'dark'
  /** Stable namespaced CSS recipes for lists, cards, panels and controls. */
  uiClasses: UiClasses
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
  pages: { register(page: PageRegistration): () => void }
  /**
   * The console's remembered working directories, most recent first — the
   * same list its chat composer offers. A page with its own root picker
   * lists them so both pickers agree on where work happens.
   */
  workspace?: { recentDirectories(): string[] }
  /** Best-effort visible-screen lease for finite foreground work (e.g. dictation).
   * Release on completion/error/cancel; also auto-released on script dispose.
   * Absent on older consoles; feature-detect. Not a background-execution API. */
  screen?: { keepAwake(): () => void }
  /**
   * Palette rows for a page this script owns, alive exactly as long as the
   * script. For a page that may not be open yet; `run` usually calls
   * `panels.open`. Keys are honoured only through `PageRenderProps.commands`.
   * Absent on older consoles; feature-detect.
   */
  commands?: {
    register(pageId: string, commands: readonly PageCommand[]): () => void
  }
  /** Live palette sources and a way to open the palette on a query. Absent
      on older consoles; feature-detect. */
  palette?: {
    registerSource(source: PaletteSource): () => void
    open(options?: PaletteOpenOptions): void
  }
  functionCalls: {
    register(renderer: FunctionCallRenderer): () => void
  }
  /**
   * Optional on consoles that predate source-specific observer activity UI.
   * Feature-detect before registering when a worker supports older consoles.
   */
  observerRenderers?: {
    register(renderer: ObserverActivityRenderer): () => void
  }
  /**
   * Optional on older consoles. Feature-detect before opening contextual
   * pages when a worker must remain compatible with them.
   */
  panels?: {
    /** Place/reuse a registered page and deliver its worker-defined context. */
    open(request: PanelOpenRequest): void
    /**
     * Place/reuse any workspace screen (a built-in one like `traces`
     * included) from this browser, in the tab on screen: optimistic, with no
     * bus round trip, unlike `ade::workspace::open`. Throws on an unknown
     * screen. Optional on consoles that predate it: feature-detect with
     * `host.panels?.openScreen`.
     */
    openScreen?(request: ScreenOpenRequest): void
  }
  /**
   * Optional on consoles that predate floating overlays. Feature-detect with
   * `host.overlays?.register`; without it a worker falls back to its page.
   */
  overlays?: {
    register(overlay: OverlayRegistration): () => void
  }
  configForms: {
    register(
      configurationId: string,
      component: React.ComponentType<ConfigFormProps>,
      options?: ConfigFormRegistrationOptions,
    ): () => void
  }
  /** Optional on consoles that predate provider-specific configuration UI. */
  providerConfigForms?: {
    register(providerId: string, component: React.ComponentType<ProviderConfigFormProps>): () => void
  }
  /**
   * Chat mentions (`@<provider>(id="…")`). The provider itself is declared by
   * the worker's backend (`metadata.mention` on its get function, see
   * `crates/mention-contract`); this slot only draws its preview. Optional:
   * absent on consoles that predate worker mentions.
   */
  mentions?: {
    registerRenderer(renderer: MentionRendererRegistration): () => void
  }
  /**
   * Optional: absent on consoles that predate session chips. Feature-detect
   * with `host.chat?.registerSessionChip` — newer slot namespaces are always
   * declared optional so worker scripts degrade without casts.
   */
  chat?: {
    /**
     * Open a new, editable human chat draft without sending or creating a
     * session. Returns the draft's conversation id (older consoles return
     * nothing). With `show: false` it is not brought up in the main chat:
     * the caller shows it itself (e.g. `panels.openScreen({ screen:
     * 'chat:<id>' })` beside its page).
     */
    openDraft?(draft: { text: string; title?: string }, options?: { show?: boolean }): string | void
    /**
     * Hand text and files to a chat's composer, the way a drop or a paste
     * would, and put the caret there: the only chat open, else the one used
     * last (never several at once). Files become attachments. Absent on
     * older consoles; feature-detect. Older consoles return nothing.
     */
    compose?(draft: {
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
    }): ComposeResult | void
    registerSessionChip(chip: SessionChipRegistration): () => void
    /** Optional on consoles that predate the footer turn-summary slot. */
    registerTurnSummary?(summary: SessionTurnSummaryRegistration): () => void
    /** Optional on consoles that predate the chat's Context panel sections. */
    registerContextSection?(section: ContextSectionRegistration): () => void
    /** Optional on consoles that predate message blocks in the chat. */
    registerMessageBlockRenderer?(renderer: MessageBlockRendererRegistration): () => void
    /** Optional on consoles that predate the composer toolbar slot. */
    registerComposerAction?(action: ComposerActionRegistration): () => void
    /** Optional on consoles that predate the composer footer control slot. */
    registerComposerControl?(control: ComposerControlRegistration): () => void
    registerTranscriptRenderer?(renderer: TranscriptRendererRegistration): () => void
    /** Optional on consoles that predate worker-driven conversation switching. */
    selectConversation?(sessionId: string): void
    /**
     * Open or reuse a pane pinned to this session, the way a sub-agent row
     * does: a workspace tab already showing it is activated, otherwise a pane
     * opens beside the chat. A host without workspace panes selects the
     * session instead. Feature-detect on older consoles.
     */
    openConversation?(sessionId: string): void
    /**
     * Create or reuse the isolated side chat for a pending decision and open
     * it beside the calling page. Absent on older consoles; feature-detect.
     */
    openDecisionChat?(request: DecisionChatRequest): Promise<DecisionChatHandle>
    /**
     * Bind a pending decision to an existing side chat without creating
     * a copy or adding a workspace column. Returns `null` when no copy exists.
     */
    rebindDecisionChat?(request: DecisionChatRequest): Promise<DecisionChatHandle | null>
    /**
     * Ask the mounted conversation to adopt a validated working directory.
     * Call this only from an explicit user action, such as the user picking
     * a folder in a page that sits beside the chat.
     */
    requestWorkingDirectoryChange?(request: { sessionId: string; path: string }): boolean
    /**
     * Ask the mounted conversation to adopt a reasoning effort — `minimal`,
     * `low`, `medium`, `high`, `xhigh`, or `default` to drop the override;
     * anything else is refused. The page cannot write this itself: the level
     * lives on the console's conversation record and is sent from there on
     * every turn, so a write into session metadata would never reach the next
     * one. Returns whether a mounted conversation took it. Absent on older
     * consoles; feature-detect.
     */
    requestThinkingLevelChange?(request: { sessionId: string; level: string }): boolean
    /**
     * Start a new chat that sends `text`, the way a setup example prompt
     * does: `agent` (a profile id; the default profile when absent) is
     * selected, the first of `models` this machine serves is chosen with its
     * effort (the chat's usual model when none is), and the chat is shown.
     * A profile that is not served leaves the text as a
     * draft to send by hand. Resolves to the chat's session id. Absent on
     * older consoles; feature-detect.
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
export type SetupFn = (host: Host) => void | (() => void) | Promise<void | (() => void)>

/* ── module-level api (same objects the Host carries) ───────────────── */

export declare const iii: ExtensionIii
export declare const components: Record<string, React.ComponentType<any>>
export declare function useTheme(): 'light' | 'dark'
/**
 * `window.confirm` shaped around `ConfirmDialog`: render `dialog` once in the
 * component, then `await confirm({ title, … })` where the native box used to
 * be. Escape, the close control and Cancel resolve `false`; a second call
 * while one is open cancels the first; unmounting cancels whatever is open.
 */
export declare function useConfirm(): {
  confirm: (options: ConfirmOptions) => Promise<boolean>
  dialog: React.ReactNode
}
/** Design-token names, for documentation/tooling; styling just uses `var(--color-*)`. */
export declare const tokens: readonly string[]
/** Stable namespaced CSS recipes; state is expressed through `data-*` attributes. */
export declare const uiClasses: UiClasses

export interface UiClasses {
  readonly list: 'iii-ui-list'
  readonly listGroup: 'iii-ui-list-group'
  readonly listGroupLabel: 'iii-ui-list-group__label'
  readonly listItem: 'iii-ui-list-item'
  readonly listItemIcon: 'iii-ui-list-item__icon'
  readonly listItemContent: 'iii-ui-list-item__content'
  readonly listItemTitle: 'iii-ui-list-item__title'
  readonly listItemDescription: 'iii-ui-list-item__description'
  readonly listItemMeta: 'iii-ui-list-item__meta'
  readonly tree: 'iii-ui-tree'
  readonly treeItem: 'iii-ui-tree-item'
  readonly treeItemIcon: 'iii-ui-tree-item__icon'
  readonly treeItemLabel: 'iii-ui-tree-item__label'
  readonly treeItemCaret: 'iii-ui-tree-item__caret'
  readonly treeItemTrailing: 'iii-ui-tree-item__trailing'
  readonly treeItemMeta: 'iii-ui-tree-item__meta'
  readonly treeItemAction: 'iii-ui-tree-item__action'
  readonly treeItemActions: 'iii-ui-tree-item__actions'
  readonly card: 'iii-ui-card'
  readonly cardHeader: 'iii-ui-card__header'
  readonly cardBody: 'iii-ui-card__body'
  readonly cardHighlight: 'iii-ui-card-highlight'
  readonly collapsibleCard: 'iii-ui-collapsible-card'
  readonly collapsibleCardTrigger: 'iii-ui-collapsible-card__trigger'
  readonly collapsibleCardContent: 'iii-ui-collapsible-card__content'
  readonly collapsibleCardContentInner: 'iii-ui-collapsible-card__content-inner'
  readonly panel: 'iii-ui-panel'
  readonly panelHeader: 'iii-ui-panel__header'
  readonly panelBody: 'iii-ui-panel__body'
  readonly chip: 'iii-ui-chip'
  readonly icon: 'iii-ui-icon'
  readonly tableViewport: 'iii-ui-table-viewport'
  readonly tableFrame: 'iii-ui-table-frame'
  readonly table: 'iii-ui-table'
  readonly tableHeader: 'iii-ui-table__header'
  readonly tableBody: 'iii-ui-table__body'
  readonly tableFooter: 'iii-ui-table__footer'
  readonly tableRow: 'iii-ui-table__row'
  readonly tableHead: 'iii-ui-table__head'
  readonly tableCell: 'iii-ui-table__cell'
  readonly tableCaption: 'iii-ui-table__caption'
  readonly tabsList: 'iii-ui-tabs-list'
  readonly tab: 'iii-ui-tab'
  readonly tabIcon: 'iii-ui-tab__icon'
  readonly segmentedControl: 'iii-ui-segmented'
  readonly segmentedItem: 'iii-ui-segmented__item'
  readonly field: 'iii-ui-field'
  readonly fieldLabel: 'iii-ui-field__label'
  readonly fieldDescription: 'iii-ui-field__description'
  readonly fieldError: 'iii-ui-field__error'
  readonly checkbox: 'iii-ui-checkbox'
  readonly checkboxControl: 'iii-ui-checkbox__control'
  readonly checkboxInput: 'iii-ui-checkbox__input'
  readonly checkboxMark: 'iii-ui-checkbox__mark'
  readonly checkboxLabel: 'iii-ui-checkbox__label'
  readonly switch: 'iii-ui-switch'
  readonly switchInput: 'iii-ui-switch__input'
  readonly switchThumb: 'iii-ui-switch__thumb'
  readonly settingsSection: 'iii-ui-settings-section'
  readonly settingsSectionHeader: 'iii-ui-settings-section__header'
  readonly settingsSectionCopy: 'iii-ui-settings-section__copy'
  readonly settingsSectionTitle: 'iii-ui-settings-section__title'
  readonly settingsSectionDescription: 'iii-ui-settings-section__description'
  readonly settingsSectionAction: 'iii-ui-settings-section__action'
  readonly settingsList: 'iii-ui-settings-list'
  readonly settingsRow: 'iii-ui-settings-row'
  readonly settingsRowInner: 'iii-ui-settings-row__inner'
  readonly settingsRowCopy: 'iii-ui-settings-row__copy'
  readonly settingsRowLabel: 'iii-ui-settings-row__label'
  readonly settingsRowDescription: 'iii-ui-settings-row__description'
  readonly settingsRowMeta: 'iii-ui-settings-row__meta'
  readonly settingsRowControl: 'iii-ui-settings-row__control'
  readonly motionControl: 'iii-ui-motion-control'
  readonly motionPanel: 'iii-ui-motion-panel'
  readonly motionOverlay: 'iii-ui-motion-overlay'
  /** A page of a picker that slides between pages: `data-active`, `--picker-page-offset`. */
  readonly motionPickerPage: 'iii-ui-motion-picker-page'
  readonly eyebrow: 'iii-ui-eyebrow'
  readonly toolbar: 'iii-ui-toolbar'
  readonly toolbarEnd: 'iii-ui-toolbar__end'
  readonly statusbar: 'iii-ui-statusbar'
  readonly spin: 'iii-ui-spin'
  readonly pulse: 'iii-ui-pulse'
}

/* ── the shared component library ───────────────────────────────────── */

/** A numbered pin with a note, positioned as fractions of the picture. */
export type AnnotationKind = 'pin' | 'rect' | 'arrow'
export type AnnotationTool = AnnotationKind | 'select'
export interface Annotation {
  id: string
  x: number
  y: number
  note: string
  kind?: AnnotationKind
  x2?: number
  y2?: number
  color?: string
  /** What the pin points at, when the page knows: an element, a window, a page. */
  label?: string
}

export interface AnnotationLayerProps {
  annotations: readonly Annotation[]
  /** The picture's pixel size, for the `object-fit: contain` box. */
  image: { width: number; height: number }
  /** Clicks add pins while active. */
  active: boolean
  selectedId?: string | null
  onAdd?: (x: number, y: number) => void
  onSelect?: (id: string | null) => void
  onMove?: (id: string, x: number, y: number) => void
  onRemove?: (id: string) => void
  /** With it, the selected pin opens a callout that edits its note in place. */
  onNote?: (id: string, note: string) => void
  /** The active tool: pin (default) drops pins; rect / arrow draw on drag. */
  tool?: AnnotationTool
  /** Colour for a newly drawn shape. */
  drawColor?: string
  onAddShape?: (kind: 'rect' | 'arrow', x: number, y: number) => void
  onResizeShape?: (x2: number, y2: number) => void
  onEndShape?: () => void
  className?: string
  /** The picture element, rendered by the caller. */
  children: React.ReactNode
}
/** Numbered pins over a picture: focusable, Delete removes, arrows nudge. */
export declare const AnnotationLayer: React.ComponentType<AnnotationLayerProps>

export interface AnnotationListProps {
  annotations: readonly Annotation[]
  selectedId?: string | null
  onSelect?: (id: string | null) => void
  onNote: (id: string, note: string) => void
  onRemove: (id: string) => void
  emptyText?: string
  className?: string
}
/** One note field per pin; Enter moves to the next, arrows walk the rows. */
export declare const AnnotationList: React.ComponentType<AnnotationListProps>

export interface AnsiTextProps {
  /** Raw terminal output, ANSI escapes included. */
  text: string
  className?: string
}
/** Terminal text with its ANSI SGR colors mapped onto the design tokens
    (red→alert, green→ok, yellow→warn, blue/cyan/magenta→accent,
    bold→semibold). Extended-color params are consumed, every other
    CSI/OSC sequence is stripped, and pathological input falls back to
    stripped plain text. The console's one ANSI renderer — like
    `CodeEditor`, never bundle an ANSI parser into a worker asset; import
    this instead. Inherits the parent's font, so put it inside a
    whitespace-preserving mono pane (`TerminalStream` does). */
export declare const AnsiText: React.ComponentType<AnsiTextProps>

export type BadgeVariant = 'default' | 'ok' | 'warn' | 'alert' | 'accent'
export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  /** Semantic tone. `ok` is positive, `default` is neutral. */
  variant?: BadgeVariant
}
/** Compact semantic status label shared by the Console and worker UIs. */
export declare const Badge: React.ComponentType<BadgeProps>

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  /** The action looks are `primary`, `secondary` and `destructive` (the
      console's one shadcn Button, Inter 14px). `pill` and `terminal`
      resolve to secondary, `wiggle` to primary; `quiet` (alias `ghost`,
      `icon`) is icon-only chrome resting in the faint ink. */
  variant?: 'primary' | 'secondary' | 'destructive' | 'quiet' | 'ghost' | 'pill' | 'icon' | 'terminal' | 'wiggle'
  /** Heights follow `--spacing-control-*`: sm 32, md/lg 36; `icon-*` are
      squares (xs 24, sm 28, icon 32, lg 36, touch 44). */
  size?: 'sm' | 'md' | 'lg' | 'icon' | 'icon-xs' | 'icon-sm' | 'icon-lg' | 'icon-touch'
  /** Render as the child element (Radix Slot) instead of a `<button>`. */
  asChild?: boolean
}
export declare const Button: React.ComponentType<ButtonProps & React.RefAttributes<HTMLButtonElement>>

export interface CardProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Neutral selected treatment: surface, edge and ink; never accent. */
  selected?: boolean
  interactive?: boolean
}
export declare const Card: React.ComponentType<CardProps & React.RefAttributes<HTMLDivElement>>
export declare const CardHeader: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const CardBody: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
/** Borderless neutral inset for related content that needs emphasis inside a card. */
export declare const CardHighlight: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>

export interface CollapsibleCardProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Controlled expanded state. */
  open?: boolean
  /** Initial expanded state when the component is uncontrolled. */
  defaultOpen?: boolean
  /** Called after the trigger requests an expanded-state change. */
  onOpenChange?(open: boolean): void
  /** Prevent the trigger from changing the expanded state. */
  disabled?: boolean
}
/**
 * Accessible shared card disclosure with an auto-height transition. Content
 * stays mounted while collapsed, and global motion tokens honor reduced motion.
 */
export declare const CollapsibleCard: React.ComponentType<CollapsibleCardProps & React.RefAttributes<HTMLDivElement>>
export type CollapsibleCardTriggerProps = React.ButtonHTMLAttributes<HTMLButtonElement>
export declare const CollapsibleCardTrigger: React.ComponentType<
  CollapsibleCardTriggerProps & React.RefAttributes<HTMLButtonElement>
>
export type CollapsibleCardContentProps = React.HTMLAttributes<HTMLElement>
export declare const CollapsibleCardContent: React.ComponentType<
  CollapsibleCardContentProps & React.RefAttributes<HTMLElement>
>

export type ChipTone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger'
export interface ChipProps extends React.HTMLAttributes<HTMLSpanElement> {
  tone?: ChipTone
  selected?: boolean
}
export declare const Chip: React.ComponentType<ChipProps & React.RefAttributes<HTMLSpanElement>>

export type TableDensity = 'comfortable' | 'compact'
export interface TableProps extends React.TableHTMLAttributes<HTMLTableElement> {
  density?: TableDensity
  /** Keep the first/last cell padding — for a table inside a card or panel. */
  inset?: boolean
}
export declare const TableViewport: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const TableFrame: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const Table: React.ComponentType<TableProps & React.RefAttributes<HTMLTableElement>>
export declare const TableHeader: React.ComponentType<
  React.HTMLAttributes<HTMLTableSectionElement> & React.RefAttributes<HTMLTableSectionElement>
>
export declare const TableBody: React.ComponentType<
  React.HTMLAttributes<HTMLTableSectionElement> & React.RefAttributes<HTMLTableSectionElement>
>
export declare const TableFooter: React.ComponentType<
  React.HTMLAttributes<HTMLTableSectionElement> & React.RefAttributes<HTMLTableSectionElement>
>
export interface TableRowProps extends React.HTMLAttributes<HTMLTableRowElement> {
  interactive?: boolean
  selected?: boolean
}
export declare const TableRow: React.ComponentType<TableRowProps & React.RefAttributes<HTMLTableRowElement>>
export declare const TableHead: React.ComponentType<
  React.ThHTMLAttributes<HTMLTableCellElement> & React.RefAttributes<HTMLTableCellElement>
>
export declare const TableCell: React.ComponentType<
  React.TdHTMLAttributes<HTMLTableCellElement> & React.RefAttributes<HTMLTableCellElement>
>
export declare const TableCaption: React.ComponentType<
  React.HTMLAttributes<HTMLTableCaptionElement> & React.RefAttributes<HTMLTableCaptionElement>
>

export interface ImageViewerProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Image source; `null`/`undefined` renders the unavailable state. */
  src?: string | null
  /** Accessible description of the picture. */
  alt: string
  /** Caption: the attachment name or the file's relative path, never a host path. */
  title?: string
  /** Secondary caption, e.g. a byte size or MIME type. */
  description?: string
  /** Why the source is unavailable, when it is. */
  unavailableReason?: string
  /** Extra controls rendered in the toolbar before Close. */
  actions?: React.ReactNode
}
/**
 * Full-screen image viewer: wheel/pinch zoom about the pointer, drag pans,
 * double-click toggles fit and actual size, `+`/`-`/`0`/`1` and arrows on the
 * keyboard, Escape closes and focus returns to the opener. Handles loading,
 * decode failure, missing source and oversized data URLs without freezing.
 */
export declare const ImageViewer: React.ComponentType<ImageViewerProps>
export interface ImageThumbnailButtonProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'title'> {
  /** What opens: the viewer's caption. */
  title: string
}
/** The opener around a thumbnail: zoom cursor, accessible "View <title>" name. */
export declare const ImageThumbnailButton: React.ComponentType<
  ImageThumbnailButtonProps & React.RefAttributes<HTMLButtonElement>
>

export interface IconButtonProps extends Omit<ButtonProps, 'size'> {
  /** Required accessible name; also the default tooltip content. */
  label: string
  /** The square on the control-height scale: xs 24, sm 28, md 32 (default),
      lg 36, touch 44. */
  size?: 'xs' | 'sm' | 'md' | 'lg' | 'touch'
  tooltip?: React.ReactNode | false
  tooltipSide?: 'top' | 'right' | 'bottom' | 'left'
}
export declare const IconButton: React.ComponentType<IconButtonProps & React.RefAttributes<HTMLButtonElement>>

export interface ConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The question, naming the thing at stake: `Delete index.html?`. */
  title: string
  /** One or two plain sentences: what happens, and whether it can be undone. */
  description?: React.ReactNode
  confirmLabel?: string
  cancelLabel?: string
  /** `danger` paints the confirm control in `alert` for destructive actions. */
  tone?: 'default' | 'danger'
  /** The confirmed action. A promise keeps the dialog open (busy) until it
      resolves; a rejection stays open with its message, to try again. */
  onConfirm: () => void | Promise<void>
  onCancel?: () => void
  /** The confirm control's label while an async `onConfirm` runs. */
  busyLabel?: string
}
/**
 * The console's one alert dialog, in place of `window.confirm`: a title, a
 * short description and the actions on their own band, nothing else. Cancel
 * owns initial focus; Escape and the close control cancel.
 */
export declare const ConfirmDialog: React.ComponentType<ConfirmDialogProps>
export type ConfirmOptions = Pick<
  ConfirmDialogProps,
  'title' | 'description' | 'confirmLabel' | 'cancelLabel' | 'tone'
>

/** Root is state-only; compose with `DialogTrigger`/`DialogContent`. */
export interface DialogProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?(open: boolean): void
  modal?: boolean
  children?: React.ReactNode
}
export declare const Dialog: React.ComponentType<DialogProps>
export interface DialogTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  asChild?: boolean
}
export declare const DialogTrigger: React.ComponentType<DialogTriggerProps>
export declare const DialogClose: React.ComponentType<DialogTriggerProps>
export interface DialogContentProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'className'> {
  className?: string
  /** The corner ✕ (default true). */
  showCloseButton?: boolean
  /** The element to focus as the dialog opens (Base UI); default: the first tabbable. */
  initialFocus?: boolean | React.RefObject<HTMLElement | null> | (() => HTMLElement | null | undefined | boolean)
  finalFocus?: boolean | React.RefObject<HTMLElement | null>
}
/** Portalled, centered, with overlay and close affordance built in. */
export declare const DialogContent: React.ComponentType<DialogContentProps>
export declare const DialogTitle: React.ComponentType<React.HTMLAttributes<HTMLHeadingElement>>
export declare const DialogDescription: React.ComponentType<React.HTMLAttributes<HTMLParagraphElement>>

export interface DropdownMenuProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?(open: boolean): void
  modal?: boolean
  children?: React.ReactNode
}
export declare const DropdownMenu: React.ComponentType<DropdownMenuProps>
export interface DropdownMenuTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  asChild?: boolean
}
export declare const DropdownMenuTrigger: React.ComponentType<DropdownMenuTriggerProps>
export interface DropdownMenuContentProps extends React.HTMLAttributes<HTMLDivElement> {
  side?: 'top' | 'right' | 'bottom' | 'left'
  align?: 'start' | 'center' | 'end'
  sideOffset?: number
  /** As the menu opens and moves focus into itself; `preventDefault()`
      keeps that focus from its first item, to focus another control. */
  onOpenAutoFocus?(event: Event): void
  /** As the menu closes and hands focus back to its trigger; `preventDefault()`
      leaves focus where an item's action put it. */
  onCloseAutoFocus?(event: Event): void
}
export declare const DropdownMenuContent: React.ComponentType<DropdownMenuContentProps>
export interface DropdownMenuItemProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'onClick' | 'onSelect'> {
  disabled?: boolean
  /** The row's activation (Base UI's `onClick`, kept under the first API's name). */
  onSelect?(event: React.SyntheticEvent<HTMLDivElement>): void
  onClick?: React.MouseEventHandler<HTMLElement>
  /** `false` keeps the menu open after the row is activated (a multi-select toggle). */
  closeOnClick?: boolean
}
export declare const DropdownMenuItem: React.ComponentType<DropdownMenuItemProps>
/**
 * A group heading. It must sit inside `DropdownMenuGroup` (or a radio group):
 * outside one, Base UI throws "MenuGroupContext is missing" when the menu
 * opens and the page crashes.
 */
export declare const DropdownMenuLabel: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const DropdownMenuSeparator: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const DropdownMenuGroup: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export interface DropdownMenuCheckboxItemProps extends DropdownMenuItemProps {
  checked?: boolean
  indeterminate?: boolean
  onCheckedChange?(checked: boolean): void
  /** Checked-state icon (a Lucide element); defaults to a checkmark. */
  indicator?: React.ReactNode
}
/** A toggle row, the mark at the end of the row. `closeOnClick={false}` keeps the menu open across toggles. */
export declare const DropdownMenuCheckboxItem: React.ComponentType<DropdownMenuCheckboxItemProps>
export interface DropdownMenuRadioGroupProps extends React.HTMLAttributes<HTMLDivElement> {
  value?: string
  onValueChange?(value: string): void
}
export declare const DropdownMenuRadioGroup: React.ComponentType<DropdownMenuRadioGroupProps>
export interface DropdownMenuRadioItemProps extends DropdownMenuItemProps {
  value: string
}
/** A single-choice row inside `DropdownMenuRadioGroup`; the chosen one wears the check. */
export declare const DropdownMenuRadioItem: React.ComponentType<DropdownMenuRadioItemProps>
export interface DropdownMenuSubProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?(open: boolean): void
  children?: React.ReactNode
}
/** A nested menu: `SubTrigger` is a row (with the tree caret) that pushes into `SubContent` beside it. */
export declare const DropdownMenuSub: React.ComponentType<DropdownMenuSubProps>
export interface DropdownMenuSubTriggerProps extends React.HTMLAttributes<HTMLDivElement> {
  disabled?: boolean
}
export declare const DropdownMenuSubTrigger: React.ComponentType<DropdownMenuSubTriggerProps>
export interface DropdownMenuSubContentProps extends React.HTMLAttributes<HTMLDivElement> {
  sideOffset?: number
  alignOffset?: number
}
export declare const DropdownMenuSubContent: React.ComponentType<DropdownMenuSubContentProps>

export interface EmptyStateAction {
  label: string
  onClick: () => void
}
export interface EmptyStateProps {
  icon?: React.ComponentType<{ className?: string }>
  title: string
  description: string
  /** The one action of a full cell. `actions` adds more (first is primary). */
  action?: EmptyStateAction
  actions?: readonly EmptyStateAction[]
  /** Inside a card or a list: no cell, 13px title, tighter padding. */
  compact?: boolean
  className?: string
}
export declare const EmptyState: React.ComponentType<EmptyStateProps>

export interface ErrorBoundaryProps {
  children: React.ReactNode
  fallback?: (error: Error) => React.ReactNode
}
export declare const ErrorBoundary: React.ComponentType<ErrorBoundaryProps>

/** One side of a `FileDiff` — a whole file's text, not a patch. */
export interface FileDiffSide {
  /** Display name; also infers the syntax-highlight language. */
  name: string
  contents: string
}
export type FileDiffEditState = 'loading' | 'ready' | 'error'
export interface FileDiffProps {
  /** Pass empty `contents` for a created (old) / deleted (new) file. */
  oldFile: FileDiffSide
  newFile: FileDiffSide
  diffStyle?: 'unified' | 'split'
  /** Long lines wrap by default; `'scroll'` preserves strict columns. */
  overflow?: 'scroll' | 'wrap'
  /** Intraline emphasis. `'none'` keeps only whole-line highlighting. */
  lineDiffType?: 'word-alt' | 'word' | 'char' | 'none'
  /** Ignore leading/trailing whitespace when computing changed lines. */
  ignoreWhitespace?: boolean
  /** Render the file body folded; useful for collapse-all review controls. */
  collapsed?: boolean
  /** Expand every unchanged line instead of the compact hunk view. */
  expandUnchanged?: boolean
  /** Hide the built-in file header when the caller supplies its own. */
  disableFileHeader?: boolean
  /** Enable direct editing of the new-file side. The editor loads lazily. */
  edit?: boolean
  /** Receives the complete current new-file body after each edit. */
  onChange?(contents: string): void
  /** Reports whether the lazily loaded inline editor can accept input. */
  onEditStateChange?(state: FileDiffEditState): void
  className?: string
}
/** The console's one file-diff surface — the diff is computed from the two
    full file bodies and rendered by the console's bundled diff engine,
    following the active theme. Like `CodeEditor`, never bundle a diff
    renderer into a worker asset; import this instead. */
export declare const FileDiff: React.ComponentType<FileDiffProps>

/** Controlled string input (`onChange` receives the value, not the event). */
export interface InputProps extends Omit<React.InputHTMLAttributes<HTMLInputElement>, 'onChange' | 'value'> {
  value: string
  onChange: (next: string) => void
  /** @deprecated Inputs preserve case by default; retained for compatibility. */
  preserveCase?: boolean
}
export declare const Input: React.ComponentType<InputProps & React.RefAttributes<HTMLInputElement>>

export interface RawValueInputProps extends Omit<InputProps, 'className'> {
  /** Human label used by the explicit replacement action. */
  label: string
  kind: 'environment' | 'custom'
  replacementLabel: React.ReactNode
  onUseLiteral: () => void
  className?: string
  inputClassName?: string
}
/** Opaque/template editor that only converts to a typed literal explicitly. */
export declare const RawValueInput: React.ComponentType<
  RawValueInputProps & React.RefAttributes<HTMLInputElement>
>

export interface SwitchProps
  extends Omit<React.InputHTMLAttributes<HTMLInputElement>, 'children' | 'className' | 'type'> {
  /** Classes apply to the visual control; native input props stay on the checkbox. */
  className?: string
}
/** Native checkbox semantics with shared switch presentation and touch target. */
export declare const Switch: React.ComponentType<SwitchProps & React.RefAttributes<HTMLInputElement>>

export interface CheckboxProps
  extends Omit<React.InputHTMLAttributes<HTMLInputElement>, 'children' | 'className' | 'type'> {
  /** Classes apply to the label wrapper; native input props stay on the checkbox. */
  className?: string
  /** Text beside the box; otherwise pass `aria-label`. */
  label?: React.ReactNode
  indeterminate?: boolean
}
/** Native checkbox in the shared 18 px box; accent when checked, `Minus` when indeterminate. */
export declare const Checkbox: React.ComponentType<CheckboxProps & React.RefAttributes<HTMLInputElement>>

export declare const List: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const ListGroup: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const ListGroupLabel: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export interface ListItemProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  selected?: boolean
  leading?: React.ReactNode
  label?: React.ReactNode
  description?: React.ReactNode
  trailing?: React.ReactNode
  /**
   * `div` when the row holds its own buttons — a button cannot contain
   * buttons. Selection is then `aria-selected`; the caller owns
   * `role`/`tabIndex`/keys.
   */
  as?: 'button' | 'div'
}
export declare const ListItem: React.ComponentType<ListItemProps & React.RefAttributes<HTMLButtonElement>>

/* ── page chrome: THE layout design system for injected pages ─────────
   Every worker page composes the same five pieces so panes stay visually
   identical across workers (and console-native screens):

     <PageShell>
       <PageHeader icon? title description? actions? onClose={onRequestClose} />
       <PageBody side={panelSide}>
         <PageSidebar>…navigation…</PageSidebar>
         <PageMain>…workspace…</PageMain>
       </PageBody>
     </PageShell>

   PageHeader renders the standard ✕ when `onClose` is present — wire it
   to `PageRenderProps.onRequestClose`. */

export interface PageShellProps extends React.ComponentProps<'div'> {}
/** The pane's root column — fills the pane, `--color-panel` background. */
export declare const PageShell: React.ComponentType<PageShellProps>

/** One row of a page header's ⋯ menu. */
export interface PageHeaderMenuItem {
  id: string
  label: string
  icon?: React.ReactNode
  /** Shown at the row's end, e.g. `⇧⌥G`. */
  shortcut?: string
  /** A toggle: the row shows a check while on. Absent: a plain action. */
  checked?: boolean
  disabled?: boolean
  onSelect(): void
}
export interface PageHeaderProps {
  /** Identity glyph, rendered at 16px in faint ink (any svg fits). */
  icon?: React.ReactNode
  /** The page's human-readable name. Technical identifiers belong in `description`. */
  title?: React.ReactNode
  /** One short descriptor; truncates before anything else gives. */
  description?: React.ReactNode
  /** Free-form middle content (fills the flexible gap before actions). */
  children?: React.ReactNode
  /** Right-side controls, rendered before the close affordance. */
  actions?: React.ReactNode
  /** Close the hosting pane — renders the standard ✕ when present.
      Wire to `PageRenderProps.onRequestClose`. */
  onClose?: () => void
  /** Less frequent controls behind one ⋯ button after the actions; the
      pane's Settings joins this menu. Ignored by older consoles. */
  menu?: readonly PageHeaderMenuItem[]
  className?: string
}
/** The standard pane top bar: slightly raised, hairline bottom edge. */
export declare const PageHeader: React.ComponentType<PageHeaderProps>

export interface PageBodyProps extends React.HTMLAttributes<HTMLDivElement> {
  /** The pane's side of the tab (`PageRenderProps.panelSide`) — `right`
      mirrors the row so the sidebar hugs the pane's outer edge. */
  side?: 'left' | 'right'
}
/** The row under the header; separates children with a hairline gap. */
export declare const PageBody: React.ComponentType<PageBodyProps>

export interface PageSidebarProps extends React.HTMLAttributes<HTMLElement> {
  /** Accessible name used by the aside, toggle, tooltip and resize handle. */
  label?: string
  /** Which outer edge the sidebar hugs. */
  side?: 'left' | 'right'
  /** Optional standard top row rendered beside the stable collapse toggle. */
  header?: React.ReactNode
  /** Compact actions rendered below the toggle in the collapsed rail. */
  collapsedActions?: React.ReactNode
  /**
   * Where the collapse toggle sits in the top row: `inner` (default) hugs the
   * edge against the main column, `outer` hugs the pane's outer edge so the
   * toggle leads the row.
   */
  togglePlacement?: 'inner' | 'outer'
  /** Controlled expanded width. */
  width?: number
  /** Initial expanded width for host-owned state. */
  defaultWidth?: number
  minWidth?: number
  maxWidth?: number
  onWidthChange?: (width: number) => void
  collapsible?: boolean
  collapsed?: boolean
  defaultCollapsed?: boolean
  onCollapsedChange?: (collapsed: boolean) => void
  resizable?: boolean
  /** Host-owned persistence/synchronization key; no storage logic ships in worker bundles. */
  storageKey?: string
  /** Activates the responsive presentation when the page already knows its container is narrow; never changes the saved wide preference. */
  narrow?: boolean
  /** Host-owned PageBody breakpoint for the responsive presentation. */
  narrowBelow?: number
  /** `inline` (default) makes narrow navigation full-width for drill-in flows; `drawer` keeps a rail beside the main column and opens navigation as an overlay. */
  narrowMode?: 'inline' | 'drawer'
  /** Each new value expands the sidebar (opens the drawer when narrow); the first value is the baseline. Lets a rail action reveal its content. */
  expandRequest?: number
  /** Whether picking a button, link or tab inside the open drawer closes it (default `true`). */
  closeDrawerOnSelect?: boolean
}
/** Shared host-owned navigation column; fixed by default, optionally collapsible/resizable. */
export declare const PageSidebar: React.ComponentType<PageSidebarProps>

/** The primary workspace column: `--color-panel`, takes what's left. */
export declare const PageMain: React.ComponentType<React.HTMLAttributes<HTMLElement>>

export declare const Panel: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const PanelHeader: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>
export declare const PanelBody: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>

export interface SelectOption<T extends string = string> {
  value: T
  label: string
  /** Optional hover tooltip on the option row. */
  title?: string
  /** Supporting copy shown below the label in menus and mobile sheets. */
  description?: string
  disabled?: boolean
}
export interface SelectGroup<T extends string = string> {
  label: string
  options: SelectOption<T>[]
}
export interface SelectProps<T extends string = string> {
  /** `undefined` (or a value matching no option) renders the `placeholder`. */
  value: T | undefined
  options?: SelectOption<T>[]
  groups?: SelectGroup<T>[]
  onChange: (next: T) => void
  disabled?: boolean
  className?: string
  /** ID applied to the visible trigger so a `<label htmlFor>` can target it. */
  id?: string
  /** Form name. The controlled value is mirrored through a hidden input. */
  name?: string
  /** Stable configuration path applied to the visible trigger for deep-link focus. */
  'data-field'?: string
  appearance?: 'default' | 'inline'
  showChevron?: boolean
  'aria-label'?: string
  'aria-busy'?: boolean
  'aria-invalid'?: React.AriaAttributes['aria-invalid']
  'aria-describedby'?: string
  placeholder?: string
  sheetTitle?: React.ReactNode
  sheetDescription?: React.ReactNode
  /** Render a leading option that clears the selection (calls `onClear`, not `onChange`). */
  allowEmpty?: boolean
  emptyLabel?: string
  onClear?: () => void
  renderGroupHeader?: (group: SelectGroup<T>) => React.ReactNode
}
export declare const Select: <T extends string = string>(props: SelectProps<T>) => React.ReactNode

export interface SegmentedControlOption<T extends string = string> {
  value: T
  label: React.ReactNode
  title?: string
  /** Defaults to a semantic 16px icon inferred from `value`; `false` hides it. */
  icon?: React.ReactNode | false
}
export interface SegmentedControlProps<T extends string = string> {
  value: T
  onChange: (next: T) => void
  options: SegmentedControlOption<T>[]
  className?: string
  itemClassName?: string
  activeItemClassName?: string
  variant?: 'tabs' | 'radio'
  /** Show only the semantic icon and expose each label through Tooltip. */
  iconOnly?: boolean
  'aria-label'?: string
}
export declare const SegmentedControl: <T extends string = string>(props: SegmentedControlProps<T>) => React.ReactNode

export interface SelectorOption<T extends string = string> {
  value: T
  label: string
  description?: string
  keywords?: readonly string[]
  disabled?: boolean
}
export interface SelectorGroup<T extends string = string> {
  label: string
  options: readonly SelectorOption<T>[]
}
export interface SelectorProps<T extends string = string> {
  value: T | undefined
  options?: readonly SelectorOption<T>[]
  groups?: readonly SelectorGroup<T>[]
  onChange: (next: T) => void
  open?: boolean
  onOpenChange?: (open: boolean) => void
  query?: string
  onQueryChange?: (query: string) => void
  shouldFilter?: boolean
  loading?: boolean
  error?: React.ReactNode
  validationMessage?: React.ReactNode
  disabled?: boolean
  invalid?: boolean
  className?: string
  contentClassName?: string
  /** ID applied to the visible trigger so a `<label htmlFor>` can target it. */
  id?: string
  /** Form name. The selected value is mirrored through a hidden input. */
  name?: string
  /** Stable configuration path applied to the visible trigger for deep-link focus. */
  'data-field'?: string
  placeholder?: string
  searchPlaceholder?: string
  emptyMessage?: React.ReactNode
  loadingMessage?: React.ReactNode
  allowEmpty?: boolean
  emptyLabel?: string
  onClear?: () => void
  /** Optional free-form commit for selectors such as arbitrary attribute keys. */
  onCreate?: (query: string) => void
  createOptionLabel?: (query: string) => React.ReactNode
  triggerIcon?: React.ReactNode
  'aria-label': string
  'aria-invalid'?: React.AriaAttributes['aria-invalid']
  'aria-describedby'?: string
}
export declare const Selector: <T extends string = string>(props: SelectorProps<T>) => React.ReactNode

export interface SettingsDeckProps
  extends Omit<React.HTMLAttributes<HTMLDivElement>, 'children' | 'title'> {
  /** Whether the detail level is visible. The overview is shown when false. */
  open: boolean
  /** Collection, summary, or empty state shown at the deck's root level. */
  overview: React.ReactNode
  /** Settings for the selected resource. */
  detail: React.ReactNode
  /** Accessible heading for the selected resource. */
  title: React.ReactNode
  /** Optional context shown below the detail heading. */
  description?: React.ReactNode
  /** Visible label for the back action. Defaults to “Back”. */
  backLabel?: React.ReactNode
  /** More specific screen-reader label for the back action. */
  backAriaLabel?: string
  onBack: () => void
  /** Disable when the consumer owns a more specific deep-link focus target. */
  autoFocusDetail?: boolean
}
/** One-level settings navigation with focus transfer and restoration. Mark a preferred surviving overview target with `data-settings-deck-fallback`. */
export declare const SettingsDeck: React.ComponentType<
  SettingsDeckProps & React.RefAttributes<HTMLDivElement>
>

export interface SettingsSectionProps extends Omit<React.HTMLAttributes<HTMLElement>, 'title'> {
  title?: React.ReactNode
  description?: React.ReactNode
  action?: React.ReactNode
}
/** A titled settings group with an optional section-level action. */
export declare const SettingsSection: React.ComponentType<SettingsSectionProps & React.RefAttributes<HTMLElement>>

/** A bordered group of related settings rows. */
export declare const SettingsList: React.ComponentType<
  React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement>
>

export type SettingsRowLayout = 'auto' | 'inline' | 'stacked'
export interface SettingsRowProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'children'> {
  label: React.ReactNode
  description?: React.ReactNode
  meta?: React.ReactNode
  /** Primary interactive or value control on the trailing edge. */
  control?: React.ReactNode
  /** Optional secondary action, composed after `control`. */
  action?: React.ReactNode
  /** `auto` stacks the trailing slot in narrow containers. */
  layout?: SettingsRowLayout
}
/** A key/value settings row with a responsive trailing control/action slot. */
export declare const SettingsRow: React.ComponentType<SettingsRowProps & React.RefAttributes<HTMLDivElement>>

export interface SettingsFieldControlProps {
  id: string
  name?: string
  'data-field'?: string
  'aria-invalid'?: true
  'aria-describedby'?: string
}
export type SettingsFieldControlSize = 'fit' | 'compact' | 'default' | 'full'
export interface SettingsFieldProps
  extends Omit<SettingsRowProps, 'label' | 'description' | 'meta' | 'control'> {
  id?: string
  name?: string
  /** Stable configuration path used by global-settings deep links. */
  field?: string
  label: React.ReactNode
  description?: React.ReactNode
  meta?: React.ReactNode
  error?: React.ReactNode
  controlSize?: SettingsFieldControlSize
  renderControl: (props: SettingsFieldControlProps) => React.ReactNode
}
/** Labelled settings row with generated IDs, validation ARIA, and standard widths. */
export declare const SettingsField: React.ComponentType<
  SettingsFieldProps & React.RefAttributes<HTMLDivElement>
>

export declare const Skeleton: React.ComponentType<React.HTMLAttributes<HTMLSpanElement>>

export interface StatusDotProps extends React.HTMLAttributes<HTMLSpanElement> {
  tone?: 'accent' | 'alert' | 'warn' | 'ink' | 'ok' | 'ghost'
  pulse?: boolean
}
export declare const StatusDot: React.ComponentType<StatusDotProps>

/** The one "this page is live" mark for page headers: an outlined pill, a
    green dot haloed in its tint and "Live" in 13px Inter; grey "Polling"
    when not live, amber "Unreachable" on `error`. `label` renames the
    words; say what live means here in `title`. Never hand-roll one. */
export interface LiveBadgeProps extends Omit<React.HTMLAttributes<HTMLSpanElement>, 'children'> {
  live: boolean
  error?: boolean
  label?: React.ReactNode
}
export declare const LiveBadge: React.ComponentType<LiveBadgeProps>

/** The console's folder glyph, the one chat shows beside a project: a
    filled folder in the project's colour, or a plain folder in the quiet
    ink without one (a folder that is no project, or all projects). 16px
    (`dot`) beside a name, 20px (`swatch`) as a colour choice. */
export type ProjectFolderColor =
  | 'blue'
  | 'purple'
  | 'teal'
  | 'green'
  | 'amber'
  | 'rose'
  | 'peach'
  | 'periwinkle'
  | 'coral'
  | 'matcha'
  | 'orchid'
  | 'titanium'
export interface ProjectFolderProps {
  color?: ProjectFolderColor
  size?: 'dot' | 'swatch'
  className?: string
}
export declare const ProjectFolder: React.ComponentType<ProjectFolderProps>

export interface StatusPanelProps extends React.HTMLAttributes<HTMLDivElement> {
  variant?: 'info' | 'success' | 'warn' | 'alert'
  icon?: React.ReactNode
  headline: React.ReactNode
  detail?: React.ReactNode
  /** Trailing slot for a retry/dismiss `Button`; never text. */
  action?: React.ReactNode
}
export declare const StatusPanel: React.ComponentType<StatusPanelProps>

export interface TabsProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'dir'> {
  value?: string
  defaultValue?: string
  onValueChange?(value: string): void
  orientation?: 'horizontal' | 'vertical'
  dir?: 'ltr' | 'rtl'
}
export declare const Tabs: React.ComponentType<TabsProps>
export interface TabsListProps extends React.HTMLAttributes<HTMLDivElement> {
  variant?: 'line'
}
export declare const TabsList: React.ComponentType<TabsListProps>
export interface TabsTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  value: string
  /** Defaults to a semantic 16px icon inferred from `value`; `false` hides it. */
  icon?: React.ReactNode | false
}
export declare const TabsTrigger: React.ComponentType<TabsTriggerProps>
export interface TabsContentProps extends React.HTMLAttributes<HTMLDivElement> {
  value: string
  /** Keep the panel mounted while another tab shows (its state, scroll and
      selection survive); `[data-state="inactive"]` then marks it for hiding. */
  forceMount?: true
}
export declare const TabsContent: React.ComponentType<TabsContentProps>

export interface TerminalCommandLineProps {
  /** The command, verbatim — also the hover title and the copy payload. */
  command: string
  /** Prompt glyph, accent ink. Default `'$'`. */
  prompt?: string
  /** Trailing slot for header chips / pills. */
  chips?: React.ReactNode
  /** Render the copy affordance (standard copied/failed flash; the
      clipboard write survives insecure origins). */
  copy?: boolean
  className?: string
}
/** One-line command header — the `$ command` row a terminal-shaped card
    opens with: accent prompt glyph, mono command that ellipsizes with the
    full text riding on `title`, optional trailing chips and copy button.
    Like `CodeEditor`, never carry a private command-line header in a
    worker asset; import this instead. */
export declare const TerminalCommandLine: React.ComponentType<TerminalCommandLineProps>

export interface TerminalStreamProps {
  /** Pane label (`stdout`, `stderr`, `build`), rendered uppercase. */
  label: string
  /** The stream body; renders nothing when empty — the caller decides
      what "no output" should say, if anything. */
  text: string
  /** `'err'` tints the body warn, and nothing more: stderr is the user's
      program failing, not the console failing. Default `'out'`. */
  tone?: 'out' | 'err'
  /** Parse ANSI SGR colors in the body (`AnsiText`); plain otherwise. */
  ansi?: boolean
  /** Collapse behind the expand toggle past this many lines (default 12)… */
  clampLines?: number
  /** …or this many characters (default 2000). */
  clampChars?: number
  className?: string
}
/** Labeled monospace stream pane — the shared rendering for stdout /
    stderr / log bodies in terminal-shaped cards: whitespace preserved,
    long output clamped behind an `expand · N lines / collapse` toggle,
    scrolls within itself, never page-wide. Like `CodeEditor`, never carry
    a private stream pane in a worker asset; import this instead. */
export declare const TerminalStream: React.ComponentType<TerminalStreamProps>

/** The stock shadcn (base-nova, Base UI) tooltip: the inverse pill with an
    arrow. The console mounts the provider (shared delay group) at its root.
    Compose Root/Trigger/Content; the trigger takes its element through
    `render` (Base UI), never Radix `asChild`:

      <Tooltip>
        <TooltipTrigger render={<button aria-label="Save" />} />
        <TooltipContent side="bottom">Save <ShadcnKbd>⌘S</ShadcnKbd></TooltipContent>
      </Tooltip>

    Content defaults to side `top`, sideOffset 4. Keep its text plain (no
    page-ink colours); a shortcut goes in `ShadcnKbd`. */
export interface TooltipProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
  disabled?: boolean
  children?: React.ReactNode
}
export declare const Tooltip: React.ComponentType<TooltipProps>
export interface TooltipTriggerProps extends Omit<React.HTMLAttributes<HTMLElement>, 'className'> {
  className?: string
  /** The element that becomes the trigger; defaults to a `<button>`. */
  render?: ShadcnRender
  /** Open delay in ms (the provider's shared delay otherwise). */
  delay?: number
  /** Close delay in ms. */
  closeDelay?: number
  /** Whether clicking the trigger closes the tooltip (default true). */
  closeOnClick?: boolean
  /** Keeps the tooltip shut; does not disable the trigger element itself. */
  disabled?: boolean
}
export declare const TooltipTrigger: React.ComponentType<TooltipTriggerProps>
export interface TooltipContentProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'className'> {
  className?: string
  side?: 'top' | 'bottom' | 'left' | 'right' | 'inline-start' | 'inline-end'
  sideOffset?: number
  align?: 'start' | 'center' | 'end'
  alignOffset?: number
}
export declare const TooltipContent: React.ComponentType<TooltipContentProps>

/* ── shadcn primitives (Base UI) ─────────────────────────────────────
   The console's shadcn components, exported as they are so a worker's
   chrome reads like the console's own: Inter, the neutral surface ramp,
   the shadcn focus ring. They take the shadcn props, not Radix's
   (`render` in place of `asChild`). */

export type ToggleVariant = 'default' | 'outline'
export type ToggleSize = 'default' | 'sm' | 'lg'
export interface ToggleProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'value'> {
  /** Controlled pressed state; the button carries `aria-pressed`. */
  pressed?: boolean
  defaultPressed?: boolean
  onPressedChange?(pressed: boolean): void
  disabled?: boolean
  /** Identifies the toggle inside a toggle group. */
  value?: string
  variant?: ToggleVariant
  size?: ToggleSize
  /** Replace the rendered element: a Base UI `render` prop. */
  render?: React.ReactElement
}
/** A two-state button (`<button aria-pressed>`): a view switch, an option
    such as "show hidden files". Pressed is the neutral `muted` fill. */
export declare const Toggle: React.ComponentType<ToggleProps & React.RefAttributes<HTMLButtonElement>>

export interface SeparatorProps extends React.HTMLAttributes<HTMLDivElement> {
  orientation?: 'horizontal' | 'vertical'
}
/** A hairline in `border`: 1px tall, or 1px wide and stretched when vertical. */
export declare const Separator: React.ComponentType<SeparatorProps & React.RefAttributes<HTMLDivElement>>

export interface PopoverProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?(open: boolean): void
  modal?: boolean
  children?: React.ReactNode
}
/** A floating panel anchored to its trigger (Base UI popover). */
export declare const Popover: React.ComponentType<PopoverProps>
export interface PopoverTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  render?: React.ReactElement
}
export declare const PopoverTrigger: React.ComponentType<PopoverTriggerProps & React.RefAttributes<HTMLButtonElement>>
export interface PopoverContentProps extends React.HTMLAttributes<HTMLDivElement> {
  side?: 'top' | 'right' | 'bottom' | 'left' | 'inline-start' | 'inline-end'
  align?: 'start' | 'center' | 'end'
  sideOffset?: number
  alignOffset?: number
  collisionPadding?: number
  /** Keep the popup mounted while closed. */
  keepMounted?: boolean
  /** Where focus goes on open: an element, `false` to leave it on the
      trigger, or a function of how it opened (`'keyboard'`, `'mouse'`,
      `'touch'`, `'pen'`, `''`). Defaults to the first tabbable element. */
  initialFocus?:
    | boolean
    | React.RefObject<HTMLElement | null>
    | ((openType: string) => void | boolean | HTMLElement | null)
  /** Where focus goes on close; defaults to the trigger. */
  finalFocus?:
    | boolean
    | React.RefObject<HTMLElement | null>
    | ((closeType: string) => void | boolean | HTMLElement | null)
}
/** The panel: `panel-raised`, 12px radius, hairline ring, floating shadow,
    scaled in from its trigger. */
export declare const PopoverContent: React.ComponentType<PopoverContentProps & React.RefAttributes<HTMLDivElement>>

/* Tabs — Base UI tabs in the shadcn look. `variant="line"` on the list is
   the underlined strip (a page's panel switcher); the default is the muted
   pill track. Values are strings here; Base UI accepts any value. */
export interface ShadcnTabsProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'defaultValue' | 'onChange'> {
  value?: string
  defaultValue?: string
  onValueChange?(value: string): void
  orientation?: 'horizontal' | 'vertical'
}
export declare const ShadcnTabs: React.ComponentType<ShadcnTabsProps>
export interface ShadcnTabsListProps extends React.HTMLAttributes<HTMLDivElement> {
  variant?: 'default' | 'line'
  /** Select a tab as the arrow keys move focus onto it (default: arrows
      only move focus; Enter or Space selects). */
  activateOnFocus?: boolean
}
export declare const ShadcnTabsList: React.ComponentType<ShadcnTabsListProps>
export interface ShadcnTabsTriggerProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'value'> {
  value: string
  disabled?: boolean
}
export declare const ShadcnTabsTrigger: React.ComponentType<ShadcnTabsTriggerProps>
export interface ShadcnTabsContentProps extends React.HTMLAttributes<HTMLDivElement> {
  value: string
  keepMounted?: boolean
}
export declare const ShadcnTabsContent: React.ComponentType<ShadcnTabsContentProps>

/** The shadcn text input: 32px, `rounded-lg`, hairline `input` border. */
export declare const ShadcnInput: React.ComponentType<
  React.InputHTMLAttributes<HTMLInputElement> & React.RefAttributes<HTMLInputElement>
>

export type ShadcnBadgeVariant = 'default' | 'secondary' | 'destructive' | 'outline' | 'ghost' | 'link'
export interface ShadcnBadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  variant?: ShadcnBadgeVariant
}
/** A 20px pill label (`text-xs`); `outline` and `secondary` are the quiet ones. */
export declare const ShadcnBadge: React.ComponentType<ShadcnBadgeProps>

/* Select — Base UI select. Pass `items` (value → label) to the root so the
   trigger's `ShadcnSelectValue` shows the label rather than the raw value. */
export interface ShadcnSelectProps {
  value?: string | null
  defaultValue?: string | null
  onValueChange?(value: string | null): void
  items?: Record<string, React.ReactNode> | ReadonlyArray<{ value: string; label: React.ReactNode }>
  open?: boolean
  onOpenChange?(open: boolean): void
  disabled?: boolean
  name?: string
  children?: React.ReactNode
}
export declare const ShadcnSelect: React.ComponentType<ShadcnSelectProps>
export interface ShadcnSelectTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  size?: 'sm' | 'default'
}
export declare const ShadcnSelectTrigger: React.ComponentType<ShadcnSelectTriggerProps>
export interface ShadcnSelectValueProps extends Omit<React.HTMLAttributes<HTMLSpanElement>, 'children'> {
  placeholder?: React.ReactNode
  children?: React.ReactNode | ((value: unknown) => React.ReactNode)
}
export declare const ShadcnSelectValue: React.ComponentType<ShadcnSelectValueProps>
export interface ShadcnSelectContentProps extends React.HTMLAttributes<HTMLDivElement> {
  side?: 'top' | 'right' | 'bottom' | 'left' | 'inline-start' | 'inline-end'
  align?: 'start' | 'center' | 'end'
  sideOffset?: number
  alignOffset?: number
  /** Overlay the selected item on the trigger (macOS style). Default true. */
  alignItemWithTrigger?: boolean
}
export declare const ShadcnSelectContent: React.ComponentType<ShadcnSelectContentProps>
export interface ShadcnSelectItemProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'children'> {
  value: string
  disabled?: boolean
  label?: string
  children?: React.ReactNode
}
export declare const ShadcnSelectItem: React.ComponentType<ShadcnSelectItemProps>
export declare const ShadcnSelectGroup: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnSelectLabel: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnSelectSeparator: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>

/* DropdownMenu — Base UI menu in the shadcn look (Inter 14px rows, 12px
   muted group labels). Triggers take `render` in place of `asChild`. */
export interface ShadcnDropdownMenuProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?(open: boolean): void
  modal?: boolean
  children?: React.ReactNode
}
export declare const ShadcnDropdownMenu: React.ComponentType<ShadcnDropdownMenuProps>
export interface ShadcnDropdownMenuTriggerProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  render?: React.ReactElement
}
export declare const ShadcnDropdownMenuTrigger: React.ComponentType<ShadcnDropdownMenuTriggerProps>
export interface ShadcnDropdownMenuContentProps extends React.HTMLAttributes<HTMLDivElement> {
  side?: 'top' | 'right' | 'bottom' | 'left' | 'inline-start' | 'inline-end'
  align?: 'start' | 'center' | 'end'
  sideOffset?: number
  alignOffset?: number
}
export declare const ShadcnDropdownMenuContent: React.ComponentType<ShadcnDropdownMenuContentProps>
export declare const ShadcnDropdownMenuGroup: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export interface ShadcnDropdownMenuLabelProps extends React.HTMLAttributes<HTMLDivElement> {
  inset?: boolean
}
/**
 * A group heading. It must sit inside `ShadcnDropdownMenuGroup` (or a radio group):
 * outside one, Base UI throws "MenuGroupContext is missing" when the menu
 * opens and the page crashes.
 */
export declare const ShadcnDropdownMenuLabel: React.ComponentType<ShadcnDropdownMenuLabelProps>
export interface ShadcnDropdownMenuItemProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'onClick'> {
  inset?: boolean
  variant?: 'default' | 'destructive'
  disabled?: boolean
  closeOnClick?: boolean
  onClick?: React.MouseEventHandler<HTMLElement>
}
export declare const ShadcnDropdownMenuItem: React.ComponentType<ShadcnDropdownMenuItemProps>
export interface ShadcnDropdownMenuCheckboxItemProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'onChange'> {
  checked?: boolean
  onCheckedChange?(checked: boolean): void
  disabled?: boolean
  inset?: boolean
}
export declare const ShadcnDropdownMenuCheckboxItem: React.ComponentType<ShadcnDropdownMenuCheckboxItemProps>
export interface ShadcnDropdownMenuRadioGroupProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'onChange' | 'defaultValue'> {
  value?: string
  onValueChange?(value: string): void
}
export declare const ShadcnDropdownMenuRadioGroup: React.ComponentType<ShadcnDropdownMenuRadioGroupProps>
export interface ShadcnDropdownMenuRadioItemProps extends React.HTMLAttributes<HTMLDivElement> {
  value: string
  disabled?: boolean
  inset?: boolean
}
export declare const ShadcnDropdownMenuRadioItem: React.ComponentType<ShadcnDropdownMenuRadioItemProps>
export declare const ShadcnDropdownMenuSeparator: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
/** A right-aligned chord hint inside a menu item. */
export declare const ShadcnDropdownMenuShortcut: React.ComponentType<React.HTMLAttributes<HTMLSpanElement>>

/* Table — plain `<table>` parts in the shadcn look: 40px heads, `p-2`
   cells, hairline row rules, `muted` hover. The table sits in its own
   `overflow-x-auto` container. All DOM props pass through, so a roving
   cursor's `role`/`tabIndex`/`data-*` work as on bare elements. */
export declare const ShadcnTable: React.ComponentType<React.TableHTMLAttributes<HTMLTableElement>>
export declare const ShadcnTableHeader: React.ComponentType<React.HTMLAttributes<HTMLTableSectionElement>>
export declare const ShadcnTableBody: React.ComponentType<React.HTMLAttributes<HTMLTableSectionElement>>
export declare const ShadcnTableRow: React.ComponentType<React.HTMLAttributes<HTMLTableRowElement>>
export declare const ShadcnTableHead: React.ComponentType<React.ThHTMLAttributes<HTMLTableCellElement>>
export declare const ShadcnTableCell: React.ComponentType<React.TdHTMLAttributes<HTMLTableCellElement>>

/* Base UI parts take `render` instead of Radix's `asChild`: pass the element
   the part should render as (`render={<ShadcnButton variant="ghost" />}`)
   and its props merge onto it. */
type ShadcnRender = React.ReactElement

/* Button — the console's one button. `default` is the primary action,
   `secondary` the alternative, `destructive` delete/remove; `ghost` and the
   `icon*` sizes are toolbar chrome. Inter 14px, rounded-xl. */
export type ShadcnButtonVariant = 'default' | 'secondary' | 'outline' | 'destructive' | 'ghost' | 'quiet' | 'hairline' | 'muted' | 'link'
export type ShadcnButtonSize = 'default' | 'xs' | 'sm' | 'lg' | 'touch' | 'icon' | 'icon-xs' | 'icon-sm' | 'icon-lg' | 'icon-touch'
export interface ShadcnButtonProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'className'> {
  className?: string
  variant?: ShadcnButtonVariant
  size?: ShadcnButtonSize
  render?: ShadcnRender
}
export declare const ShadcnButton: React.ComponentType<ShadcnButtonProps & React.RefAttributes<HTMLButtonElement>>

/* Dialog — Base UI dialog in the shadcn look: a 12px-radius popover panel
   over a light blurred scrim, `--dialog-max-width` (default 24rem) wide.
   `ShadcnDialogFooter` is the muted action band. The panel stays under the
   worker's `[data-iii-ui]` scope. */
export interface ShadcnDialogProps {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
  modal?: boolean
  children?: React.ReactNode
}
export declare const ShadcnDialog: React.ComponentType<ShadcnDialogProps>
export interface ShadcnDialogTriggerProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'className'> {
  className?: string
  render?: ShadcnRender
}
export declare const ShadcnDialogTrigger: React.ComponentType<ShadcnDialogTriggerProps>
export declare const ShadcnDialogClose: React.ComponentType<ShadcnDialogTriggerProps>
export interface ShadcnDialogContentProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'className'> {
  className?: string
  /** The corner ✕ (default true). */
  showCloseButton?: boolean
  initialFocus?: boolean | React.RefObject<HTMLElement | null>
  finalFocus?: boolean | React.RefObject<HTMLElement | null>
}
export declare const ShadcnDialogContent: React.ComponentType<ShadcnDialogContentProps>
export declare const ShadcnDialogHeader: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export interface ShadcnDialogFooterProps extends React.HTMLAttributes<HTMLDivElement> {
  showCloseButton?: boolean
}
export declare const ShadcnDialogFooter: React.ComponentType<ShadcnDialogFooterProps>
export declare const ShadcnDialogTitle: React.ComponentType<Omit<React.HTMLAttributes<HTMLHeadingElement>, 'className'> & { className?: string }>
export declare const ShadcnDialogDescription: React.ComponentType<Omit<React.HTMLAttributes<HTMLParagraphElement>, 'className'> & { className?: string }>

/* Tooltip — the same components as `Tooltip`/`TooltipTrigger`/`TooltipContent`,
   kept under these names for already-published worker bundles. */
/** @deprecated Use `TooltipProps`. */
export type ShadcnTooltipProps = TooltipProps
/** @deprecated Use `Tooltip`; this is the same component. */
export declare const ShadcnTooltip: React.ComponentType<TooltipProps>
/** @deprecated Use `TooltipTriggerProps`. */
export type ShadcnTooltipTriggerProps = TooltipTriggerProps
/** @deprecated Use `TooltipTrigger`; this is the same component. */
export declare const ShadcnTooltipTrigger: React.ComponentType<TooltipTriggerProps>
/** @deprecated Use `TooltipContentProps`. */
export type ShadcnTooltipContentProps = TooltipContentProps
/** @deprecated Use `TooltipContent`; this is the same component. */
export declare const ShadcnTooltipContent: React.ComponentType<TooltipContentProps>

/* Card — rounded-xl card with a hairline ring; `size="sm"` tightens it. */
export interface ShadcnCardProps extends React.HTMLAttributes<HTMLDivElement> {
  size?: 'default' | 'sm'
}
export declare const ShadcnCard: React.ComponentType<ShadcnCardProps>
export declare const ShadcnCardHeader: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnCardTitle: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnCardDescription: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnCardAction: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnCardContent: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnCardFooter: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>

/* Progress — a 4px muted track; `value` 0–100 (null = indeterminate).
   Children (a label, the value) sit above the track. */
export interface ShadcnProgressProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'className'> {
  className?: string
  value: number | null
  max?: number
}
export declare const ShadcnProgress: React.ComponentType<ShadcnProgressProps>

/* Checkbox and Switch — Base UI controls. `onCheckedChange` gets the new
   state first. */
export interface ShadcnCheckedProps extends Omit<React.HTMLAttributes<HTMLElement>, 'className' | 'onChange' | 'defaultChecked'> {
  className?: string
  checked?: boolean
  defaultChecked?: boolean
  indeterminate?: boolean
  disabled?: boolean
  onCheckedChange?: (checked: boolean) => void
}
export declare const ShadcnCheckbox: React.ComponentType<ShadcnCheckedProps>
export declare const ShadcnSwitch: React.ComponentType<Omit<ShadcnCheckedProps, 'indeterminate'>>

/* Textarea — the shadcn field, auto-growing with its content
   (`field-sizing: content`). */
export declare const ShadcnTextarea: React.ComponentType<
  React.TextareaHTMLAttributes<HTMLTextAreaElement> & React.RefAttributes<HTMLTextAreaElement>
>

/* Avatar — a round image with a fallback (initials); `size` sm 24px,
   default 32px, lg 40px. `ShadcnAvatarGroup` overlaps a stack of them. */
export interface ShadcnAvatarProps extends Omit<React.HTMLAttributes<HTMLSpanElement>, 'className'> {
  className?: string
  size?: 'default' | 'sm' | 'lg'
}
export declare const ShadcnAvatar: React.ComponentType<ShadcnAvatarProps>
export declare const ShadcnAvatarImage: React.ComponentType<
  Omit<React.ImgHTMLAttributes<HTMLImageElement>, 'className'> & { className?: string }
>
export declare const ShadcnAvatarFallback: React.ComponentType<
  Omit<React.HTMLAttributes<HTMLSpanElement>, 'className'> & { className?: string }
>
export declare const ShadcnAvatarGroup: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>
export declare const ShadcnAvatarGroupCount: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>

/* Kbd — a muted key cap; `ShadcnKbdGroup` spaces a chord. */
export declare const ShadcnKbd: React.ComponentType<React.HTMLAttributes<HTMLElement>>
export declare const ShadcnKbdGroup: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>

/* Skeleton — a pulsing muted block; size it with your own class. */
export declare const ShadcnSkeleton: React.ComponentType<React.HTMLAttributes<HTMLDivElement>>

/* Dropdown submenu — a row that opens a nested menu to its side. */
export interface ShadcnDropdownMenuSubProps {
  open?: boolean
  onOpenChange?: (open: boolean) => void
  children?: React.ReactNode
}
export declare const ShadcnDropdownMenuSub: React.ComponentType<ShadcnDropdownMenuSubProps>
export interface ShadcnDropdownMenuSubTriggerProps extends Omit<React.HTMLAttributes<HTMLDivElement>, 'className'> {
  className?: string
  inset?: boolean
  disabled?: boolean
}
export declare const ShadcnDropdownMenuSubTrigger: React.ComponentType<ShadcnDropdownMenuSubTriggerProps>
export declare const ShadcnDropdownMenuSubContent: React.ComponentType<ShadcnDropdownMenuContentProps>

export interface CodeEditorHandle {
  focus(): void
  /** Put the cursor on `line` (1-based, clamped), scroll the pane that holds
      the editor so the line sits centered, and focus. Before the editor
      mounts the request is kept and replayed once it does. */
  revealLine(line: number, column?: number): void
  /** Select whole lines `from`..`to` (1-based, inclusive, clamped), scroll
      them into view and focus — how a `#file(path:from-to)` reference opens.
      Absent at runtime on older consoles; guard the call. */
  revealLines(from: number, to: number): void
}
/** A non-empty selection in the editor, 1-based like the gutter. */
export interface CodeEditorSelection {
  startLine: number
  startColumn: number
  endLine: number
  endColumn: number
  text: string
}
/** An action offered on a selection, in a small floating bar above it. */
export interface CodeEditorSelectionAction {
  id: string
  label: string
  icon?: React.ReactNode
  /** A chord that runs the action while text is selected and the editor has
      focus, in the console's shortcut syntax (`Mod+L`); shown beside the label. */
  shortcut?: string
  run(selection: CodeEditorSelection): void
}
/** What Quick Edit rewrites: the selection, or the whole file around it. */
export type CodeEditorQuickEditScope = 'selection' | 'file'
export interface CodeEditorQuickEditRequest {
  /** What the person asked for, trimmed. */
  instruction: string
  scope: CodeEditorQuickEditScope
  /** The selection the prompt was opened on, 1-based. */
  selection: CodeEditorSelection
  /** The whole buffer as it was when the prompt was sent. */
  value: string
  /** Monaco language id of the buffer. */
  language: string
  /** The model picked in the card (`provider::model`); null = the caller's default.
      Absent on consoles without the card's picker. */
  model?: string | null
  /** The reasoning effort picked with it; `default` = the model's own. */
  thinkingLevel?: string
  /** Aborts when the person stops or closes the prompt. */
  signal: AbortSignal
}
/** The caller's side of the editor's inline "edit with AI" prompt. */
export interface CodeEditorQuickEdit {
  /** Text that replaces the selection (or the whole file, for `file`). Reject to show an error. */
  run(request: CodeEditorQuickEditRequest): Promise<string>
  /** Chord that opens the prompt on a selection. Default `Mod+I`. */
  shortcut?: string
  /** The model the card's picker starts on (`provider::model`), e.g. the chat's. */
  model?: string | null
  /** Label for the model when the console has no catalog to pick from. */
  modelLabel?: string | null
}
export interface CodeEditorProps {
  value: string
  onChange(next: string): void
  /** Monaco language id (`'markdown'`, `'json'`, `'yaml'`, …); unknown ids render plain. */
  language: string
  /** Class for the outer wrapper (borders, min-height, width). */
  className?: string
  placeholder?: string
  /** Read-only: content stays selectable/copyable, chrome unchanged. */
  readOnly?: boolean
  /** Inert and dimmed (implies read-only). */
  disabled?: boolean
  autoFocus?: boolean
  id?: string
  'aria-label'?: string
  /** Observes keys bubbling out of the editor (shortcuts like ⌘S) — keys
      the editor consumes for editing never reach it. */
  onKeyDown?: React.KeyboardEventHandler<HTMLDivElement>
  /** Domain identifiers to autocomplete (e.g. SQL table/column names +
      keywords). Non-empty turns on the as-you-type suggest popup and
      registers a completion provider for the current `language`. */
  completions?: readonly string[]
  /** Fill the container and own vertical scrolling instead of growing with
      content: only the visible lines render, so files of thousands of
      lines stay fast. Decided at mount. The default grows with content. */
  fill?: boolean
  /** Line-number gutter, folding and current-line highlight (code files).
      Off by default (prose fields). */
  lineNumbers?: boolean
  /** Soft-wrap long lines. Default true. */
  wordWrap?: boolean
  /** Render the minimap; only meaningful together with `fill`. */
  minimap?: boolean
  /** Code size in px; line height follows at 1.5×. Default 12.5 on 19. */
  fontSize?: number
  /** Actions shown in a discreet floating bar whenever text is selected
      ("Reference in chat", …). Empty or absent: no bar. */
  selectionActions?: readonly CodeEditorSelectionAction[]
  /** Offer Quick Edit on a selection (⌘I by default, plus a "Quick Edit"
      button in the selection bar): an inline prompt whose answer, from
      `run`, replaces the selected code as one undoable edit, then Accept /
      Reject. Absent on older consoles (the prop is ignored). */
  quickEdit?: CodeEditorQuickEdit
  /** The editor's right-click menu, VS Code's: Go to Definition, Rename,
      Format Document, Refactor…, Cut / Copy / Paste, Command Palette, plus
      the selection actions and Quick Edit. Off by default (prose fields). */
  contextMenu?: boolean
  /** Where the reader was (scroll, cursor, selection), from an earlier
      `onViewStateChange`: restored once, when the editor mounts. Opaque. */
  initialViewState?: unknown
  /** The reader's place, reported as they scroll or move the cursor and once
      more as the editor goes away. Decided at mount. Absent on older consoles. */
  onViewStateChange?: (state: unknown) => void
}
/** The console's Monaco-backed code editor — the one editor for every code
    or long-text editing surface, themed by the console's design tokens in
    both themes. Grows with content — put it inside an `overflow-auto` pane.
    Never bundle `monaco-editor` (or any other editor) into a worker asset;
    import this instead. */
export declare const CodeEditor: React.ComponentType<CodeEditorProps & React.RefAttributes<CodeEditorHandle>>

export interface CodeHighlightProps {
  code: string
  /** Prism language id (`'javascript'`, `'python'`, …); unknown ids render plain. */
  language: string
  className?: string
  /** Wrap long lines (`whitespace-pre-wrap`) instead of preserving strict pre. */
  wrap?: boolean
}
export declare const CodeHighlight: React.ComponentType<CodeHighlightProps>

export interface JsonHighlightProps {
  code: string
  className?: string
  wrap?: boolean
}
export declare const JsonHighlight: React.ComponentType<JsonHighlightProps>

export interface MarkdownProps {
  children: string
  className?: string
}
export declare const Markdown: React.ComponentType<MarkdownProps>

export interface MarkdownPreviewProps {
  markdown: string
  className?: string
}
/** `Markdown` inside the standard `bg-bg` pane chrome — the preview
    counterpart to `CodeEditor` for markdown-editing UIs. */
export declare const MarkdownPreview: React.ComponentType<MarkdownPreviewProps>

export type ModelId = string
export type ThinkingLevel = string
export interface ReasoningEffortOption {
  effort: string
  description?: string
}
export interface ModelOption {
  id: ModelId
  label: string
  contextWindow?: number
  supportsThinking?: boolean
  supportsVision?: boolean
  reasoningEfforts?: ReasoningEffortOption[]
}
export interface ModelPickerProps {
  value: ModelId | null
  options: ModelOption[]
  openRequest?: number
  thinkingLevel: ThinkingLevel
  onChange: (next: ModelId) => void
  onThinkingLevelChange: (next: ThinkingLevel) => void
  disabled?: boolean
  loading?: boolean
  showRefresh?: boolean
  placeholder?: string
  showProviderConfiguration?: boolean
  showReasoningEffort?: boolean
  /**
   * A choice that stores no model (the worker resolves one itself). It leads
   * the list, is selected while `value` is null, and its label is the trigger
   * whenever `value` is null, loading and empty catalogs included.
   */
  automatic?: { label: string; onSelect: () => void }
  className?: string
}
/** The Console's responsive searchable model catalog picker. */
export declare const ModelPicker: React.ComponentType<ModelPickerProps>

export interface SecretKeyFieldProps {
  /** Secret name — also the environment variable the key is looked up under. */
  name: string
  /** The field's configuration value: `secret://NAME`, `env://NAME`, `${VAR}`, a literal, or empty. */
  value: string | undefined
  /** Write the field: a `secret://` or `env://` reference, or `undefined` to clear it. */
  onChange: (next: string | undefined) => unknown
  /** Workers allowed to read the key. */
  consumers: readonly string[]
  label?: string
  /** What the consumer reports about the credential (llm-router's provider status). */
  status?: { connected?: boolean; source?: string; error?: string; checking?: boolean; detail?: string }
  keysUrl?: string
  /**
   * The consumer also resolves `env://NAME` through the secrets worker (as
   * llm-router does): offer keeping the key as an environment variable in the
   * project's `.env`. Consoles before it ignore the prop and offer the
   * encrypted store only.
   */
  environment?: boolean
  disabled?: boolean
  className?: string
}
/**
 * One credential, kept by the `secrets` worker: encrypted, with only
 * `secret://NAME` in configuration, or — with `environment` — as a variable
 * in the project's `.env`, with `env://NAME`. Reuses a key found on the
 * machine, keeps a stored one or takes a pasted one; moves a plain-text or
 * `${VAR}` value into the secrets worker; starts the secrets worker when it
 * is not running. Read it from `host.components.SecretKeyField` and fall back
 * to a plain input when absent: Consoles before it do not have it.
 */
export declare const SecretKeyField: React.ComponentType<SecretKeyFieldProps>

export interface WorkerConfigurationDialogProps {
  /** Which worker to open in global Settings; `null` does nothing. */
  configurationId: string | null
  onClose: () => void
}
/**
 * Compatibility bridge for older worker bundles. It forwards to the global
 * Settings modal and renders no local dialog. New pages should declare
 * `configurationId` in `host.pages.register` instead.
 */
export declare const WorkerConfigurationDialog: React.ComponentType<WorkerConfigurationDialogProps>

export interface WorkerConfigurationPanelProps {
  /** The configuration entry to edit (a worker's `<worker>::configuration-id`); `null` renders nothing. */
  configurationId: string | null
  /** Unsaved edits appeared or went away: guard leaving the panel. */
  onDirtyChange?: (dirty: boolean) => void
  /** A save landed; receives the stored value. */
  onSaved?: (value: JsonValue) => void
  className?: string
}
/**
 * One worker's settings inline, where the choice is made (a picker page):
 * the Settings editor — the worker's registered form, validation and the
 * save bar — without the Settings chrome; the surface gives the title and
 * the way back. It fills a flex column and scrolls inside. Read it from
 * `host.components.WorkerConfigurationPanel` and fall back to
 * `WorkerConfigurationDialog` when absent: Consoles before it lack it.
 */
export declare const WorkerConfigurationPanel: React.ComponentType<WorkerConfigurationPanelProps>

export interface DirectoryPickerProps {
  /** The chosen directory (absolute, as the shell worker echoed it). */
  value: string | null
  /** A validated pick — the worker-echoed canonical path. */
  onChange: (dir: string) => void
  locked?: boolean
  disabled?: boolean
  /**
   * An externally-detected problem with the current value (e.g. it no
   * longer validates against the live shell); shown when the picker opens.
   */
  externalError?: string | null
  /** The stack's launch folder, pinned at the top of the projects list. */
  defaultDir?: string | null
  className?: string
  /**
   * `inline`: a text-only trigger for use inside a sentence. `chip`: a
   * dropdown-looking trigger (hover fill and a caret) for a standalone choice.
   */
  triggerAppearance?: 'default' | 'inline' | 'chip'
  /** Trigger copy while no directory has been resolved yet. */
  emptyLabel?: string
  /** `embedded`: only the picker content, inside an existing sheet page. */
  presentation?: 'trigger' | 'embedded'
  /** Called after an embedded picker accepts a directory. */
  onSelect?: () => void
}
/**
 * The chat composer's working-directory picker: the remembered harness
 * projects first, a level-by-level browse over `shell::workspace::*` to
 * add one, live validation of every pick against the shell worker.
 */
export declare const DirectoryPicker: React.ComponentType<DirectoryPickerProps>

export interface WordmarkProps {
  className?: string
  /** `inset`: the large recessed, low-contrast treatment for empty states. */
  appearance?: 'default' | 'inset' | 'loading'
  /** `auto` follows the theme; `ink` and `inverse` pin a variant. */
  tone?: 'auto' | 'ink' | 'inverse'
}
/** The "iii" wordmark. */
export declare const Wordmark: React.ComponentType<WordmarkProps>

/* ── 2026-09 additions: sheets, keys, live regions, labels, strips ───── */

/** Mobile bottom sheet (Radix Dialog underneath); the portal keeps the worker's `data-iii-ui` scope. */
export declare const BottomSheet: React.ComponentType<DialogProps>
export declare const BottomSheetTrigger: React.ComponentType<DialogTriggerProps>
export declare const BottomSheetClose: React.ComponentType<DialogTriggerProps>
export interface BottomSheetContentProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Optional visible heading for simple, single-page sheets. */
  heading?: React.ReactNode
  description?: React.ReactNode
  closeLabel?: string
  headerClassName?: string
  overlayClassName?: string
}
export declare const BottomSheetContent: React.ComponentType<
  BottomSheetContentProps & React.RefAttributes<HTMLDivElement>
>
export declare const BottomSheetTitle: React.ComponentType<
  React.HTMLAttributes<HTMLHeadingElement> & React.RefAttributes<HTMLHeadingElement>
>
export declare const BottomSheetDescription: React.ComponentType<
  React.HTMLAttributes<HTMLParagraphElement> & React.RefAttributes<HTMLParagraphElement>
>

/** One key cap (`<kbd>`); `KeyCombo` composes a chord out of them. */
export declare const Kbd: React.ComponentType<React.HTMLAttributes<HTMLElement>>
export interface KeyComboProps {
  /** Stored binding, e.g. `Mod+K`, `Ctrl+G C`. */
  binding: string
  platform?: 'mac' | 'other'
  className?: string
  capClassName?: string
  /** The last cap shows `1–9` when the chord ends in a digit. */
  digitRange?: boolean
}
export declare const KeyCombo: React.ComponentType<KeyComboProps>

export interface LiveAnnouncement {
  /** Monotonic; a new value re-announces identical text. */
  readonly seq: number
  readonly text: string
  readonly urgency: 'polite' | 'assertive'
}
export interface LiveRegionProps {
  announcement: LiveAnnouncement | null
}
/** Visually hidden polite + assertive ARIA live regions. */
export declare const LiveRegion: React.ComponentType<LiveRegionProps>

export interface BreadcrumbItem {
  /** Authored or machine text; rendered verbatim in mono. */
  label: React.ReactNode
  /** Navigate to this ancestor. Omit on the current (last) item. */
  onClick?: () => void
  /** Stable key when labels can repeat; defaults to the index. */
  key?: string
}
export interface BreadcrumbProps
  extends Omit<React.HTMLAttributes<HTMLElement>, 'children'> {
  /** Root first, current location last. */
  items: readonly BreadcrumbItem[]
  /** Glyph between segments; `/` by default. */
  separator?: React.ReactNode
  /** Emphasise the first item (a bucket, a repository, a workspace root). */
  emphasizeRoot?: boolean
}
/**
 * Horizontal path in the mono voice: ancestors are ghost buttons that
 * navigate, the last item is the current location (`aria-current="page"`).
 * Overflow scrolls horizontally; the path never wraps a `Toolbar`.
 */
export declare const Breadcrumb: React.ComponentType<BreadcrumbProps>

export interface EyebrowProps extends React.HTMLAttributes<HTMLElement> {
  as?: 'span' | 'div' | 'p' | 'h2' | 'h3' | 'h4' | 'header' | 'dt' | 'legend'
  /** `lg` is the section eyebrow: the same 11px, tracked 0.14em. */
  size?: 'md' | 'lg'
}
/** The mono caps label (`uiClasses.eyebrow` is the same look as a class). */
export declare const Eyebrow: React.ComponentType<EyebrowProps>

export interface SearchFieldProps
  extends Omit<React.InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange' | 'type' | 'className'> {
  value: string
  onChange(next: string): void
  /** Visible label; otherwise `aria-label` is required. */
  label?: React.ReactNode
  /** Applies to the wrapper; every other prop (`data-*`, `aria-*`, `autoFocus`…) lands on the input. */
  className?: string
}
/** Search input with a leading magnifier and a clear affordance; Escape clears. */
export declare const SearchField: React.ComponentType<
  SearchFieldProps & React.RefAttributes<HTMLInputElement>
>

export interface ToolbarProps extends React.HTMLAttributes<HTMLElement> {
  /** Trailing slot, pushed to the far end. */
  end?: React.ReactNode
  /** Element to render: `form` for an address bar, `nav` for a rail. */
  as?: 'div' | 'form' | 'nav' | 'header' | 'footer' | 'section'
  /** A vertical toolbar is a 36 px wide rail; `end` sinks to the bottom. */
  orientation?: 'horizontal' | 'vertical'
}
/** Secondary toolbar strip (36 px, raised). Give it an `aria-label`. */
export declare const Toolbar: React.ComponentType<ToolbarProps>
/** Quiet status strip (28 px, faint tabular text); same `end` slot. */
export declare const StatusBar: React.ComponentType<ToolbarProps>

export interface MetaRowItem {
  label: React.ReactNode
  value: React.ReactNode
  /** Colour of the value: status inks, or `ink` (default). */
  tone?: 'ink' | 'ok' | 'warn' | 'alert' | 'accent'
}
export interface MetaRowProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Label/value pairs, values in mono; free-form children (chips) follow. */
  items?: readonly MetaRowItem[]
}
/** The wrapping metadata strip a function-call card opens with. */
export declare const MetaRow: React.ComponentType<MetaRowProps>
export interface ActionLineProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Leading 16 px icon (a Lucide element). */
  icon: React.ReactNode
  tone?: 'accent' | 'warn' | 'ink'
}
/** One action a card reports (`→ url`, `ƒ function`): icon in the tone, body in ink. */
export declare const ActionLine: React.ComponentType<ActionLineProps>
