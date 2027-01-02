import { useSyncExternalStore } from 'react'
import type { Message } from '@/types/chat'

/**
 * Fresh sessions (`/clear`). The chat waits for its next message, and only
 * right before that one does the harness get its `/clear`. Kept for the page,
 * not saved: until then nothing has happened, and a reload forgets it.
 */
const armed = new Set<string>()
/** The chats with a message sent that starts one: whether it did, or was
 *  turned away before. Rejects when the harness refused. */
const starting = new Map<string, Promise<boolean>>()
/** The messages of each chat that the harness doesn't have yet. */
const onTheirWay = new Map<string, Set<Promise<void>>>()
const listeners = new Set<() => void>()

function tell() {
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Has the next message of the chat start a fresh session, or not any more. */
export function armFreshSession(conversationId: string, on = true): void {
  if (on) armed.add(conversationId)
  else armed.delete(conversationId)
  tell()
}

export interface SendInOrder {
  /** The message is for a fresh session. */
  startsFresh: boolean
  /**
   * Starts that one with `clear` as soon as the harness has every message sent
   * before this one, or waits for the message that does. `clear` answers false
   * when it started none after all: the chat waits for its next message again.
   */
  start: (clear: () => Promise<unknown>) => Promise<void>
  /** The harness has the message: what is sent after it may go out. */
  arrived: () => void
}

/**
 * Sends one message of the chat. `joins`: it takes the fresh session the chat
 * waits for, or joins the one that is starting. Taken as it is sent, so that
 * `/clear` typed from then on is for the next message. One turned away before
 * `start`, or refused, leaves the chat waiting again.
 */
export async function sendInOrder(
  conversationId: string,
  joins: boolean,
  send: (order: SendInOrder) => Promise<void>,
): Promise<void> {
  const others = onTheirWay.get(conversationId) ?? new Set()
  const earlier = Promise.all(others)
  let arrived = () => {}
  const arrival = new Promise<void>((resolve) => {
    arrived = resolve
  })
  onTheirWay.set(conversationId, others.add(arrival))
  void arrival.then(() => others.delete(arrival))

  let end: ((outcome: boolean | Promise<never>) => void) | undefined
  const take = () => {
    const going = new Promise<boolean>((resolve) => {
      end = (outcome) => {
        end = undefined
        // Told once, with both changed: the banner stays.
        if (starting.get(conversationId) === going) {
          starting.delete(conversationId)
        }
        if (outcome !== true) armed.add(conversationId)
        tell()
        resolve(outcome)
      }
    })
    // Nobody else may wait for it.
    going.catch(() => {})
    armed.delete(conversationId)
    starting.set(conversationId, going)
    tell()
  }
  const joined = joins ? starting.get(conversationId) : undefined
  const own = joins && armed.has(conversationId)
  if (own) take()
  try {
    await send({
      startsFresh: own || joined !== undefined,
      start: async (clear) => {
        if (!own) {
          if (await joined) return
          // That message was turned away: the next one takes it, in the order
          // they were sent.
          await earlier
          if (!armed.has(conversationId)) return
          take()
        }
        try {
          await earlier
          const started = await clear()
          end?.(started !== false)
        } catch (error) {
          end?.(Promise.reject(error))
          throw error
        }
      },
      arrived,
    })
  } finally {
    end?.(false)
    arrived()
  }
}

export function resetFreshSessionsForTests(): void {
  armed.clear()
  starting.clear()
  onTheirWay.clear()
}

/** What the agent may know: the messages since the last fresh session. */
export function sinceFresh(messages: readonly Message[]): Message[] {
  let from = 0
  messages.forEach((message, at) => {
    if (message.role === 'system' && message.cleared) from = at + 1
  })
  return messages.slice(from)
}

/** Whether anything was said since then, or ever. */
export function saidSinceFresh(messages: readonly Message[]): boolean {
  return sinceFresh(messages).some(
    ({ role }) => role === 'user' || role === 'assistant',
  )
}

/** Whether the chat waits for its next message, or for the harness. */
export function freshSessionState(
  conversationId: string,
): 'armed' | 'starting' | null {
  if (armed.has(conversationId)) return 'armed'
  return starting.has(conversationId) ? 'starting' : null
}

export function useFreshSession(conversationId: string) {
  return useSyncExternalStore(
    subscribe,
    () => freshSessionState(conversationId),
    () => null,
  )
}
