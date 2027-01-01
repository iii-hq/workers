/**
 * Messages of the Chat (catalogue 10): what the iii app draws where a
 * function of this worker ran in a conversation, whoever ran it. The
 * declaration (which functions, and when) goes in `ready` and, through the
 * build, in the worker's descriptor, so the host knows what to look for
 * without the VM. `params` and `text` run here, in the worker's VM, and the
 * view reads what they made with `useMessage()`.
 */

import {
  type Accessor,
  batch,
  type Component,
  catchError,
  createComponent,
  createContext,
  createMemo,
  createRenderEffect,
  createRoot,
  createSignal,
  useContext,
} from 'solid-js'
import type { Instance } from './app'
import { Message } from './components'
import { CATALOG_VERSION } from './generated/catalog'
import * as LIMITS from './generated/limits'
import { messageSupport, mounts } from './runtime/message-support'
import { type ElementNode, setPageRoot } from './runtime/tree'
import { isVmStop, reportError } from './runtime/wire'
import type { JsonObject, JsonValue } from './types'
import { useWidgetSurface, type WidgetPlace } from './widget'

/** The catalogue a message needs at least. */
export const MESSAGE_CATALOG = 10

/** A call of one of the message's functions, as the conversation has it. */
export interface MessageCall {
  /** The function's id: one of the message's `of`. */
  fn: string
  /** What it was asked. A string longer than `LIMITS.maxMessageValueChars` is cut there. */
  input: JsonObject
  /** What it answered; null while it runs, and when the app has no whole answer. Cut as `input`. */
  output: JsonValue
  /** `started` is only seen with `when: 'started'`. */
  state: 'started' | 'done'
}

export interface MessageOptions<P extends JsonObject = JsonObject> {
  /** `[a-z][a-z0-9-]{0,31}`, one of its own in the app. */
  id: string
  /** The functions of this worker the message hangs on, 1 to `LIMITS.maxMessageFunctions`. */
  of: readonly string[]
  /** `done` (the default): a call counts once it is over. `started`: from its first moment. */
  when?: 'done' | 'started'
  /**
   * The functions of this worker that the message calls by itself, or shows a
   * file of (an `Image`'s, a `Video`'s), which only read. Any other is
   * `forbidden` until the person touches it: a message starts because somebody
   * reads a conversation.
   */
  reads?: readonly string[]
  /**
   * The lowest catalogue the view needs, 10 or more. Default: the one
   * `defineApp` says. A worker whose pages ask for a newer one says the
   * message's own here, or an iii app that can't draw the pages wouldn't show
   * the message either.
   */
  catalog?: number
  /**
   * What the view needs of one call, as plain JSON; null leaves the call
   * out, and it keeps its row. One answer is one message: its calls come out as a list
   * (`useMessage().items()`), equal ones once.
   */
  params: (call: MessageCall) => P | null | undefined
  /** The message in words: what is found, copied, read aloud, and shown where the view can't be. */
  text: (items: readonly P[]) => string
  /** What is inside the frame; the host draws the frame. Reads `useMessage()`. */
  view: Component
}

/** What `defineMessage` returns, for `defineApp({ messages })`. */
export interface MessageDefinition<P extends JsonObject = JsonObject> extends MessageOptions<P> {
  readonly __message: true
}

/** Declares a message; give it to `defineApp({ messages: [ … ] })`. */
export function defineMessage<P extends JsonObject>(message: MessageOptions<P>): MessageDefinition<P> {
  messageSupport.current ??= { declare }
  mounts.message = mount
  return { ...message, __message: true }
}

// ── The declaration on the wire ─────────────────────────────────────────────

/** A message as `ready.messages` and the descriptor carry it (catalog.json `message.declaration`). */
export interface MessageDeclaration {
  id: string
  of: string[]
  when: 'done' | 'started'
  catalog: number
  /** Absent when it calls none by itself. */
  reads?: string[]
}

const ID = /^[a-z][a-z0-9-]{0,31}$/

declare const __IIIUI_NS__: string | undefined

function fail(where: string, message: string): never {
  throw new Error(`defineApp: message ${where}: ${message}`)
}

/** The messages the app declared, by id. */
const declared = new Map<string, MessageDefinition<any>>()

