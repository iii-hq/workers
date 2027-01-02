/**
 * The capability object (design §4.2): everything a script can do outside
 * its own tree goes through `iii`, as a request the host checks. Calls and
 * observers are limited to the app's own namespace here too (D8), so a
 * mistake fails at once with a clear error instead of a round trip.
 */

import { batch, createSignal, type Setter } from 'solid-js'
import { declaredPages, type PageRef } from './app'
import { ENUMS, type FileRefused, IN, METHOD, type MicEnd } from './generated/catalog'
import * as LIMITS from './generated/limits'
import { checkSince, hostCatalog, sameValue } from './runtime/tree'
import { IiiError, notify, observe, onEntry, reportError, request, run } from './runtime/wire'
import type { HostFile, JsonObject, JsonValue, NodeRef, Unsubscribe } from './types'

export { IiiError }

/** Where the screen bends (catalogue 7), in dp of the box that `env.width` and `env.height` measure. */
export interface Hinge {
  /** From the box's start side with posture `book`, from its top with `tabletop`. */
  at: number
  /** How wide (or tall) the hinge is; 0 for a screen that bends without a gap: the second half begins at `at + size`. */
  size: number
}

export interface Env {
  /** The window's 720 dp cut (the app's navigation rules). */
  windowClass: 'compact' | 'wide'
  /** The hinge; `flat` when there is none. */
  posture: 'flat' | 'tabletop' | 'book'
  /** `web`: the docs site's preview host (catalogue 3). */
  platform: 'android' | 'ios' | 'ipados' | 'macos' | 'web'
  /** Some page of the app is on the visible tab and the app is in the foreground. */
  visible: boolean
  /** Always `dark` for now. */
  theme: 'dark' | 'light'
  /** BCP 47, e.g. `pt-BR`. */
  locale: string
  /** The engine session is connected. */
  online: boolean
  /**
   * The device's time zone, an IANA name (`America/Sao_Paulo`): pass it to
   * the worker to find what "today" or "Friday 09:00" is, never to write a
   * time (the host does that). Catalogue 5: an older iii app does not send
   * it, and this stays `UTC`.
   */
  timeZone: string
  /**
   * The box the app's pages are drawn in, in dp: the window less the host's
   * own rail and bars. For a layout `windowClass` doesn't settle, as a third
   * pane that only fits past some width. Catalogue 5: an older iii app does
   * not send them, and they stay 0.
   */
  width: number
  height: number
  /**
   * The app sends files of the person's itself to an address of this
   * worker's: `filesTo` on a node takes what is dropped there, and
   * `iii.openUrl` of such an address with `?upload=files` or `?upload=folder`
   * lets them choose. A computer's; false on a phone and on an iii app older
   * than catalogue 12, where a button for it isn't shown.
   */
  sendsFiles: boolean
  /**
   * The hinge, for a page laid out on both sides of it; null when the device
   * is flat, has none, or it isn't inside the box. Catalogue 7: an older iii
   * app does not send it, and it stays null.
   */
  hinge: Readonly<Hinge> | null
  /**
   * The catalogue the iii app draws: what an app that goes on declaring an
   * older one asks before it uses a newer piece (`iii.env.catalog >= 9`), to
   * have another way where the app can't draw it. It never changes while the
   * script runs. Every iii app has always sent it, with `init`: while the
   * bundle loads it is still 1, so read it in a component or a handler. For a
   * piece that one of the apps drew before all that came earlier, ask
   * `drawsCatalog(14)`.
   */
  catalog: number
  /**
   * Catalogues after `catalog` that the iii app draws already, while one
   * between them is missing: `drawsCatalog` looks here too. Empty where
   * nothing is out of order, and on an older iii app. As `catalog`, it never
   * changes and is there once `init` came.
   */
  draws: readonly number[]
}

export interface CallOptions {
  /** Default 30 000, at most 120 000. */
  timeoutMs?: number
}

/** What an observer of a function asks for: its `args` (for a function that takes them) and `filters`. */
export interface ObserveSource {
  /** Validated by the engine against the function's `args_format`. */
  args?: JsonObject
  /** Select calls by `input`, `output`, `error`, `caller` and `metadata`: `{ "input.session_id": { "$eq": id } }`. */
  filters?: JsonObject
}

export interface MenuAction {
  label: string
  /** A Lucide name. */
  icon?: string
  destructive?: boolean
  /** Text on the right ("110%"). */
  hint?: string
  /** A check mark (On/Off); on the Mac, the NSMenuItem state. */
  checked?: boolean
}

export type KeyboardType = 'text' | 'url' | 'search' | 'email' | 'number' | 'password'

/** A toast with a button (catalogue 3). */
export interface ToastOptions {
  kind?: 'info' | 'success' | 'error'
  /** The button's label (Undo, View). */
  action: string
}

