/**
 * The programs that listen on this machine's ports, as the `ide` worker lists
 * them, for the empty tab and the line over a page from one of them.
 *
 * The list is of the `ide` worker's `localhost`, a tab's page of the browser
 * worker's. Both name theirs, and only with the same key do they mean the same
 * programs; without one, or without the worker, there is no list. Nothing here
 * asks a port anything.
 *
 * Reading the ports costs the machine something, so the list is followed only
 * while it is on a screen, once for everybody who shows it.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useSyncExternalStore } from 'react'
import { z } from 'zod'

export const SERVERS_LIST_FUNCTION_ID = 'shell::servers::list'
export const SERVERS_ON_CHANGED_FUNCTION_ID = 'shell::servers::on-changed'
const HANDLER = 'iii::browser-ui::servers'
/** Also what this machine runs and no chat started. */
const ALL = { all: true }

const serverSchema = z.object({
  id: z.string(),
  port: z.number(),
  url: z.string().regex(/^https?:\/\//),
  /** The program. Absent for another user's, or one that can't be looked into. */
  name: z.string().nullish(),
  folder: z.string().nullish(),
  /** The conversation it was started from. */
  session_id: z.string().nullish(),
})
export type RunningServer = z.infer<typeof serverSchema>

const answerSchema = z.object({
  servers: z.array(z.unknown()),
  supported: z.boolean(),
  read_at_ms: z.number(),
  localhost: z.string().nullish(),
})
type Answer = Omit<z.infer<typeof answerSchema>, 'servers'> & {
  servers: readonly RunningServer[]
}

function parseAnswer(raw: unknown): Answer | null {
  const parsed = answerSchema.safeParse(raw)
  if (!parsed.success) return null
  const servers = parsed.data.servers.flatMap((row) => {
    const server = serverSchema.safeParse(row)
    return server.success ? [server.data] : []
  })
  return { ...parsed.data, servers }
}

/** The newest event. What runs is what it says: it follows the ports, and a
 * server that restarts itself doesn't blink in it. */
let event: Answer | null = null
/** What the list said, which stands in until the first event. It alone knows
 * the chats. */
let list: Answer | null = null
/** The chat of each server the list has shown. */
let chats: ReadonlyMap<string, string | null> = new Map()
/** The `localhost` of the pages the browser worker opens. */
let ours: string | null = null
/** The ports no browser opens a page from (the Fetch standard's bad ports):
 * ssh, a name server, mail and the like. */
const NO_PAGE_PORTS = new Set([
  1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102,
  103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465,
  512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993,
  995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668,
  6669, 6679, 6697, 10080,
])
let shown: readonly RunningServer[] | null = null
const listeners = new Set<() => void>()

function publish(): void {
  const answer = event ?? list
  const usable = answer?.supported === true && ours !== null && answer.localhost === ours
  shown =
    usable && answer
      ? answer.servers
          .filter((server) => !NO_PAGE_PORTS.has(server.port))
          .map((server) => ({ ...server, session_id: chats.get(server.id) }))
      : null
  for (const listener of [...listeners]) listener()
}

/** What `browser::sessions::list` said; an older worker says nothing. */
export function noteBrowserLocalhost(key: string | null): void {
  if (key === ours) return
  ours = key
  publish()
}

let followers = 0
/** Goes up when following ends: an answer still on its way is not used. */
let round = 0
let unfollow: (() => void) | null = null

function follow(iii: ExtensionIii): () => void {
  const mine = round
  const readChats = async () => {
    try {
      const next = parseAnswer(await iii.call<unknown>(SERVERS_LIST_FUNCTION_ID, ALL))
      if (mine !== round || !next) return
      // Two answers can overtake each other.
      if (!list || next.read_at_ms >= list.read_at_ms) list = next
      chats = new Map([...chats, ...next.servers.map((s) => [s.id, s.session_id ?? null] as const)])
      publish()
    } catch {
      // No `ide` worker, or one without the list.
    }
  }
  const changed = (payload: unknown) => {
    const next = parseAnswer(payload)
    if (mine !== round || !next) return
    if (event && next.read_at_ms < event.read_at_ms) return
    event = next
    publish()
    if (next.servers.some((server) => !chats.has(server.id))) void readChats()
  }
  const offs: (() => void)[] = []
  try {
    offs.push(iii.on(HANDLER, changed))
    offs.push(
      iii.observe(
        { function_id: SERVERS_ON_CHANGED_FUNCTION_ID, args: ALL },
        `${HANDLER}::${iii.browserId}`,
      ),
    )
  } catch {
    // The client refused to observe; the list still shows.
  }
  void readChats()
  return () => {
    round += 1
    for (const off of offs) off()
    event = null
    list = null
    chats = new Map()
    publish()
  }
}

/** Follow the list for as long as somebody shows it. Returns what ends it. */
export function followServers(iii: ExtensionIii): () => void {
  followers += 1
  if (followers === 1) unfollow = follow(iii)
  let ended = false
  return () => {
    if (ended) return
    ended = true
    followers -= 1
    if (followers > 0) return
    unfollow?.()
    unfollow = null
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function runningServers(): readonly RunningServer[] | null {
  return shown
}

function documentVisible(): boolean {
  return typeof document === 'undefined' || !document.hidden
}
function subscribeVisible(listener: () => void): () => void {
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}

/** The servers a page of this browser can reach under `localhost`, sorted by
 * port, while `on` screen; null when nobody can tell. */
export function useRunningServers(
  iii: ExtensionIii,
  on: boolean,
): readonly RunningServer[] | null {
  const visible = useSyncExternalStore(subscribeVisible, documentVisible, () => true)
  const following = on && visible
  useEffect(() => (following ? followServers(iii) : undefined), [iii, following])
  const servers = useSyncExternalStore(subscribe, runningServers, runningServers)
  return on ? servers : null
}

/** Every way a url writes this machine, as `URL.hostname` has it. */
function isLoopback(hostname: string): boolean {
  const host = hostname.replace(/\.$/, '')
  return (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '0.0.0.0' ||
    /^127(\.\d+){3}$/.test(host) ||
    host === '[::1]' ||
    host === '[::]' ||
    // 127.x written as IPv6.
    /^\[::ffff:7f[\da-f]{2}:[\da-f]{1,4}\]$/.test(host)
  )
}

/** The port of an address on this machine, null for any other. */
export function localPort(url: string): number | null {
  let parsed: URL
  try {
    parsed = new URL(url)
  } catch {
    return null
  }
  const { protocol, port } = parsed
  if (protocol !== 'http:' && protocol !== 'https:') return null
  if (!isLoopback(parsed.hostname)) return null
  return port ? Number(port) : protocol === 'https:' ? 443 : 80
}

/** Test seam. */
export function resetServers(): void {
  event = null
  list = null
  chats = new Map()
  ours = null
  shown = null
  followers = 0
  round += 1
  unfollow = null
}