function declare(messages: readonly unknown[], appCatalog: number): MessageDeclaration[] {
  if (messages.length > LIMITS.maxMessagesPerApp) {
    throw new Error(`defineApp: at most ${LIMITS.maxMessagesPerApp} messages, got ${messages.length}`)
  }
  const ns = typeof __IIIUI_NS__ === 'string' ? __IIIUI_NS__ : ''
  const taken = new Map<string, string>()
  return messages.map((given, i) => {
    const m = given as MessageDefinition
    if (m?.__message !== true) fail(`${i}`, 'is not a defineMessage(…) result')
    if (typeof m.id !== 'string' || !ID.test(m.id)) fail(JSON.stringify(m.id), 'the id must match [a-z][a-z0-9-]{0,31}')
    const where = `"${m.id}"`
    if (declared.has(m.id)) fail(where, 'the id appears twice')
    declared.set(m.id, m)
    const functions = (key: 'of' | 'reads', given: unknown, least: number): string[] => {
      if (!Array.isArray(given) || given.length < least || given.length > LIMITS.maxMessageFunctions) {
        fail(where, `${key}: ${least} to ${LIMITS.maxMessageFunctions} functions`)
      }
      for (const fn of given) {
        if (typeof fn !== 'string' || !/^[^:\s]+::\S+$/.test(fn)) {
          fail(where, `${key}: ${JSON.stringify(fn)} is not a function id (<ns>::…)`)
        }
        if (ns && !fn.startsWith(`${ns}::`)) fail(where, `${key}: must be functions of ${ns} (${ns}::…), not ${fn}`)
      }
      return [...given]
    }
    const of = functions('of', m.of, 1)
    const reads = functions('reads', m.reads ?? [], 0)
    for (const fn of of) {
      const other = taken.get(fn)
      if (other !== undefined) {
        fail(where, other === m.id ? `of: ${fn} appears twice` : `of: ${fn} already has the message "${other}"`)
      }
      taken.set(fn, m.id)
    }
    const when = m.when ?? 'done'
    if (when !== 'done' && when !== 'started') fail(where, `when is 'done' or 'started', got ${JSON.stringify(when)}`)
    for (const key of ['params', 'text', 'view'] as const) {
      if (typeof m[key] !== 'function') fail(where, `has no ${key}`)
    }
    const catalog = m.catalog ?? Math.max(appCatalog, MESSAGE_CATALOG)
    if (!Number.isInteger(catalog) || catalog < MESSAGE_CATALOG || catalog > CATALOG_VERSION) {
      fail(where, `catalog is a version from ${MESSAGE_CATALOG} to ${CATALOG_VERSION}, got ${catalog}`)
    }
    return { id: m.id, of, when, catalog, ...(reads.length ? { reads } : {}) }
  })
}

// ── A mounted message ───────────────────────────────────────────────────────

/** A mounted message, as `useMessage()` gives it to the view. */
export interface MessageHandle<P extends JsonObject = JsonObject> {
  /** The host's instance id of this message. */
  readonly inst: number
  /** The declared id. */
  readonly message: string
  /** What `params` made of the answer's calls, in their order, equal ones once; never empty in a view. */
  items: Accessor<readonly P[]>
  /** How wide the message is, in dp. */
  width: Accessor<number>
  /** The conversation it is in. */
  readonly session: string
}

const MessageContext = /* @__PURE__ */ createContext<MessageHandle>()

/** The message being drawn: what its calls said, as signals. */
export function useMessage<M extends MessageDefinition<any> = MessageDefinition>(): M extends MessageDefinition<infer P>
  ? MessageHandle<P>
  : MessageHandle {
  const handle = useContext(MessageContext)
  if (!handle) throw new Error('useMessage is only available inside the view of a message')
  return handle as never
}

/** Where a view is drawn, for one that a widget and a message share. */
export interface Surface {
  readonly place: 'message' | WidgetPlace
  /** In dp: a message's own width, a widget's body. */
  width: Accessor<number>
  /** The conversation, in a message and in the Context. */
  readonly session?: string
}

/** Where the view is drawn: in the Chat (`message`), beside it (`context`) or on the Dashboard. Not in a page. */
export function useSurface(): Surface {
  const m = useContext(MessageContext)
  if (m) return { place: 'message', width: m.width, session: m.session }
  const widget = useWidgetSurface()
  if (!widget) throw new Error('useSurface is only available inside the view of a widget or of a message')
  return widget
}

const object = (value: unknown): JsonObject =>
  value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as JsonObject) : {}