export interface Ui {
  /** A notice, above the Page's `bottom` and the keyboard, never on them. */
  toast(text: string, kind?: 'info' | 'success' | 'error'): void
  /**
   * A toast with a button (catalogue 3): resolves true when the person
   * tapped it, false when the toast went away (an older host: at once).
   */
  toast(text: string, options: ToastOptions): Promise<boolean>
  /**
   * A list of actions: an action sheet on the phone, a context menu (NSMenu)
   * on the Mac. Resolves with the index, or -1: dismissed, or gone with the
   * page it was over (from the iii app that draws catalogue 6 on). It listens
   * as `confirm` does. From a widget this, `confirm` and `prompt` reject with
   * `forbidden`, as `iii.openUrl`, `share` and `saveFile`: open a page that
   * asks, or ask on the button itself.
   */
  actionMenu(
    anchor: NodeRef | null,
    menu: { title?: string; subtitle?: string; actions: MenuAction[] },
  ): Promise<number>
  /**
   * Resolves true for a yes, false for anything else. A question comes at
   * once, over a Sheet of the app's too, but it takes no press and no key
   * until 500 ms have gone by with none: its buttons are dimmed until then.
   * So the second tap of a double tap, or a Return meant for a field, never
   * answers it. `actionMenu`, `prompt`, `iii.openUrl`, `share`, `saveFile`
   * where it asks (a computer), and the app's question about the microphone
   * listen the same way. It is so from the iii app that draws catalogue 6 on,
   * for a worker's app of any catalogue.
   */
  confirm(opts: { title: string; message?: string; confirm: string; destructive?: boolean }): Promise<boolean>
  /** Resolves with the text, or null when it was dismissed. It listens as `confirm` does. */
  prompt(opts: {
    title: string
    message?: string
    initial?: string
    placeholder?: string
    confirm: string
    keyboard?: KeyboardType
    mono?: boolean
  }): Promise<string | null>
  /** Asks for (or drops) the focus of a TextField; only on the top card of the visible tab. */
  focus(node: NodeRef, focused?: boolean): void
  /**
   * Brings the item `key` of a List or a Mosaic into view (catalogue 14), or the start of it with no `key`: what the
   * person has just made, wherever the order puts it. False when there is no such item.
   */
  reveal(node: NodeRef, key?: string | number): Promise<boolean>
}

export interface Nav {
  /**
   * Pushes a page declared in defineApp; resolves with the result of its
   * pop, or null (Back). The page under it is where it was when this one
   * goes: a page keeps its place, so a script keeps no scroll positions.
   * From a widget (catalogue 6) it opens the app with
   * the page on top; in an app of an older one it doesn't, and a widget goes
   * to a page with its own `open`.
   */
  push<R extends JsonValue = JsonValue>(page: string, params?: JsonObject): Promise<R | null>
  /** Pops `page`'s card (only when it is the top one) with a result for whoever pushed it. */
  pop(page: PageRef, result?: JsonValue): void
  /** Replaces `page`'s card with another page. */
  replace(page: PageRef, name: string, params?: JsonObject): void
  popToRoot(): void
}

export interface ShareText {
  text: string
  title?: string
}
export interface ShareFile {
  /** base64 */
  data: string
  mime: string
  filename: string
}
/** A file the worker has, in place of its bytes (catalogue 7): the app fetches it, at most 100 MB. */
export interface ShareHostFile {
  file: HostFile
  filename: string
  /** Missing = the file's own. */
  mime?: string
}

export interface Clipboard {
  /** Puts words on it. A message of the Chat does within 5 s of a touch on it, else `forbidden`. */
  writeText(text: string): Promise<void>
  /**
   * Puts a file the worker has on the clipboard (catalogue 7): a PNG, JPEG or
   * WebP `as` an `image` that other apps paste, or UTF-8 `as` `text`. The app
   * fetches it, and this resolves once it is there: say "Copied" then, not
   * before. Only within 60 s of a touch of the person on a page (what
   * `iii.mic.start` counts, and a press on a Canvas), so the script may first
   * ask its worker to make the picture; else `forbidden`, and always from a
   * widget. Another page on top doesn't take that touch away, as it does
   * `iii.mic.start`'s. In an iii app that draws an older catalogue,
   * `unsupported` at once (`share` and `saveFile` of a file too); what
   * `defineApp` declares doesn't matter, so ask `iii.env.catalog >= 7`, and
   * have something to say: some iii apps for Android (catalogues 7 to 9)
   * answer it to an app that declares less. Rejects also with `too_big`, `unsupported` (another type),
   * `cancelled` (a newer copy took its place) and what the file's function
   * fails with.
   */
  writeFile(file: HostFile, as: 'image' | 'text'): Promise<void>
}

