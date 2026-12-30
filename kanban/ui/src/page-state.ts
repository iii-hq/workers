import type { ExtensionIii } from '@iii-dev/console-ui'
import { createContext, useContext, useLayoutEffect, useMemo, useSyncExternalStore } from 'react'
import { CHANGE_FN, type ChangeEvent, CONFIG_EVENT, type Which } from './shared'

export const BoardFresh = createContext(false)
export const useBoardFresh = () => useContext(BoardFresh)

/** The connections made by `onBoard`, and which board each is for. */
const boards = new WeakMap<ExtensionIii, Which>()

/** The lists that answer for both boards unless told which one. */
const BOTH = new Set(['kanban::project::list', 'kanban::release::list'])

/**
 * The same connection, for one board: what goes through it to a kanban function is about that board, and only its
 * changes come back (`subscribeChanges`). Agent profiles, sessions, backups and the inbox are of this machine on either
 * board. On
 * the local one a ticket is still found by its key, wherever it is now.
 */
export function onBoard(iii: ExtensionIii, which: Which): ExtensionIii {
  const mark = (id: string) =>
    which === 'team'
      ? /^kanban::/.test(id) && !/^kanban::(agent|sessions|inbox|team|backup)::|^kanban::board::rekey$/.test(id)
      : BOTH.has(id) || id.startsWith('kanban::member::')
  const call: ExtensionIii['call'] = (id, payload, options) =>
    iii.call(id, mark(id) ? { ...payload, board: which } : payload, options)
  const scoped: ExtensionIii = {
    browserId: iii.browserId,
    call,
    trigger: call,
    on: (...args) => iii.on(...args),
    observe: (...args) => iii.observe(...args),
    addConnectionStateListener: (handler) => iii.addConnectionStateListener(handler),
  }
  boards.set(scoped, which)
  return scoped
}

/** A read on return needs the confirmed board. A write, even after a confirmation, must never queue for it. */
export function useBoardClient(iii: ExtensionIii, which: Which, identity: string | undefined, ready: boolean) {
  const connection = useMemo(() => {
    const client = onBoard(iii, which)
    const call = client.call
    const readers = new Set<() => void>()
    let active: boolean | undefined
    client.call = client.trigger = async <T>(...args: Parameters<ExtensionIii['call']>) => {
      const [id] = args
      if (!id.startsWith('kanban::')) return call<T>(...args)
      if (active === false && /::(get|list|links|info)$/.test(id)) {
        await new Promise<void>((resolve) => readers.add(resolve))
      }
      if (!active) throw new Error('Board settings have changed. Try again after the board updates.')
      return call<T>(...args)
    }
    return {
      client, identity,
      allow(value?: boolean) {
        active = value
        for (const resume of readers) resume()
        readers.clear()
      },
    }
  }, [iii, which, identity])
  useLayoutEffect(() => {
    connection.allow(ready)
    return () => connection.allow()
  }, [connection, ready])
  return connection.client
}

/** Whether an event is of the board this connection is for (any, for one that is for none). */
export function concerns(iii: ExtensionIii, event: ChangeEvent): boolean {
  const which = boards.get(iii)
  return !which || event?.event === CONFIG_EVENT || (event?.board === 'team') === (which === 'team')
}

type Listener = (event: ChangeEvent) => void

const hubListeners = new Set<Listener>()
let hubTeardown: (() => void) | null = null

function hubInit(iii: ExtensionIii): void {
  const handlerId = 'iii::kanban-ui::events'
  const offHandler = iii.on<ChangeEvent>(handlerId, (payload) => {
    for (const listener of [...hubListeners]) {
      try {
        listener(payload)
      } catch {
        undefined
      }
    }
  })
  const offObserver = iii.observe(CHANGE_FN, `${handlerId}::${iii.browserId}`)
  hubTeardown = () => {
    offObserver()
    offHandler()
  }
}

export function subscribeChanges(iii: ExtensionIii, listener: Listener): () => void {
  const heard: Listener = (event) => {
    if (concerns(iii, event)) listener(event)
  }
  hubListeners.add(heard)
  if (hubListeners.size === 1) hubInit(iii)
  return () => {
    hubListeners.delete(heard)
    if (hubListeners.size === 0 && hubTeardown) {
      hubTeardown()
      hubTeardown = null
    }
  }
}

/* ── own writes ───────────────────────────────────────────────────────── */

const ownWrites = new Map<string, string>()
const ownListeners = new Set<() => void>()
let ownVersion = 0

/**
 * The newest `updated_at` this browser tab got back from a write of its own,
 * per ticket id. A ticket that has not changed since is the user's own edit,
 * so it never counts as "changed since your last visit"; a later edit by an
 * agent does.
 */
export const OWN_WRITES: ReadonlyMap<string, string> = ownWrites

/** Record a write this tab made (the ticket as the server returned it). */
export function noteOwnWrite(ticket: { id: string; updated_at: string }): void {
  const known = ownWrites.get(ticket.id)
  if (known !== undefined && Date.parse(known) >= Date.parse(ticket.updated_at)) return
  ownWrites.set(ticket.id, ticket.updated_at)
  ownVersion += 1
  for (const listener of ownListeners) listener()
}

/** Re-render when an own write is recorded; the value only changes to say so. */
export function useOwnWritesVersion(): number {
  return useSyncExternalStore(
    (listener) => {
      ownListeners.add(listener)
      return () => ownListeners.delete(listener)
    },
    () => ownVersion,
  )
}
