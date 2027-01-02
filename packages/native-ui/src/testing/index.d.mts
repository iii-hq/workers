/** The test harness of @iii-dev/native-ui (design §10.5). */

import type { FieldKey, TextLook } from '../generated/catalog'
import type { PlacedTile } from '../parts.mjs'

type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export interface Env {
  windowClass: 'compact' | 'wide'
  posture: 'flat' | 'tabletop' | 'book'
  platform: 'android' | 'ios' | 'ipados' | 'macos' | 'web'
  visible: boolean
  theme: 'dark' | 'light'
  locale: string
  online: boolean
  /** Catalogue 5: sent in `init` by a host of catalogue 5 or later. */
  timeZone: string
  /**
   * Catalogue 5: the app's box in dp, sent in `init` and `env` by a host of catalogue 5 or later. The test host
   * sends them only when the test gives them (`env`, or `h.env`): by default the app reads 0.
   */
  width?: number
  height?: number
  /**
   * Catalogue 7: where the screen bends, in dp of that box; null when nothing does. Sent only when the test gives it,
   * with the `posture` it goes with.
   */
  hinge?: { at: number; size: number } | null
  /** Catalogue 12: the app sends files itself (`filesTo`, `?upload=files`), as on a computer. Sent only when the test gives it. */
  sendsFiles?: boolean
  /** Catalogue 13: what the host draws after its `catalog`, while one between them is missing. Sent only when the test gives it. */
  draws?: readonly number[]
}

export declare const DEFAULT_ENV: Readonly<Env>

/** A failure the fake host answers a request with: `calls` handlers throw it. */
export declare class HostError extends Error {
  readonly code: string
  constructor(code: string, message: string)
}

/** The VM stopped for good: `watchdog` (a step passed its deadline), `memory`, `reported` (fatal reportError), `load`, `protocol`, `catalog` (the bundle needs a newer catalogue than the host's). */
export declare class VmFailure extends Error {
  readonly kind: string
}

/** A node in named form: type and prop names, enums and the events mask readable, slots by name. */
export interface NodeView {
  type: string
  id: number
  props?: Record<string, unknown>
  slots?: Record<string, NodeView[]>
  /** A List's items, or a DataGrid's rows (`{key, cells, tones?}`), as the host holds them. */
  items?: Json[]
}

/** A call of one of a message's functions, as a conversation has it. */
export interface TestCall {
  fn: string
  input?: Json
  output?: Json
  state?: 'started' | 'done'
}

/** A testTag, a node id, or `{ type, ...props }` matched against the readable props. */
export type Target = string | number | ({ type?: string } & Record<string, unknown>)

export interface ReadyInfo {
  sdk: string
  catalog: number
  features: string[]
  pages: { name: string; modal: boolean; fullScreen: boolean }[]
  /** Catalogue 4: the widget declarations (absent when the app has none). */
  widgets?: Record<string, unknown>[]
  /** Catalogue 10: the message declarations (absent when the app has none). */
  messages?: { id: string; of: string[]; when: 'done' | 'started'; catalog: number; reads?: string[] }[]
}

export interface Card {
  inst: number
  name: string
  params: Json
  /** The navPush that made the card, or null. */
  reqId: number | null
}