/** The app's Chat (catalogue 6). */
export interface Chat {
  /**
   * Opens a new conversation with `text` in its field, for the person to
   * read, change and send: nothing is sent by itself. When a message they
   * haven't sent is there, it stays: `text` goes after it, a blank line
   * between, and the app says so. `text` may be a stranger's:
   * the app keeps as words a `#file(…)`, a mention, a command at its start
   * and an `@` before a path that leaves the folder or is hidden, an MCP
   * resource or `agent-…` (a backslash before the sign, or a character nobody
   * sees after it). Control characters and U+FFFC, a composer's place for a
   * pill, go. A path inside the folder, `@src/a.ts`, may be attached,
   * and Claude Code still obeys `ultracode` in the text and closes on one
   * that is only `exit`, `quit`, `:q` or `:wq`.
   * The Chat comes at once, over a Sheet or a menu of the app's too, and
   * this resolves as soon as it is there: a Sheet left open leaves the screen
   * with its page and is there again when the person comes back, unless the
   * script closes it. Only a question of the app's own (`confirm`, `prompt`,
   * `openUrl`, `saveFile` on a computer, the microphone's) is answered first.
   * Resolves false when this environment has no Chat, or when the person left
   * the page before the engine answered. Asked for by a page that isn't on
   * screen, it waits until it is. From a widget it goes at once and needs a
   * touch on a widget of the app in the last 5 s, else `forbidden`.
   */
  start(text: string): Promise<boolean>
  /**
   * Opens a conversation by its session id; false when there is none, on any
   * other error of the engine, when it hasn't answered within 10 s, or when
   * the person left the page before it did: then nothing moves later either.
   * Over a Sheet, from a widget, and by a page that isn't on screen: as `start`.
   *
   * With `text` (catalogue 9) it is in the conversation's field, for the person
   * to read, change and send, as `start`'s: never sent, and after what they
   * have there already, a blank line between; when it ends with this very text
   * nothing is added. False, and nothing moves, for a conversation nobody can
   * write in here (a sub-agent's, an archived one). In an iii app that draws an
   * older catalogue it rejects with `unsupported`, as it would open the
   * conversation without the text: offer something else there, as "Copy".
   */
  open(session: string, opts?: { text?: string | null }): Promise<boolean>
}

/** Where a recording goes: a function of the app's own namespace, called with `args` for each piece of sound. */
export interface MicTarget {
  fn: string
  /**
   * Its input. A string equal to `$seq` becomes the call's number (from 0),
   * `$pcm` its sound (base64 of 16-bit mono PCM at 16,000 Hz) and `$last`
   * true in the last one: `{ id, seq: '$seq', pcm16_base64: '$pcm' }`.
   */
  args: JsonObject
}

export interface MicOptions {
  /** Known already? Else give it later with `sendTo`: the app keeps the first 10 s. */
  to?: MicTarget
  /** Ends by itself after this; default 120, at most 600. */
  seconds?: number
  /** How much sound each call carries; default 200, 100 to 2,000. */
  chunkMs?: number
}

export interface MicEnded {
  reason: MicEnd
  seconds: number
  message?: string
}

export interface MicRecording {
  /** Samples a second: 16,000. */
  readonly rate: number
  /** Once, also up to 10 s after the recording ended: what the app kept goes then. */
  sendTo(target: MicTarget): Promise<void>
  /** Ends it; resolves once the last piece was answered. */
  stop(): Promise<void>
  /**
   * However it ended: this `stop`, the app's own Stop, the limit, the page
   * left, a call, a failure. Resolves once the last piece was answered (at
   * once after a failure), so the worker has all of it.
   */
  readonly done: Promise<MicEnded>
}

/** The microphone (catalogue 6). The sound never reaches the script: `Waveform source="mic"` draws it. */
export interface Mic {
  /**
   * Starts a recording, within 5 s of a touch of the person: a press, a hold, a
   * long press, a choice, a link pressed or a Page's shortcut that the script
   * got as an event. A choice is what they leave chosen, told once at the end:
   * a Slider let go, a time taken, something dropped. A yes to `confirm`, an
   * item taken from `actionMenu` and the button of a `toast` are touches too,
   * from when they are given. Typing in a field, its submit, a `prompt`'s
   * answer, a `ValueView`'s edit, a scroll and a focus are none, nor is the
   * end of a hold: `release` and `cancel` take back the start's. One touch
   * starts one recording, and is used up for a widget's `iii.nav.push` and
   * `iii.chat` too; a no uses it up as well, and only `busy` leaves it. The
   * app's own Stop, or any change of page (`iii.nav.push` and a pop too),
   * takes back any touch before it: call this in the handler of the press
   * itself, or right after that yes, never in an effect, in the page just
   * pushed or when another recording ends. The app itself asks the person
   * before the worker's first one, and remembers a yes. Fails with `denied`
   * (they or the system said no; the next press may ask again), `busy` (one
   * runs already), `forbidden` (no touch is left to start it) or
   * `unsupported`.
   */
  start(opts?: MicOptions): Promise<MicRecording>
}

/** What the person may choose, and how much of it. */
export interface PickOptions {
  /**
   * Types (`application/pdf`), kinds (`image/*`) and endings (`.pdf`), at most
   * 50: a file that fits one of them is taken. Missing or empty: any file.
   * Anything else, `*\/*` too, fails with `invalid`.
   */
  accept?: readonly string[]
  /** At most how many; default 1, at most 20. */
  max?: number
  /** The largest each may be; 100 MiB by default and at most. */
  maxBytes?: number
  /** A small picture of each picture, to show at once. */
  preview?: boolean
}

