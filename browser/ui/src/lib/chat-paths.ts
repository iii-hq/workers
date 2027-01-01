/**
 * What a chat is part of: a sub-agent and a side chat belong to the chat they
 * were started in. The worker keeps a tab under the session that opened it;
 * here the page finds out whether that session is part of the chat on screen.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useSyncExternalStore } from 'react'

/** As far up as `crates/calling-chat` looks. */
const MAX_PARENTS = 8

export interface ChatPath {
  /** The chats it is part of, the nearest first. */
  above: readonly string[]
  /** What it is there. Null for a chat of its own. */
  as: 'sub-agent' | 'side chat' | null
  /** Session-manager doesn't know it: never sent, or deleted. */
  gone?: true
}

/** By chat id. One that is missing is not known (yet). */
export type ChatPaths = ReadonlyMap<string, ChatPath>

let paths: ChatPaths = new Map()
/** Lookups under way, shared by everybody who asks meanwhile. */
const asked = new Map<string, Promise<boolean>>()
/** Known for good: every link is a sub-agent's. A side chat can be kept as a
 * chat of its own, and one nobody knows may still be sent. */
const settled = new Set<string>()
/** A failed lookup is tried again after this long, then after twice as long
 * each time, up to `AGAIN_MS`. What may change is asked for that often too. */
const RETRY_MS = 3_000
const AGAIN_MS = 60_000
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export const chatPaths = (): ChatPaths => paths

/** Whether `from` is `chat` or a part of it, as far as that is known. */
export function isPartOf(from: string, chat: string, known: ChatPaths): boolean {
  return from === chat || known.get(from)?.above.includes(chat) === true
}

interface Session {
  meta?: { metadata?: Record<string, unknown> | null } | null
}

const LINKS = [
  ['parent_session_id', 'sub-agent'],
  ['side_chat_of', 'side chat'],
] as const

async function resolve(iii: ExtensionIii, id: string) {
  const above: string[] = []
  let as: ChatPath['as'] = null
  let forGood = true
  let gone = false
  let chat = id
  while (above.length < MAX_PARENTS) {
    // Null: an unsent draft, or deleted. What is above it can't be known.
    const session = await iii.call<Session | null>('session::get', { session_id: chat })
    if (!session) {
      forGood = false
      gone = chat === id
    }
    const metadata = session?.meta?.metadata
    const link = LINKS.find(([key]) => typeof metadata?.[key] === 'string' && metadata[key])
    if (!link) break
    if (link[1] === 'side chat') forGood = false
    const parent = metadata?.[link[0]] as string
    if (parent === id || above.includes(parent)) break
    as ??= link[1]
    above.push(parent)
    chat = parent
  }
  const path: ChatPath = gone ? { above, as, gone } : { above, as }
  return { path, forGood }
}

/** Look `id` up, unless its answer is one for good. False when that failed;
 * what was known before stays. */
export function askChatPath(iii: ExtensionIii, id: string): Promise<boolean> {
  if (settled.has(id)) return Promise.resolve(true)
  const running = asked.get(id)
  if (running) return running
  const lookup = resolve(iii, id)
    .then(({ path, forGood }) => {
      if (forGood) settled.add(id)
      if (JSON.stringify(paths.get(id)) === JSON.stringify(path)) return true
      paths = new Map(paths).set(id, path)
      for (const listener of [...listeners]) listener()
      return true
    })
    .catch(() => false)
    .finally(() => asked.delete(id))
  asked.set(id, lookup)
  return lookup
}

/** Keep `ids` looked up for as long as somebody shows them. Returns what ends
 * it. */
export function followChatPaths(iii: ExtensionIii, ids: readonly string[]): () => void {
  let ended = false
  let failures = 0
  let asking = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const ask = async () => {
    if (asking) return
    asking = true
    clearTimeout(timer)
    const answers = await Promise.all(ids.map((id) => askChatPath(iii, id)))
    asking = false
    failures = answers.includes(false) ? failures + 1 : 0
    if (ended || ids.every((id) => settled.has(id))) return
    const wait = failures > 0 ? RETRY_MS * 2 ** (failures - 1) : AGAIN_MS
    timer = setTimeout(() => void ask(), Math.min(wait, AGAIN_MS))
  }
  void ask()
  const off = iii.addConnectionStateListener((state) => {
    if (state === 'connected' && failures > 0) void ask()
  })
  return () => {
    ended = true
    clearTimeout(timer)
    off()
  }
}

/** What the chats of these tabs are part of, seen from `chat`. Without a chat
 * on screen nothing is asked: every tab counts as the page's own. */
export function useChatPaths(
  iii: ExtensionIii,
  chat: string | null,
  tabs: readonly { conversation_id?: string }[],
): ChatPaths {
  const others = new Set(tabs.map((tab) => tab.conversation_id))
  others.delete(undefined)
  others.delete(chat ?? undefined)
  const wanted = chat ? JSON.stringify([...others].sort()) : '[]'
  useEffect(() => {
    const ids: string[] = JSON.parse(wanted)
    return ids.length > 0 ? followChatPaths(iii, ids) : undefined
  }, [iii, wanted])
  return useSyncExternalStore(subscribe, chatPaths, chatPaths)
}

/** Test seam. */
export function resetChatPaths(): void {
  paths = new Map()
  asked.clear()
  settled.clear()
}