export interface TestHostOptions {
  /** The bundle source (what buildNativeUi wrote). */
  bundle: string
  /** The app's namespace (default `demo`). */
  ns?: string
  /**
   * The catalogue this host renders (`init.catalog`; default the SDK's,
   * `catalog.json` › catalogVersion). A bundle whose `ready` needs a newer
   * one fails to load (`VmFailure` kind `catalog`), as the app shows
   * "Needs a newer iii app".
   */
  catalog?: number
  appKey?: string
  /** `init.host` (default `android 0.1.0`) and `init.engine` (default `quickjs-emscripten 0.31.0`). */
  host?: string
  engine?: string
  env?: Partial<Env>
  /**
   * Answers of `call` by function id: a value, or a function of the payload
   * (it may return a Promise or throw a HostError). Like the device host, a
   * call that has not answered when the fake clock passes its `timeoutMs`
   * (default `limits.callTimeoutMsDefault`, 30 000) fails with
   * `{code: "timeout", message: "The engine didn't answer in time"}`; a
   * later answer is dropped. `tick()` moves the clock.
   */
  calls?: Record<string, Json | ((payload: Json, host: TestHost) => unknown)>
  /**
   * Answers of the dialogs, of the app's Chat and of the microphone; without one: actionMenu -1, confirm false, prompt
   * null, openUrl true, toast (with an action) false, chat true, mic true.
   * A yes of `confirm`, an item of `actionMenu` and a tap on a `toast`'s button are the person's touch, as a press: a
   * recording can start from them, and a file go out.
   */
  ui?: {
    /** A toast with an action: true when the person taps it. */
    toast?: (args: Json, host: TestHost) => boolean | Promise<boolean>
    actionMenu?: (args: Json, host: TestHost) => number | Promise<number>
    confirm?: (args: Json, host: TestHost) => boolean | Promise<boolean>
    prompt?: (args: Json, host: TestHost) => string | null | Promise<string | null>
    openUrl?: (url: string, host: TestHost) => boolean | Promise<boolean>
    /** Catalogue 6, `iii.chat`: false when the environment has no Chat, or has no conversation `session`. */
    chat?: (args: { text: string } | { session: string }, host: TestHost) => boolean | Promise<boolean>
    /**
     * Catalogue 6, `iii.mic.start`: false when the person or the system says no (`denied`). Asked until it is true,
     * which the host remembers. The question ends a hold with `cancel`, as on a device: the next one records. For a
     * device without a microphone, throw `new HostError('unsupported', …)`: then there is no question.
     */
    mic?: (args: { seconds?: number; chunkMs?: number }, host: TestHost) => boolean | Promise<boolean>
  }
  /**
   * Catalogue 6: the person said yes to the microphone before the test began, so no question comes (`ui.mic` is not
   * asked) and the first hold records. Default false.
   */
  micAllowed?: boolean
  storage?: Record<string, Json>
  /**
   * The fake clock's start in ms (default 0). Given, `Date` in the VM tells
   * the fake clock too (`Date.now()`, `new Date()`), as a Countdown does;
   * not given, `Date` is this machine's.
   */
  now?: number
  /**
   * Exposes `globalThis.__iiiui_request(method, args)` in the VM: a request
   * without the SDK's own checks, to show what the host answers to a call
   * the SDK would refuse (test-only).
   */
  rawRequests?: boolean
  /** Seeds the SDK's id counters, to reproduce exact ids. */
  ids?: { node?: number; req?: number; sub?: number }
  /** Throw on protocol violations and uncaught VM errors (default true). */
  strict?: boolean
  /** Send `init` with the first action (default true). */
  autoInit?: boolean
  memoryLimit?: number
  stackSize?: number
  stepBudgetMs?: number
  loadBudgetMs?: number
  maxMessageBytes?: number
  /** Every console line of the VM. */
  log?: (level: 'debug' | 'info' | 'warn' | 'error', message: string) => void
}

/** What a finger that holds a button does (enums.holdPhase). */
export type HoldPhase = 'start' | 'out' | 'back' | 'release' | 'cancel'

/** A recording the app made with `iii.mic` (catalogue 6). */
export interface TestRecording {
  readonly id: number
  /** When it ends by itself, and how much sound each call carries. */
  readonly seconds: number
  readonly chunkMs: number
  /** Where `micSend` said it goes. */
  readonly to: { fn: string; args: Json } | null
  /** What was sent: `args` as the worker's function got it, `$seq`, `$pcm` and `$last` filled in. */
  readonly chunks: { seq: number; ms: number; last: boolean; args: Json }[]
  /** Null while it runs. */
  readonly ended: {
    reason: 'stopped' | 'limit' | 'left' | 'interrupted' | 'failed'
    seconds: number
    message?: string
  } | null
}