/** Where a file goes: a function of the app's own namespace, called with `args` for each piece of it. */
export interface FileTarget {
  fn: string
  /**
   * Its input. A string equal to one of these, at any depth, becomes the
   * value: `$data` the piece (base64 of at most 768 KiB; once, or it is
   * `invalid`), `$offset` where it begins, `$more` true when pieces follow and `$last` true in the last one,
   * `$name`, `$mime`, `$size`, and a picture's `$width` and `$height` (a file
   * without them drops the key): `{ upload, data: '$data', offset: '$offset', more: '$more' }`.
   */
  args: JsonObject
}

export interface SendOptions {
  /** How much of it is there, from 0 to 1: about once a second, and 1 at the end. */
  onProgress?: (part: number) => void
}

/** A file the person chose. The script never gets its bytes. */
export interface PickedFile {
  readonly id: number
  /** The last part only, never a path, at most 255 characters. The person's words, or a stranger's. */
  readonly name: string
  /** In small letters; `application/octet-stream` when nobody knows. */
  readonly mime: string
  /** In bytes. */
  readonly size: number
  /** A picture's, in pixels, as it is shown. */
  readonly width?: number
  readonly height?: number
  /** With `preview: true`, of a picture: a `data:` URI for an `Image`'s `src`, no side over 320 px. */
  readonly preview?: string
  /**
   * Sends all of it, a piece at a time, and resolves with what the function
   * answered to the last one. After a moment without the engine it goes on
   * by itself, three times in a row at most (1, 2 and 4 s later); then it
   * rejects with why, and the next `sendTo` goes on from the last piece
   * known to be there, or begins again when `target` isn't the same. **A
   * piece may come twice**: the function looks at `$offset` and takes once
   * what it has. It goes on when the person leaves
   * the page; one that begins with only messages of the worker in the Chat
   * needs what a call of `fn` needs there, else `forbidden`.
   * `invalid` once it was all sent, or dropped; `busy` while it is
   * being sent; `unreadable` when the file changed or is gone; `cancelled`
   * when it was dropped meanwhile.
   */
  sendTo<T = JsonValue>(target: FileTarget, opts?: SendOptions): Promise<T>
  /** Not wanted any more, also while it is being sent: the app forgets it. Drop each file you don't send. */
  drop(): void
}

export interface RefusedFile {
  readonly name: string
  /** `too_many` (past `max`), `type` (not in `accept`), `too_big` (over `maxBytes`) or `unreadable` (a folder too). */
  readonly why: FileRefused
}

export interface PickedFiles {
  /** In the order chosen. */
  files: PickedFile[]
  /** What was chosen and can't be taken, at most 100: say it. */
  refused: RefusedFile[]
}

/** The person's own photos and files (catalogue 11). */
export interface Files {
  /**
   * Lets the person choose, in the system's own way: photos, the camera and
   * files on a phone or a tablet, the system's dialog on a computer. Within
   * 5 s of a touch of theirs on a page, one that `iii.mic.start` would take
   * too, and used up the same: else `forbidden`, and always from a widget
   * or a message of the Chat.
   * Nothing is sent: that is each file's `sendTo`. Nothing chosen: both lists
   * are empty, no error. `busy` while the person is choosing already, `quota`
   * when the app keeps too many files of this worker (40, or 1 GiB: send or
   * drop them), `invalid` for an `accept` it can't read.
   *
   * The app draws it from catalogue 11 on, whatever `defineApp` declares;
   * in an older one this fails with `unsupported`, so ask first:
   * `iii.env.catalog >= 11`.
   */
  pick(opts?: PickOptions): Promise<PickedFiles>
}

/** Key/value on the device, per (environment, worker). Key up to 128 characters; value JSON up to 64 KiB; 256 KiB in all. */
export interface KvStorage {
  get<T extends JsonValue = JsonValue>(key: string): Promise<T | null>
  set(key: string, value: JsonValue): Promise<void>
  remove(key: string): Promise<void>
  keys(): Promise<string[]>
}