/** `params.calls` as the host gives them; what isn't a call is left out. */
function callsOf(given: unknown): MessageCall[] {
  const calls = object(given).calls
  if (!Array.isArray(calls)) return []
  return calls.map(object).flatMap((c) =>
    typeof c.fn === 'string'
      ? [
          {
            fn: c.fn,
            input: object(c.input),
            output: c.output ?? null,
            state: c.state === 'started' ? 'started' : 'done',
          } as const,
        ]
      : [],
  )
}

function mount(inst: number, id: string, given: unknown, surface: unknown): Instance | undefined {
  const def = declared.get(id)
  if (!def) {
    reportError(new Error(`the host mounted message "${id}", which defineApp did not declare`))
    return undefined
  }
  return createRoot((dispose) => {
    const { root, widget } = draw(inst, def, given, surface)
    createRenderEffect(() => setPageRoot(inst, root))
    return { dispose, ref: Object.freeze({ inst, name: id, params: Object.freeze({}) }), widget }
  })
}

/**
 * The `Message` of an instance, and what changes it in place. What fails in
 * it leaves the words, or the rows of the calls, and never takes the
 * worker's other surfaces with it: only a VM that stopped is fatal.
 */
function draw(inst: number, def: MessageDefinition<any>, given: unknown, surface: unknown) {
  const dim = (value: unknown) => {
    const w = object(value).w
    return typeof w === 'number' && Number.isFinite(w) && w >= 0 ? Math.min(w, 10_000) : 0
  }
  const session = object(surface).session
  const [width, setWidth] = createSignal(dim(surface))
  const [calls, setCalls] = createSignal(callsOf(given))
  // The view failed: nothing of it is drawn until its calls change.
  const [failed, setFailed] = createSignal(false)
  const wrong = (err: unknown) => {
    if (isVmStop(err)) throw err
    reportError(err)
  }

  // One entry for each call that says something, by its JSON: the same thing done twice is there once. What was there
  // keeps its object, so a For leaves what it draws of it alone (a video goes on playing as the next file comes).
  let last = new Map<string, JsonObject>()
  // The others are left to the host, which keeps their rows.
  const [left, setLeft] = createSignal<number[] | null>(null, { equals: (a, b) => String(a) === String(b) })
  // Told also of a call that changes nothing of what is drawn: the host waits for it with the call's row.
  const [counted, setCounted] = createSignal(0)
  const items = createMemo(
    () => {
      const seen = new Map<string, JsonObject>()
      const out: number[] = []
      calls().forEach((call, i) => {
        try {
          const made = def.params(call)
          if (made == null) {
            out.push(i)
            return
          }
          if (typeof made !== 'object' || Array.isArray(made)) {
            throw new Error(`message "${def.id}": params must answer an object or null`)
          }
          const key = JSON.stringify(made)
          if (!seen.has(key)) seen.set(key, last.get(key) ?? made)
        } catch (err) {
          wrong(err)
          out.push(i)
        }
      })
      last = seen
      setLeft(out.length ? out : null)
      setCounted(calls().length)
      return [...seen.values()]
    },
    [] as JsonObject[],
    { equals: (a, b) => a.length === b.length && a.every((item, i) => item === b[i]) },
  )
  const words = createMemo(() => {
    if (!items().length) return null
    try {
      const said = def.text(items())
      if (typeof said !== 'string' || !said.trim()) {
        throw new Error(`message "${def.id}": text must answer words`)
      }
      return said.slice(0, LIMITS.maxMessageTextChars)
    } catch (err) {
      wrong(err)
      return null
    }
  })
  const handle: MessageHandle = {
    inst,
    message: def.id,
    items,
    width,
    session: typeof session === 'string' ? session : '',
  }
  const some = createMemo(() => items().length > 0)
  // An error of the view, or of an effect in it, takes the view away and leaves the words.
  const view = () =>
    catchError(
      () =>
        createComponent(MessageContext.Provider, {
          value: handle,
          get children() {
            return createComponent(def.view, {})
          },
        }),
      (err) => {
        wrong(err)
        setFailed(true)
      },
    )
  const body = createMemo(() => (some() && !failed() ? view() : null))
  const root = createComponent(Message, {
    get text() {
      return words()
    },
    get left() {
      return left()
    },
    get calls() {
      return counted()
    },
    get children() {
      return body()
    },
  }) as unknown as ElementNode
  const widget = {
    surface: (value: unknown) => {
      setWidth(dim(value))
    },
    // A view that failed is tried again with the new calls, not with the ones it failed on.
    params: (value: unknown) =>
      batch(() => {
        setCalls(callsOf(value))
        setFailed(false)
      }),
  }
  return { root, widget }
}