/** A file of the person's, as the test says it is there to be chosen (catalogue 11). */
export interface ChosenFile {
  /**
   * What the system calls it: the script is told what the rules leave of it (never a path). Missing: a photo, a video
   * or a file without a name, which gets one of the moment it is chosen.
   */
  name?: string
  /** The system's word; missing, it goes by the name's ending. */
  mime?: string
  /** What is in it: bytes, or text in UTF-8. */
  bytes?: Uint8Array | string
  /** Or only how large it is, all of it zeros. */
  size?: number
  /** A picture's, in pixels. */
  width?: number
  height?: number
  /** Its small picture, a `data:` URI of a JPEG or a PNG, told only when the pick asks for one. */
  preview?: string
  /** It can't be opened, or it is a folder: refused, when no check before says no. */
  unreadable?: boolean
}

/** The person's own files (`iii.files`, catalogue 11): what they choose, and what the app keeps and sends. */
export interface TestFiles {
  /**
   * What the next pick chooses, in this order, held to the rules of `accept`, `max`, `maxBytes` and what the app keeps;
   * asked again, what the one after it does. `[]`: nothing, as a pick that no `next` was said for. A Promise: the person
   * is choosing until it resolves; when the page goes before, nothing was chosen.
   */
  next(files: ChosenFile[] | Promise<ChosenFile[]>): void
  /** A pick is open: another is `busy`. */
  readonly open: boolean
  /** The files the app keeps: chosen, and neither sent whole nor dropped. `sent`: how much of it a function answered for. */
  readonly kept: {
    id: number
    name: string
    mime: string
    size: number
    width?: number
    height?: number
    preview?: string
    sent: number
  }[]
  /** How long each piece takes on the fake clock, in ms (default 0: a file goes at once, whatever its size). */
  pace: number
  /**
   * The next piece fails with `code`, or the next one at `offset`; `times` of them (default 1). It never leaves, or with
   * `arrives` the function gets it and only its answer is lost: the SDK sends it again, and it comes twice.
   */
  fail(code: string, options?: { offset?: number; times?: number; arrives?: boolean }): void
  /** File `id` changed since it was chosen, or is gone: its next piece fails with `unreadable`. */
  change(id: number): void
}

/** A key as it goes down in a MessageField. */
export interface KeyPress {
  shift?: boolean
  alt?: boolean
  /** Cmd or Ctrl. */
  mod?: boolean
  /** It is held down, and this is it again. */
  repeat?: boolean
  /** Of a keyboard drawn on the screen: Enter is its Return. */
  screen?: boolean
}

/** What is on the clipboard, or dragged. */
export interface Clip {
  text?: string
  files?: ChosenFile[]
}

/** What a person does in a MessageField (catalogue 13), with what the host has of it now. */
export interface FieldActs {
  readonly text: string
  readonly caret: [from: number, to: number]
  /** What is drawn over the text: the last look taken, moved along with what was typed since. */
  readonly look: { from: number; to: number; as: TextLook }[]
  /** How tall it is without its padding when its text takes `lines` lines (its line breaks alone, by default). */
  size(lines?: number): { height: number; scrolls: boolean }
  /** Types or pastes `text` where the caret is, over what is selected. */
  type(text: string): Promise<void>
  /** The whole text after a change, as `host.type` has it, and where the caret is then (after what came, by default). */
  edit(text: string, caret?: readonly [number, number]): Promise<void>
  /** Moves the caret, or selects from `from` to `to`. */
  select(from: number, to?: number): Promise<void>
  /** The keyboard composes a word: `word` is what it shows of it now. */
  compose(word: string): Promise<void>
  /** The composing ends with `word`, or with what stands there. */
  composed(word?: string): Promise<void>
  /** A key goes down. Resolves with what it did: it was the script's, it sent, it made a line, nothing, or it is the system's. */
  key(key: FieldKey, how?: KeyPress): Promise<'key' | 'send' | 'line' | 'none' | 'system'>
  /** A paste (a string is a text), or a drop on it or on its Card. Resolves with what became of it. */
  paste(clip: string | Clip): Promise<'files' | 'text' | 'none'>
  drop(clip: Clip): Promise<'files' | 'text' | 'none'>
}