export interface Iii {
  /** `worker:<ns>` and `<ns>`. */
  readonly app: { readonly key: string; readonly ns: string }
  /** Calls a function of the app's own namespace (`<ns>::…`); any other fails with `forbidden`. */
  call<T = JsonValue>(fn: string, payload?: JsonValue, opts?: CallOptions): Promise<T>
  /**
   * Observes a function of the app's own namespace (`<ns>::…`) and runs `handler` with each event (the
   * function's output). Observe before reading: whoever needs initial state reads after the `ready`
   * Promise resolves, when the observer is active.
   */
  on<P = JsonValue>(
    functionId: string,
    source: ObserveSource,
    handler: (payload: P) => void,
  ): Unsubscribe & { ready: Promise<void> }
  readonly nav: Nav
  /** The environment now (read-only; it changes only when the host sends `env`). Reactive in Solid scopes. */
  readonly env: Readonly<Env>
  onEnv(handler: (env: Readonly<Env>, changed: ReadonlyArray<keyof Env>) => void): Unsubscribe
  readonly ui: Ui
  readonly clipboard: Clipboard
  /**
   * Opens in the system browser after asking the person (always, with the URL in view; it listens as `ui.confirm`
   * does): http, https and mailto. And an address of this worker's own, `iii://<ns>/…` (catalogue 10), where the iii
   * app shows such a thing, without asking; false where it has no place for it. From a widget only the second, from a
   * message both, within 5 s of a touch on it. With `iii.env.sendsFiles`, a folder's address with `?upload=files` or
   * `?upload=folder` lets the person choose what the app then sends there.
   *
   * Catalogue 14: a file's address with `?save=downloads`, `?save=as` or `?open=app` has the app bring the file to the
   * person's device: into Downloads, where they say, or into the program that opens such files. `files` are the names of
   * several of a folder, with the folder's address and `?save=downloads`. From a page, within 5 s of a touch. The app
   * says how it goes, and the script hears nothing of it. An older iii app: `unsupported`.
   */
  openUrl(url: string, opts?: { files?: readonly string[] }): Promise<boolean>
  /**
   * The system's own sheet for sharing. It resolves when the sheet is shown,
   * not when something was sent: don't say "Sent" then. With a file the worker has (catalogue
   * 7) it comes once the app has all of it, and only within 60 s of a touch of
   * the person on a page, as `clipboard.writeFile`: else `forbidden`.
   * `cancelled` when the person stopped it, or left the page meanwhile.
   */
  share(item: ShareText | ShareFile | ShareHostFile): Promise<void>
  /**
   * Saves into Downloads/iii (Android) and resolves with the path shown to
   * the person. A phone or a tablet saves at once; a computer asks where
   * first, as `ui.confirm` asks. A file the worker has (catalogue 7) needs a
   * touch of the last 60 s, as `share`'s, and goes on downloading when the
   * person leaves the page.
   */
  saveFile(file: ShareFile | ShareHostFile): Promise<{ path: string }>
  readonly storage: KvStorage
  readonly chat: Chat
  readonly mic: Mic
  readonly files: Files
  /** Not fatal: the log (and a toast in a debug build of the app). Fatal: the failure screen with Restart. */
  reportError(error: unknown, opts?: { fatal?: boolean }): void
}

// ── App identity and the namespace rule ─────────────────────────────────────

declare const __IIIUI_NS__: string | undefined

/** The namespace `buildNativeUi` compiled in; the host's `init` is the authority. */
const builtNs = typeof __IIIUI_NS__ === 'string' ? __IIIUI_NS__ : ''
const app = { key: builtNs ? `worker:${builtNs}` : '', ns: builtNs }
let hostInfo: JsonObject | null = null

/** The `init` info of the host (null before it arrives). */
export function host(): Readonly<JsonObject> | null {
  return hostInfo
}

/**
 * Calls and observers name functions of the app's namespace, `<ns>::…`;
 * never `iii::` or `engine::`. The host's policy checks the same.
 */
function checkOwn(kind: 'call' | 'observe', id: string): void {
  if (typeof id !== 'string' || !id) throw new IiiError('invalid', `iii.${kind === 'call' ? 'call' : 'on'} needs an id`)
  const ns = app.ns
  if (!ns) return // before init, without a built-in namespace: the host decides
  if (id.startsWith(`${ns}::`) && !id.startsWith('iii::') && !id.startsWith('engine::')) return
  throw new IiiError('forbidden', `${ns} may only ${kind} ${ns}::… functions (not ${id})`)
}

// ── Env ─────────────────────────────────────────────────────────────────────

const ENV_DEFAULTS: Env = {
  windowClass: 'compact',
  posture: 'flat',
  platform: 'android',
  visible: true,
  theme: 'dark',
  locale: 'en-US',
  online: true,
  timeZone: 'UTC',
  width: 0,
  height: 0,
  hinge: null,
  sendsFiles: false,
  catalog: 1,
  draws: [],
}
type EnvKey = keyof Env
const envSetters = {} as Record<EnvKey, Setter<unknown>>
const env = {} as Env
for (const key of Object.keys(ENV_DEFAULTS) as EnvKey[]) {
  const [get, set] = createSignal<unknown>(ENV_DEFAULTS[key])
  envSetters[key] = set
  Object.defineProperty(env, key, {
    get() {
      if (key === 'catalog') hostCatalog.asked = true
      return get()
    },
    enumerable: true,
  })
}
Object.freeze(env)
const envHandlers = new Set<(env: Readonly<Env>, changed: ReadonlyArray<EnvKey>) => void>()

function applyEnv(changes: unknown): void {
  if (!changes || typeof changes !== 'object') return
  const changed: EnvKey[] = []
  batch(() => {
    for (const [key, value] of Object.entries(changes as Record<string, unknown>)) {
      if (!(key in ENV_DEFAULTS) || value === undefined || sameValue(env[key as EnvKey], value)) continue
      envSetters[key as EnvKey](() => value)
      if (key === 'draws') hostCatalog.draws = value as readonly number[]
      changed.push(key as EnvKey)
    }
  })
  if (!changed.length) return
  for (const handler of [...envHandlers]) run(() => handler(env, changed))
}

