import type { IiiClient } from '@/lib/iii-client'
import { browserListState } from './browser-list-state'

/** One scope for the ADE's chat list; each piece of it is a key. */
export const CHAT_LIST_SCOPE = 'ade_chat_list'
const ON_CHANGED_FN = 'state::on-changed'
/** `iii::`, so the delivery spans read as internal and stay out of Traces. */
const CHANGED_HANDLER = 'iii::console::chat_list_changed'
/** Times in a row another browser may get ahead of a write before it waits
 *  for the next change to be told. */
const MAX_MISSES = 5

type SyncClient = Pick<
  IiiClient,
  'call' | 'on' | 'observe' | 'browserId' | 'addConnectionStateListener'
>

interface SharedListOptions<T> {
  /** The browser's own copy: its localStorage key, and how it is read. */
  storageKey: string
  load: () => T
  save: (value: T) => void
  /** The key in `ade_chat_list`. */
  stateKey: string
  parse: (value: unknown) => T
  /** What the engine has, with what only this browser knew added to it. */
  adopt: (engine: T, browser: T) => T
  isEmpty: (value: T) => boolean
}

/**
 * A piece of the chat list (pins; archive and order) kept in the engine's
 * `state`, so a phone shows what the desk pinned. The browser keeps a copy:
 * the list paints from it at once, and on an engine without the state worker
 * it is all there is, as it was before.
 *
 * A change lands in the copy first and is then made on the engine's value
 * with `state::compare-and-set`: the change itself is replayed on whatever is
 * there, never the whole list written over another browser's.
 */
export function sharedListState<T>({
  storageKey,
  load,
  save,
  stateKey,
  parse,
  adopt,
  isEmpty,
}: SharedListOptions<T>) {
  const local = browserListState(storageKey, load, save)
  /** Set while this browser's copy says what the engine says. */
  const mirrorKey = `${storageKey}-in-engine`
  const at = { scope: CHAT_LIST_SCOPE, key: stateKey }

  let client: SyncClient | null = null
  /** The engine's value as it was last seen, for `expected`. */
  let stored: unknown
  let read = false
  /** Changes the engine has not taken yet, oldest first. Each may be made
   *  twice, so each says what it wants ("pinned"), never "the other way". */
  let waiting: ((current: T) => T)[] = []
  let writing = false
  /** The copy holds something the engine was never told. */
  let ahead: boolean | null = null

  const mirrors = () => {
    try {
      return window.localStorage.getItem(mirrorKey) === '1'
    } catch {
      return false
    }
  }
  const setMirrors = (value: boolean) => {
    try {
      if (value) window.localStorage.setItem(mirrorKey, '1')
      else window.localStorage.removeItem(mirrorKey)
    } catch {
      // Private mode: every visit merges again, which changes nothing twice.
    }
  }
  const show = () =>
    local.update(() =>
      waiting.reduce((value, change) => change(value), parse(stored)),
    )

  const write = async () => {
    if (writing || !client || !read) return
    writing = true
    try {
      let misses = 0
      while (waiting.length > 0 && misses < MAX_MISSES) {
        const making = waiting
        const base = parse(stored)
        const value = making.reduce((current, change) => change(current), base)
        if (value !== base) {
          const answer = await client.call<{
            swapped?: boolean
            current?: unknown
          } | null>('state::compare-and-set', {
            ...at,
            ...(stored === null ? {} : { expected: stored }),
            value,
          })
          if (answer?.swapped !== true) {
            stored = answer?.current ?? null
            misses += 1
            continue
          }
          stored = value
        }
        waiting = waiting.slice(making.length)
      }
      if (waiting.length === 0) setMirrors(true)
      show()
    } catch {
      // Kept for the next connection; the browser's copy already shows it.
    } finally {
      writing = false
    }
  }

  const pull = async () => {
    const from = client
    if (!from) return
    try {
      const value = await from.call<unknown>('state::get', at)
      if (client !== from || writing) return
      stored = value ?? null
      read = true
      if (ahead) {
        ahead = false
        const own = local.read()
        if (!isEmpty(own))
          waiting = [(engine) => adopt(engine, own), ...waiting]
      }
      if (waiting.length > 0) await write()
      else {
        setMirrors(true)
        show()
      }
    } catch {
      // No state worker, or it is away: the browser's copy stands.
    }
  }

  let users = 0
  let stop: (() => void) | null = null

  /** Keep the copy current while a list is on screen. */
  const connect = (next: SyncClient): (() => void) => {
    users += 1
    if (users === 1) {
      ahead ??= !mirrors()
      client = next
      // Held open, so the copy outlives the list that is leaving.
      const offLocal = local.listen(() => {})
      const handler = `${CHANGED_HANDLER}_${stateKey}`
      const off = next.on(handler, (payload: unknown) => {
        const event = payload as {
          scope?: unknown
          key?: unknown
          new_value?: unknown
        } | null
        if (event?.scope !== at.scope || event.key !== at.key) return
        // A write of ours is in the air: its answer says what is stored.
        if (writing || !read) return
        stored = event.new_value ?? null
        if (waiting.length > 0) void write()
        else show()
      })
      const offObserver = next.observe(
        {
          function_id: ON_CHANGED_FN,
          filters: {
            'input.scope': { $eq: at.scope },
            'input.key': { $eq: at.key },
          },
        },
        `${handler}::${next.browserId}`,
      )
      const offState = next.addConnectionStateListener((state) => {
        if (state === 'connected') void pull()
      })
      stop = () => {
        offState()
        off()
        try {
          offObserver()
        } catch {
          // The SDK is already disposed.
        }
        offLocal()
      }
    }
    let left = false
    return () => {
      if (left) return
      left = true
      users -= 1
      if (users > 0) return
      stop?.()
      stop = null
      // `client` stays: a change made as the list leaves (an undo) still goes.
    }
  }

  return {
    read: local.read,
    use: local.use,
    connect,
    update(change: (current: T) => T): void {
      const before = local.read()
      const next = change(before)
      if (next === before) return
      // Read before the mark goes: these changes are queued, not forgotten.
      ahead ??= !mirrors()
      setMirrors(false)
      local.update(() => next)
      waiting = [...waiting, change]
      void write()
    },
  }
}