/** Bytes the worker has, as Image, Video, HtmlView and Markdown name them (catalogue 6). */
export interface FileSource {
  fn: string
  payload?: { [key: string]: Json }
  key?: string
}

export interface TestHost {
  readonly ready: ReadyInfo
  /** VM → host messages, json-v0. */
  readonly messages: string[]
  /** Every VM → host entry, parsed. */
  readonly ops: unknown[][]
  /** Host → VM messages, json-v0. */
  readonly toVm: string[]
  readonly transcript: { dir: 'toVm' | 'fromVm'; message: string }[]
  readonly requests: { reqId: number; method: string; args: Record<string, Json> }[]
  readonly pending: Map<number, { method: string; args: Json }>
  readonly logs: { level: string; message: string }[]
  /** reportError requests. */
  readonly errors: { message: string; stack?: string; fatal?: boolean }[]
  readonly exceptions: { where: string; message: string; stack?: string }[]
  readonly violations: string[]
  readonly toasts: { text: string; kind: string; action?: string }[]
  /** The words that went there, those of a file too. */
  readonly clipboard: string[]
  /** Catalogue 7, `iii.clipboard.writeFile`: what the host fetched and put there. */
  readonly clipboardFiles: { file: FileSource; as: 'image' | 'text'; mime: string; size: number; bytes: Uint8Array }[]
  readonly menus: Json[]
  readonly dialogs: Json[]
  /** What `iii.share` and `iii.saveFile` asked; one with a `file` (catalogue 7) once it is there, with its `mime` and `size`. */
  readonly shared: Json[]
  readonly saved: Json[]
  readonly opened: string[]
  readonly focusRequests: Json[]
  /** What `iii.chat` asked, in order. */
  readonly chats: ({ text: string } | { session: string })[]
  /** The recordings the app made, the last one maybe still running. */
  readonly recordings: readonly TestRecording[]
  /**
   * The person's own files (`iii.files`): `files.next([...])` says what the next pick chooses. A pick needs a touch, as
   * a recording, and its pieces go to the function of `calls` that `sendTo` names.
   */
  readonly files: TestFiles
  /** The observers the app holds, by subscription id. */
  readonly subscriptions: Map<number, { fn: string; args: Json; filters: Json }>
  readonly storage: Map<string, Json>
  readonly deck: Card[]
  readonly roots: Map<number, number>
  /** Looks of a MessageField that were for another text. */
  readonly droppedLooks: { node: number; count: number; hostCount: number; hostText: string }[]
  readonly droppedWrites: { node: number; text: string; count: number; hostCount: number; hostText: string }[]
  readonly failed: { kind: string; message: string } | null
  /** The deadlines in force: the options', else the catalogue's times `III_NATIVE_UI_BUDGET_SCALE`. */
  readonly stepBudgetMs: number
  readonly loadBudgetMs: number
  readonly envState: Env
  clock: number