onEntry(IN.init, ([, info]) => {
  hostInfo = (info ?? {}) as JsonObject
  const given = hostInfo.app as { key?: unknown; ns?: unknown } | undefined
  if (given && typeof given.ns === 'string') {
    if (builtNs && given.ns !== builtNs) {
      console.warn(`native-ui: this bundle was built for "${builtNs}" but runs as "${given.ns}"`)
    }
    app.ns = given.ns
    app.key = typeof given.key === 'string' ? given.key : `worker:${given.ns}`
  }
  const draws = hostInfo.catalog
  if (typeof draws === 'number') {
    hostCatalog.version = draws
    // Before the rest, and no change of the env that onEnv tells of: it was so all along.
    envSetters.catalog(() => draws)
  }
  applyEnv(hostInfo.env)
})

onEntry(IN.env, ([, changes]) => applyEnv(changes))

// ── Helpers ─────────────────────────────────────────────────────────────────

/** `{key: value}` without the keys whose value is undefined, in the given order. */
function args(fields: Record<string, unknown>): JsonObject {
  const out: JsonObject = {}
  for (const [k, v] of Object.entries(fields)) if (v !== undefined) out[k] = v as JsonValue
  return out
}

/**
 * A file of the worker (catalogue 7) as a request names it, whatever this app declares. Refused here where the iii app
 * that runs this one draws an older catalogue, which would take it for something else.
 */
function fileOf(asked: string, file: HostFile): JsonObject {
  if (typeof file?.fn !== 'string' || !file.fn)
    throw new IiiError('invalid', `${asked}: a file is { fn, payload?, key? }`)
  const old = older(7, `${asked}: a file`)
  if (old) throw old
  checkOwn('call', file.fn)
  return args({ fn: file.fn, payload: file.payload, key: file.key })
}

/**
 * Whether the iii app that runs this one draws catalogue `version`: it is `iii.env.catalog` or an older one, or one of
 * those it drew before their turn (`iii.env.draws`). What an app that declares an older catalogue asks before it uses
 * a newer piece, to have another way where the iii app can't draw it.
 */
export function drawsCatalog(version: number): boolean {
  return env.catalog >= version || env.draws.includes(version)
}

/** Why the iii app that runs this one can't do `what`, whatever this app declares: it doesn't draw catalogue `version`. */
function older(version: number, what: string): IiiError | null {
  const draws = hostInfo?.catalog
  if (Number(draws) >= version || env.draws.includes(version)) return null
  return new IiiError('unsupported', `${what} is catalogue ${version}, this iii app draws ${draws}`)
}

/** What `share` and `saveFile` send of a file: its bytes, or where the worker has it. */
function sent(asked: string, { data, file, mime, filename }: Partial<ShareFile & ShareHostFile>): JsonObject {
  if (data === undefined && file === undefined) throw new IiiError('invalid', `${asked} has nothing to send`)
  return args({ file: file === undefined ? file : fileOf(asked, file), data, mime, filename })
}

function enumIndex(name: 'toastKind' | 'keyboardType', value: string | undefined): number | undefined {
  if (value === undefined) return undefined
  const i = (ENUMS[name] as readonly string[]).indexOf(value)
  return i < 0 ? undefined : i
}

const field =
  <T>(key: string, fallback: T) =>
  (v: JsonValue) => {
    const x = v && typeof v === 'object' && !Array.isArray(v) ? (v as JsonObject)[key] : undefined
    return (x === undefined ? fallback : x) as T
  }

// ── The object ──────────────────────────────────────────────────────────────

const nav: Nav = {
  push<R extends JsonValue = JsonValue>(page: string, params?: JsonObject): Promise<R | null> {
    if (!declaredPages.has(page)) {
      return Promise.reject(new IiiError('invalid', `nav.push: "${page}" is not one of the pages of defineApp`))
    }
    return request(METHOD.navPush, args({ page, params })).then(field<R | null>('result', null))
  },
  pop(page, result) {
    notify(METHOD.navPop, args({ page: page.inst, result }))
  },
  replace(page, name, params) {
    if (!declaredPages.has(name))
      throw new IiiError('invalid', `nav.replace: "${name}" is not one of the pages of defineApp`)
    notify(METHOD.navReplace, args({ page: page.inst, name, params }))
  },
  popToRoot() {
    notify(METHOD.navPopToRoot, {})
  },
}

const ui: Ui = {
  toast: ((text: string, opts?: 'info' | 'success' | 'error' | ToastOptions) => {
    if (opts !== null && typeof opts === 'object') {
      checkSince('iii.ui.toast with an action', 3)
      const kind = enumIndex('toastKind', opts.kind)
      return request(METHOD.toast, args({ text: String(text), kind, action: String(opts.action) })).then(
        (v) => field<boolean>('action', false)(v) === true,
      )
    }
    notify(METHOD.toast, args({ text: String(text), kind: enumIndex('toastKind', opts) }))
  }) as Ui['toast'],
  actionMenu(anchor, menu) {
    const actions = (menu?.actions ?? []).map((a) =>
      args({ label: String(a.label), icon: a.icon, destructive: a.destructive, hint: a.hint, checked: a.checked }),
    )
    return request(
      METHOD.actionMenu,
      args({ anchor: anchor ? anchor.id : undefined, title: menu?.title, subtitle: menu?.subtitle, actions }),
    ).then((v) => {
      const index = field<number>('index', -1)(v)
      return typeof index === 'number' ? index : -1
    })
  },
  confirm(opts) {
    return request(
      METHOD.confirm,
      args({ title: opts.title, message: opts.message, confirm: opts.confirm, destructive: opts.destructive }),
    ).then((v) => field<boolean>('ok', false)(v) === true)
  },
  prompt(opts) {
    return request(
      METHOD.prompt,
      args({
        title: opts.title,
        message: opts.message,
        initial: opts.initial,
        placeholder: opts.placeholder,
        confirm: opts.confirm,
        keyboard: enumIndex('keyboardType', opts.keyboard),
        mono: opts.mono,
      }),
    ).then((v) => {
      const text = field<string | null>('text', null)(v)
      return typeof text === 'string' ? text : null
    })
  },
  focus(node, focused = true) {
    notify(METHOD.focus, { node: node.id, focused })
  },
  reveal(node, key) {
    return request(METHOD.reveal, args({ node: node.id, key })).then((v) => field<boolean>('shown', false)(v) === true)
  },
}

