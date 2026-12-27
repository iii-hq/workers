import type { ExtensionIii, FunctionCallMessage } from '@iii-dev/console-ui'
import type { Api } from './api'
import type { Server } from './types'

/** `CallFailure::LoginRequired` in ../../src/translate.rs; a test holds the two to the same words. */
export const SIGN_IN_REQUIRED = 'sign-in required, an operator must sign in on the MCP client page'

/** The server a function belongs to: `mcp::<server>::…`. */
export const serverOf = (functionId: string): string | null => /^mcp::([^:]+)::/.exec(functionId)?.[1] ?? null

/** The server whose sign-in this call failed for, or null when it failed for something else, or didn't. */
export function neededSignIn(message: Pick<FunctionCallMessage, 'functionId' | 'output' | 'running'>): string | null {
  if (message.running) return null
  const error = (message.output as { error?: unknown } | null | undefined)?.error
  const text = typeof error === 'string' ? error : (error as { message?: unknown } | null | undefined)?.message
  return typeof text === 'string' && text.includes(SIGN_IN_REQUIRED) ? serverOf(message.functionId) : null
}

type Call = Pick<FunctionCallMessage, 'id' | 'createdAt'> & {
  server: string
  /** The chat it stands in, or '' outside of one, as in Traces. */
  chat: string
}

export interface SignIns {
  servers: readonly Server[]
  /** Servers that wanted a sign-in since this script started. */
  asked: ReadonlySet<string>
  /** Calls on screen that leave the sign-in to another call of their chat. */
  waiting: ReadonlySet<string>
  /** By server, the call whose sign-in is under way. */
  underWay: ReadonlyMap<string, string>
}

export type SignInStore = ReturnType<typeof createSignInStore>

const HANDLER = 'iii::mcp-client-ui::sign-ins'

/** What the notices in all chats of this page read, kept once: the servers, read again when one of them changes
 * state or its sign-in moves. The last good read stays when one fails. */
export function createSignInStore(iii: ExtensionIii, api: Pick<Api, 'listServers'>) {
  let now: SignIns = { servers: [], asked: new Set(), waiting: new Set(), underWay: new Map() }
  const listeners = new Set<() => void>()
  /** Once for each place a call is drawn: a chat can be open in two panes. */
  const calls = new Set<Call>()
  /** By server, the call somebody pressed Sign in on: it keeps the offer, and with it the link. */
  const held = new Map<string, string>()
  let ends: ReturnType<typeof setTimeout> | undefined

  /** In each chat the latest call that failed for a server offers the sign-in, or the held one. */
  const set = (next: Partial<SignIns>) => {
    const servers = next.servers ?? now.servers
    const underWay = new Map<string, string>()
    const ids = new Set([...calls].map(({ id }) => id))
    let nextEnd = Number.POSITIVE_INFINITY
    for (const [name, id] of held) {
      const server = servers.find((each) => each.name === name)
      if (!ids.has(id) || server?.state !== 'needs_login') held.delete(name)
      // The worker says nothing when a sign-in runs out of time.
      else if (server.login?.pending && server.login.expires_at > Date.now()) {
        underWay.set(name, id)
        nextEnd = Math.min(nextEnd, server.login.expires_at)
      }
    }
    clearTimeout(ends)
    if (nextEnd < Number.POSITIVE_INFINITY) ends = setTimeout(() => set({}), nextEnd - Date.now())
    const offers = new Map<string, Call>()
    for (const call of calls) {
      const place = JSON.stringify([call.chat || call.id, call.server])
      const before = offers.get(place)
      const holds = held.get(call.server)
      if (!before || call.id === holds || (before.id !== holds && before.createdAt <= call.createdAt))
        offers.set(place, call)
    }
    const offering = new Set([...offers.values()].map(({ id }) => id))
    const waiting = new Set([...ids].filter((id) => !offering.has(id)))
    now = { ...now, ...next, waiting, underWay }
    for (const listener of [...listeners]) listener()
  }

  // Each read stands alone: one that hangs after an outage must not hold up the next.
  let asks = 0
  let applied = 0
  const read = async () => {
    const mine = ++asks
    try {
      const { servers } = await api.listServers()
      const asked = new Set(now.asked)
      for (const server of servers) if (server.state === 'needs_login') asked.add(server.name)
      if (mine < applied) return
      applied = mine
      set({ servers, asked })
    } catch {
      // The worker is away or the read was lost: what stands stays.
    }
  }

  const offs = [
    iii.on(HANDLER, (event) => {
      const kind = (event as { kind?: unknown } | null)?.kind
      if (kind !== 'stderr' && kind !== 'process' && kind !== 'tools') void read()
    }),
    iii.observe('mcp-client::on-servers-changed', `${HANDLER}::${iii.browserId}`),
    // Says `connected` at once, and again after an outage that swallowed events.
    iii.addConnectionStateListener((state) => {
      if (state === 'connected') void read()
    }),
  ]

  return {
    get: () => now,
    subscribe: (listener: () => void) => {
      listeners.add(listener)
      return () => void listeners.delete(listener)
    },
    /** A notice for `call` is on screen, until the returned function is called. */
    show: (call: Call) => {
      const here = { ...call }
      calls.add(here)
      set({})
      return () => {
        calls.delete(here)
        set({})
      }
    },
    /** Somebody signs in under this call. */
    hold: (server: string, id: string) => {
      held.set(server, id)
      set({})
    },
    dispose: () => {
      clearTimeout(ends)
      for (const off of offs) off()
      listeners.clear()
    },
  }
}

export type SignInNotice = { kind: 'needed'; server: Server } | { kind: 'over'; text: string }

/** What the chat says about it now: the call stays failed, but the server may have moved on since. */
export function signInNotice(name: string, id: string, now: SignIns): SignInNotice {
  const { underWay } = now
  const over = (text: string): SignInNotice => ({ kind: 'over', text })
  const server = now.servers.find((each) => each.name === name)
  if (!server) return over(`${name} is no longer configured.`)
  switch (server.state) {
    case 'needs_login':
      if (server.manual === false) return over(`${name} needs a sign-in. The worker that set it up has to sign it in.`)
      if (underWay.has(name) && underWay.get(name) !== id)
        return over(`${name} needs a sign-in. One is under way under another call.`)
      if (now.waiting.has(id)) return over(`${name} needs a sign-in. Another call in this chat offers one.`)
      return { kind: 'needed', server }
    case 'ready':
      return over(`${name} is signed in again. This call wasn't repeated.`)
    case 'disabled':
      return over(`${name} is turned off. Turn it on again on the MCP client page.`)
    case 'connecting':
      return over(`Connecting to ${name}…`)
    default:
      return over(`${name} has another problem now. The MCP client page says which.`)
  }
}