  initInfo(): Json
  settle(): Promise<void>
  mount(name?: string, params?: Json): Promise<number>
  unmount(inst: number): Promise<void>
  back(): Promise<void>
  /** Mounts a declared widget in a cell outside the deck (widget.v1); resolves with its instance id. */
  mountWidget(
    id: string,
    params?: Json,
    surface?: { size: 'S' | 'M' | 'L' | 'XL'; w: number; h: number },
  ): Promise<number>
  /** The widget's cell changed: sends `surface` (no remount). */
  resizeWidget(inst: number, surface: { size: 'S' | 'M' | 'L' | 'XL'; w: number; h: number }): Promise<void>
  /** The form saved: sends `params` (no remount). */
  setWidgetParams(inst: number, params: Json): Promise<void>
  /** The widget left the screen: sends `unmount`. */
  unmountWidget(inst: number): Promise<void>
  /**
   * Mounts a declared message as the Chat does, for these calls of its functions (`done` when nothing is said); long
   * strings are cut as a host cuts them. `w`: its width (660). Resolves with its instance id. What it calls or copies
   * before a touch and doesn't name in `reads` is `forbidden`, and a picture or a video of such a function, or a
   * RemoteScreen, is a violation.
   */
  mountMessage(id: string, calls: TestCall[], surface?: { w?: number; h?: number; session?: string }): Promise<number>
  /** The calls of a mounted message as they are now: sends `params` (no remount). */
  setMessageCalls(inst: number, calls: TestCall[]): Promise<void>
  /** The conversation has another width: sends `surface` (no remount). */
  resizeMessage(inst: number, w: number): Promise<void>
  /** The message left the screen: sends `unmount`. */
  unmountMessage(inst: number): Promise<void>
  /**
   * What the Chat shows for a mounted message: its view, its words, or the rows of the calls; its words; and the calls
   * it left out, by their index, whose rows stay beside it.
   */
  messageShows(inst: number): { shows: 'view' | 'text' | 'rows'; text: string | null; left: number[] }
  /**
   * Mounts a declared widget in the Context of a conversation, `known` being the `params` its `context.of` would answer.
   * `w`: its width (360). Resolves with its instance id.
   */
  mountContext(id: string, known?: Json, surface?: { w?: number; h?: number; session?: string }): Promise<number>
  /** The worker answers another thing for the conversation: sends `params` (no remount). */
  setKnown(inst: number, known: Json): Promise<void>
  /** The pane has another width: sends `surface` (no remount). */
  resizeContext(inst: number, w: number): Promise<void>
  /** The widget left the pane: sends `unmount`. */
  unmountContext(inst: number): Promise<void>
  /** What the pane shows for one: its view, or its words. */
  contextShows(inst: number): { shows: 'view' | 'text'; text: string | null }
  /**
   * The keys of the parameters the host's form shows for declared widget `id` at `size` (one of its sizes) with
   * these values (missing keys at their defaults), in declaration order: each one's `sizes` include the size and its
   * `when` holds (a `when` naming a hidden parameter does not). Hidden parameters keep their values.
   */
  widgetForm(id: string, size: 'S' | 'M' | 'L' | 'XL', params?: Json): string[]
  /** Moves the fake clock: timers run, and each Countdown that gets to zero sends its `end`. */
  tick(ms?: number): Promise<void>
  deliver(entries: unknown[][]): Promise<void>
  respond(reqId: number, value: Json): Promise<void>
  fail(reqId: number, code: string, message: string): Promise<void>
  env(changes: Partial<Env>): Promise<void>
  /** A call of `fn` whose output is `payload`, delivered to every observer of `fn`; resolves with how many got it. */
  emitObserved(fn: string, payload: Json): Promise<number>
  find(target: Target): NodeView
  findAll(target: Target, options?: { templates?: boolean; within?: number }): NodeView[]
  tree(page?: number): NodeView | null
  prop(target: Target, name: string): unknown
  emit(target: Target, event: string, args?: Json[]): Promise<void>
  /**
   * A tap: `press`. On an Image (catalogue 6) `press(image, x, y)`, fractions of the whole picture (its middle by default).
   *
   * On a Canvas (catalogue 7) `press(canvas, board, x, y)`, fractions of the board (its middle by default), or
   * `press(canvas, null, x, y)`, a place in the world. Throws when the board has no place, when another is drawn over it
   * there, or when a page plays there.
   *
   * In an app of catalogue 6 on, `press`, `longPress`, `itemPress`, `itemLongPress`, `toggle`, `type` and `submit`
   * throw where a host sends nothing: a control that is off (`enabled`, `loading`) or held, an Image without a picture.
   * For a press that was on its way when the control went off: `emit(target, 'press')`.
   */
  press(target: Target, at?: number | string | null, x?: number, y?: number): Promise<void>
  /** On a Canvas (catalogue 7) `longPress(canvas, board, x, y)`, as its `press`. */
  longPress(target: Target, args?: Json[] | string | null, x?: number, y?: number): Promise<void>
  /** The person changes the text of a TextField or a MessageField: each string is all of it after one edit. */
  type(target: Target, texts: string | string[]): Promise<void>
  typeWhileBusy(target: Target, text: string): void
  /** The IME action of a TextField, Enter in a MessageField. Throws where that Enter doesn't send. */
  submit(target: Target): Promise<void>
  /** Catalogue 13. What a person does in a MessageField. Throws on another node. */
  field(target: Target): FieldActs
  /** A Switch or a Checkbox flipped (an indeterminate Checkbox turns checked): shown at once, then `change [checked]`. */
  toggle(target: Target): Promise<void>
  /**
   * A Segmented's option, or a Lanes' lane (one per page): shown at once,
   * then `select [index]`. A Chart's or a Stat's point, a Steps' step, a
   * CodeView's line (from startLine, whatever `numbers` shows), a Waveform's fraction
   * (0..1), a Meter's segment, a Sentence's slot, a DataGrid's key, a
   * Dial's mark, a Treemap's tile or a Flow's node: `select [value]`. A
   * HeatGrid's row and column, a Timeline's track and mark (none: null):
   * `select [a, b]`. Of a Timeline's track with spans (catalogue 8), the
   * track, the span or the mark, and the item: `select [a, b, c]`, null for
   * each that is left out. A Ring's arc (catalogue 8), null in its middle,
   * and a block of a Blocks that has an id. A Scroll with snap (catalogue 6): the child its content
   * came to rest at after the person's drag; where the last ones all rest at
   * the end of the content a device says the last (this host has no sizes to
   * tell, so say that one). A Canvas (catalogue 7): the title of a board, or a label, tapped: `select [id]`.
   */
  select(
    target: Target,
    value: number | string | null,
    second?: number | string | null,
    third?: string | null,
  ): Promise<void>
  /** The minus (-1) or the plus (1) of a slot of a Sentence tapped (catalogue 8): `change [slot, by]`. Throws at its `min` and its `max`. */
  step(target: Target, slot: string, by: -1 | 1): Promise<void>
  /** A Slider's thumb or a Dial's hand dragged over `values`, then let go: `change` for each, `commit` with the last. */
  slide(target: Target, values: number | number[]): Promise<void>
  /** A TimePicker settled on `value`, in its kind's form (`09:30`): shown at once, then `change`. */
  pick(target: Target, value: string): Promise<void>
  /** A field of an editable ValueView given a new value (of its JSON type): shown at once, then `edit [path, value]`. */
  edit(target: Target, path: (string | number)[], value: Json): Promise<void>
  /** The title of a DataGrid's column tapped, in a wide window: `sort [column]`. */
  sort(target: Target, column: string): Promise<void>
  /** A part of a DataGrid column's summary tapped, in a wide window: `filter [column, value]`. */
  filter(target: Target, column: string, value: Json): Promise<void>
  /** A tile of a Treemap opened: `open [id]`. A picture of a Markdown's `images` tapped (catalogue 6): `open [address]`. A pin of a Canvas (catalogue 7): `open [id]`. */
  open(target: Target, id: string): Promise<void>
  /** The arrow in the title of a playable board of a Canvas tapped (catalogue 7): `play [board]`. */
  play(target: Target, board: string): Promise<void>
  /**
   * A tap on a link of a Markdown, or of an HtmlView's page (catalogue 6): `link [href]` (`href` must be in its text,
   * before limits.maxMarkdownChars, or in its `html`). Throws at an HtmlView that shows no page, as in a widget. A link
   * of the page that plays on a Canvas (catalogue 7), while one does.
   */
  link(target: Target, href: string): Promise<void>
  /**
   * Catalogue 6. A Button or an IconButton held: one phase or several, in an order a finger can make (`['start',
   * 'out', 'cancel']`). A hold goes on between calls until `release` or `cancel`, until the app leaves the screen
   * (`env({ visible: false })`, which cancels it), until the app asks for the microphone (`ui.mic`), or until the button
   * goes, hides or stops listening: then the SDK itself calls the handler with `cancel`.
   */
  hold(target: Target, phases: HoldPhase | HoldPhase[]): Promise<void>
  /**
   * Keys pressed (`j`, `mod+enter`): `shortcut [id]` on the Page on screen that has them, a ListDetail's detail before
   * the Page around it. Throws when none has, when a Sheet, a menu or a dialog is over the page, and when the Page that
   * has them is no page (in a ListDetail's list only its body is drawn).
   */
  shortcut(keys: string): Promise<void>
  /**
   * The picture of an Image or a RemoteScreen with `zoom` moved or enlarged: `region`, the part in view now. Throws at
   * an Image without a picture, and in a widget.
   */
  region(target: Target, region: [x: number, y: number, w: number, h: number]): Promise<void>
  /**
   * A Canvas (catalogue 7) came to rest: the part of the world in its free area, in units, and the zoom. This host has
   * no sizes, so it says none by itself; `regionOf` of `@iii-dev/native-ui/surface` works one out.
   */
  region(target: Target, region: [x: number, y: number, w: number, h: number, zoom: number]): Promise<void>
  /**
   * Catalogue 9. One finger scrolls the page of a RemoteScreen: `drag [way]`, once for each gesture and again at each
   * turn in it. Throws with `mode="view"`, where no finger does.
   */
  drag(target: Target, way: 'up' | 'down'): Promise<void>
  /**
   * Catalogue 7. An arrow key on a Canvas with the focus: `select` with the board nearest that way from the selected
   * one. Resolves with its id, or with null when none is that way: nothing is sent then. Throws with nothing selected.
   */
  arrow(target: Target, way: 'left' | 'right' | 'up' | 'down'): Promise<string | null>
  /** Catalogue 7. Escape while a page plays on a Canvas, or in mode `point`: `dismiss`. Throws in neither. */
  escape(target: Target): Promise<void>
  /**
   * What becomes of the page of an HtmlView, or of the one that plays on a Canvas (catalogue 7): it is on screen, or it
   * failed (`not_found: …`). Throws where there is no page.
   */
  pageSays(target: Target, event: 'ready'): Promise<void>
  pageSays(target: Target, event: 'error', message: string): Promise<void>
  /** Catalogue 7, an HtmlView with `page`: the size it is laid out at, in whole dp, and how large it is drawn (0..1). */
  pageSays(target: Target, event: 'frame', w: number, h: number, scale: number): Promise<void>
  /**
   * Catalogue 7. A handle of an HtmlView with `page` and `resize` dragged until the page is `w` wide, and let go: held
   * within `min` and `max`, caught by a stop within 24 dp; the last `frame` of the drag (`scale`: 1 by default), then
   * `end`. A page with no height needs `h`, which on a device its box gives. Resolves with the size it ended at.
   */
  resize(target: Target, w: number, options?: { h?: number; scale?: number }): Promise<[w: number, h: number]>
  /** The box of a DataGrid's row tapped: shown at once, then `check [keys]`; `shift` marks every row from the last one. */
  check(target: Target, key: string | number, options?: { shift?: boolean }): Promise<void>
  /** The box in a DataGrid's header tapped (wide window): every row marked, or none when all of them are. */
  checkAll(target: Target): Promise<void>
  /** A Video got to `seconds`, playing (the default) or not: `time`. Throws at one without a `src`, and in a widget. */
  time(target: Target, seconds: number, playing?: boolean): Promise<void>
  /**
   * The person speaks while a recording runs: `sound` is a time in ms (a steady tone) or 16-bit samples at 16,000 a
   * second. It takes that long on the fake clock; `tick` records silence.
   */
  speak(sound: number | Int16Array): Promise<void>
  /**
   * The recording that runs ends from outside the script: by the app's own Stop (`stopped`, the default: no touch before
   * it starts another), a call…
   */
  endRecording(reason?: NonNullable<TestRecording['ended']>['reason'], message?: string): Promise<void>
  /**
   * Reads a file as the app does, in parts through `calls`, and checks every answer: base64, sizes, types, any place in
   * any order. `file`: a HostFile, or the Image, Video or HtmlView that has one (its own limit and types count then: an
   * HtmlView's is `limits.maxHtmlChars`, once decoded). `as` says what a HostFile is for: a `picture` (PNG, JPEG or
   * WebP: a board's, a Compare's, the clipboard's) or a `page`.
   * Throws at an answer the app could not use.
   */
  readFile(
    file: Target | FileSource,
    options?: { chunkBytes?: number; as?: 'picture' | 'page' },
  ): Promise<{ bytes: Uint8Array; size: number; mime: string; calls: number }>
  /**
   * Drags item `key` out of the List `source` (default: `target`, a reorder) and drops it on the List
   * `target` at `index` (among the target's items once the item is out of its old place): `drop [key,
   * index, source id]` on the target. Both Lists need the same `dragGroup`, and the target `onDrop`.
   */
  drop(target: Target, key: string | number, index: number, source?: Target): Promise<void>
  /** A List's items, or a DataGrid's rows (`{key, cells, tones?}`), as the host holds them. */
  items(target: Target): Json[]
  /** The keys of a List's items, or of a DataGrid's rows, in order. */
  keys(target: Target): (string | number)[]
  /** A Lanes as the host has it: titles, counts (null for none), the selected lane, which are folded and the lanes' nodes. */
  lanes(target: Target): {
    titles: string[]
    counts: (string | null)[]
    selected: number
    folded: boolean[]
    lanes: NodeView[]
  }
  /**
   * The tiles of a Tiles in a box `width` dp wide (catalogue 8): the ones its layout there draws, in its order, each
   * with its place in dp and its node. This host has no sizes: `heights` says how tall a tile is by itself (0 when it
   * isn't said), `height` how tall the node is.
   */
  tiles(
    target: Target,
    width: number,
    options?: { heights?: Record<string, number>; height?: number },
  ): (PlacedTile & { node: NodeView })[]
  /**
   * An event of the row `key` of a List: `node` inside its template, or the template's root. For an app of catalogue 6
   * on it throws where `press`, `hold`, `link`, `region` and `time` do; `hold` takes one phase a call.
   */
  itemEmit(list: Target, key: string | number, node: Target | undefined, event: string, args?: Json[]): Promise<void>
  itemPress(list: Target, key: string | number, node?: Target): Promise<void>
  itemLongPress(list: Target, key: string | number, node?: Target): Promise<void>
  memory(): Record<string, number>
  dispose(): void
}

export declare function createTestHost(options: TestHostOptions): Promise<TestHost>

export interface Decoder {
  decode(
    message: string | unknown[][],
    direction: 'fromVm' | 'toVm',
    context?: Record<string, string>,
  ): Record<string, unknown>[]
}
export declare function createDecoder(): Decoder
export declare function decodeMessage(
  message: string | unknown[][],
  direction: 'fromVm' | 'toVm',
): Record<string, unknown>[]
export declare class HostTree {}