function checkKey(key: string): IiiError | null {
  if (typeof key !== 'string' || !key) return new IiiError('invalid', 'storage keys are non-empty strings')
  if (key.length > LIMITS.maxStorageKeyChars) {
    return new IiiError('invalid', `storage keys have at most ${LIMITS.maxStorageKeyChars} characters`)
  }
  return null
}

const storage: KvStorage = {
  get<T extends JsonValue = JsonValue>(key: string): Promise<T | null> {
    const bad = checkKey(key)
    if (bad) return Promise.reject(bad)
    return request(METHOD.storageGet, { key }).then(field<T | null>('value', null))
  },
  set(key, value) {
    const bad = checkKey(key)
    if (bad) return Promise.reject(bad)
    return request(METHOD.storageSet, { key, value: value ?? null }).then(() => undefined)
  },
  remove(key) {
    const bad = checkKey(key)
    if (bad) return Promise.reject(bad)
    return request(METHOD.storageRemove, { key }).then(() => undefined)
  },
  keys() {
    return request(METHOD.storageKeys, {}).then((v) => {
      const keys = field<unknown>('keys', [])(v)
      return Array.isArray(keys) ? keys.map(String) : []
    })
  },
}

const isChatText = (text: unknown): text is string =>
  typeof text === 'string' && text.trim() !== '' && text.length <= LIMITS.maxChatTextChars
const badChatText = (asked: 'start' | 'open') =>
  new IiiError('invalid', `iii.chat.${asked} needs a text of 1 to ${LIMITS.maxChatTextChars} characters`)

const chat: Chat = {
  start(text) {
    checkSince('iii.chat', 6)
    if (!isChatText(text)) return Promise.reject(badChatText('start'))
    return request(METHOD.chatStart, { text }).then((v) => field<boolean>('opened', false)(v) === true)
  },
  open(session, opts) {
    checkSince('iii.chat', 6)
    if (typeof session !== 'string' || !session) {
      return Promise.reject(new IiiError('invalid', 'iii.chat.open needs a session id'))
    }
    const text = opts?.text ?? undefined
    if (text !== undefined) {
      if (!isChatText(text)) return Promise.reject(badChatText('open'))
      // An older app would open it without the text and say that it did. No warning: it fails here by itself.
      const old = older(9, 'iii.chat.open: a text')
      if (old) return Promise.reject(old)
    }
    return request(METHOD.chatOpen, args({ session, text })).then((v) => field<boolean>('opened', false)(v) === true)
  },
}

/** A whole number from `min` to `max`, or undefined (the host's own default). */
function within(value: number | undefined, min: number, max: number): number | undefined {
  return typeof value === 'number' && Number.isFinite(value)
    ? Math.min(max, Math.max(min, Math.round(value)))
    : undefined
}

const mic: Mic = {
  async start(opts) {
    checkSince('iii.mic', 6)
    if (opts?.to) checkOwn('call', opts.to.fn)
    const seconds = within(opts?.seconds, 1, LIMITS.micSecondsMax)
    const chunkMs = within(opts?.chunkMs, 100, 2_000)
    const { id, rate } = (await request(METHOD.micStart, args({ seconds, chunkMs }))) as {
      id: number
      rate: number
    }
    const recording: MicRecording = {
      rate,
      async sendTo(target) {
        checkOwn('call', target.fn)
        await request(METHOD.micSend, { id, to: { fn: target.fn, args: target.args ?? {} } })
      },
      stop: () => request(METHOD.micStop, { id }).then(() => undefined),
      done: request(METHOD.micDone, { id }) as unknown as Promise<MicEnded>,
    }
    // A recording that ends while nobody waits for `done` is no error of the app.
    recording.done.catch(() => {})
    if (opts?.to) {
      try {
        await recording.sendTo(opts.to)
      } catch (err) {
        recording.stop().catch(() => {})
        throw err
      }
    }
    return recording
  },
}

// <files> Left out of the bundle of an app that never asks for files (build.mjs).

/** The engine was away for a moment: sending goes on after it. */
const AWAY = /^(connection_lost|timeout|not_connected)$/

/** A file as the host told of it, with what the script does with it. No name in what it says: that goes in the log. */
function pickedFile(told: PickedFile): PickedFile {
  const { id, size } = told
  /** Where the next piece begins, as the host said last. */
  let sent = 0
  /** What got the pieces up to there: another target has none of them. */
  let sentTo = ''
  let sending = false
  let dropped = false
  let wake: (() => void) | undefined
  return {
    ...told,
    async sendTo<T>(target: FileTarget, opts?: SendOptions) {
      checkOwn('call', target?.fn)
      if (sending) throw new IiiError('busy', `iii.files: file ${id} is being sent`)
      const to = { fn: target.fn, args: target.args ?? {} }
      const now = JSON.stringify(to)
      if (now !== sentTo) sent = 0
      sentTo = now
      sending = true
      let tries = 0
      try {
        for (;;) {
          try {
            const answered = await request(METHOD.filesSend, { id, to, offset: sent })
            tries = 0
            sent = field('sent', size)(answered)
            run(() => opts?.onProgress?.(size ? sent / size : 1))
            if (sent >= size) return field('answer', null)(answered) as T
          } catch (err) {
            if (!AWAY.test((err as IiiError).code) || (tries > 2 && !dropped)) throw err
            const ms = 1000 << tries++
            // Dropped before this was heard of: nothing to wait for.
            if (!dropped)
              await new Promise<void>((done) => {
                wake = done
                setTimeout(done, ms)
              })
          }
          if (dropped) throw new IiiError('cancelled', `iii.files: file ${id} was dropped`)
        }
      } finally {
        sending = false
      }
    },
    drop() {
      if (dropped) return
      dropped = true
      notify(METHOD.filesDrop, { id })
      wake?.()
    },
  }
}

const files: Files = {
  async pick(opts) {
    const old = older(11, 'iii.files')
    if (old) throw old
    const max = within(opts?.max, 1, LIMITS.maxFilesPicked)
    const maxBytes = within(opts?.maxBytes, 1, LIMITS.maxFileBytes)
    const told = await request(METHOD.filesPick, args({ accept: opts?.accept, max, maxBytes, preview: opts?.preview }))
    return {
      files: field<PickedFile[]>('files', [])(told).map(pickedFile),
      refused: field<RefusedFile[]>('refused', [])(told),
    }
  },
}
// </files>

const URL_SCHEMES = /^(https?|mailto):/i

export const iii: Iii = {
  app,
  call<T = JsonValue>(fn: string, payload?: JsonValue, opts?: CallOptions): Promise<T> {
    try {
      checkOwn('call', fn)
    } catch (err) {
      return Promise.reject(err)
    }
    let timeoutMs: number | undefined
    if (opts?.timeoutMs !== undefined) {
      timeoutMs = Math.min(
        Math.max(1, Math.trunc(opts.timeoutMs) || LIMITS.callTimeoutMsDefault),
        LIMITS.callTimeoutMsMax,
      )
    }
    return request(METHOD.call, args({ fn, payload, timeoutMs })) as Promise<T>
  },
  on<P = JsonValue>(functionId: string, source: ObserveSource, handler: (payload: P) => void) {
    checkOwn('observe', functionId)
    const { ready, off } = observe(
      functionId,
      source?.args ?? {},
      source?.filters ?? {},
      handler as (p: JsonValue) => void,
    )
    return Object.assign(off, { ready })
  },
  nav,
  env,
  onEnv(handler) {
    envHandlers.add(handler)
    return () => {
      envHandlers.delete(handler)
    }
  },
  ui,
  chat,
  mic,
  // <files>
  files,
  // </files>
  clipboard: {
    writeText(text) {
      return request(METHOD.clipboardWrite, { text: String(text) }).then(() => undefined)
    },
    async writeFile(file, as) {
      if (as !== 'image' && as !== 'text') {
        throw new IiiError('invalid', "iii.clipboard.writeFile: as is 'image' or 'text'")
      }
      await request(METHOD.clipboardWrite, { file: fileOf('iii.clipboard.writeFile', file), as })
    },
  },
  openUrl(url, opts) {
    const own = `iii://${iii.app.ns}/`
    if (!URL_SCHEMES.test(String(url)) && !String(url).startsWith(own)) {
      return Promise.reject(
        new IiiError('forbidden', `openUrl only opens http, https and mailto URLs, and ${own}… (not ${url})`),
      )
    }
    const brings = /^iii:[^?]*\?(save|open)=/.test(url) && older(14, 'iii.openUrl that brings a file')
    if (brings) return Promise.reject(brings)
    return request(METHOD.openUrl, args({ url: String(url), files: opts?.files as JsonValue })).then(
      (v) => field<boolean>('opened', false)(v) === true,
    )
  },
  async share(item) {
    const it: Partial<ShareText & ShareFile & ShareHostFile> = item ?? {}
    const words = it.text !== undefined && it.data === undefined && it.file === undefined
    await request(METHOD.share, words ? args({ text: it.text, title: it.title }) : sent('iii.share', it))
  },
  async saveFile(item) {
    const saved = await request(METHOD.saveFile, sent('iii.saveFile', item ?? {}))
    return { path: String(field<string>('path', '')(saved)) }
  },
  storage,
  reportError(error, opts) {
    reportError(error, opts)
  },
}
