import {
  connectedEngineIsGone,
  connectedSavedEngine,
  engineKind,
  getHomeEngineAddress,
  savedEngineKind,
} from './engines'

/**
 * The machine an engine's files are on, as `ssh` on this computer reaches
 * it. Kept in this browser, because the name depends on the computer you sit
 * at, and per engine (the key is not in `SHARED_STORAGE_KEYS`).
 */
export interface SshHost {
  host: string
  user?: string
  port?: number
}

const KEY = 'iii-editor-ssh-host'

/* What ssh and its config file take as a name, and nothing a URL or a
 * command line reads as more: no slash, no percent sign, no leading dash. */
const HOST = /^[A-Za-z0-9_][A-Za-z0-9._+-]{0,252}$/
const USER = /^[A-Za-z0-9_][A-Za-z0-9._+-]{0,63}$/

/** `host`, `user@host` or `user@host:port`; null for anything else. */
export function parseSshHost(text: string): SshHost | null {
  const parts = /^(?:([^@]*)@)?([^@:]*)(?::(\d{1,5}))?$/.exec(text.trim())
  if (!parts) return null
  const [, user, host, portText] = parts
  if (!HOST.test(host)) return null
  if (user !== undefined && !USER.test(user)) return null
  const port = portText === undefined ? undefined : Number(portText)
  if (port !== undefined && (port < 1 || port > 65535)) return null
  return {
    host,
    ...(user === undefined ? {} : { user }),
    ...(port === undefined ? {} : { port }),
  }
}

/** Whether `text` is an IPv6 address: `parseSshHost` refuses those, and the
 * person should hear why. */
export function isIpv6(text: string): boolean {
  return /^(?:[^@]*@)?(?:\[|[\da-f]*:[\da-f]*:)/i.test(text.trim())
}

export function sshHostText({ host, user, port }: SshHost): string {
  return `${user === undefined ? '' : `${user}@`}${host}${port === undefined ? '' : `:${port}`}`
}

/** An engine has an answer of its own by its address: the ADE worker behind
 * this page can be started against another one, also behind a tunnel. */
function storageKey(): string {
  return `${KEY}:${new URL(engineAddress().at).host}`
}

/** Null: the files are on this computer. Undefined: nobody has said yet. */
export function loadSshHost(): SshHost | null | undefined {
  try {
    const stored = localStorage.getItem(storageKey())
    if (stored === null) return undefined
    return stored === '' ? null : (parseSshHost(stored) ?? undefined)
  } catch {
    return undefined
  }
}

export function saveSshHost(host: SshHost | null): void {
  try {
    localStorage.setItem(storageKey(), host ? sshHostText(host) : '')
  } catch {
    // Storage is blocked or full: it is asked again next time.
  }
}

function engineAddress() {
  const saved = connectedSavedEngine()
  if (saved) {
    return { url: saved.url, kind: savedEngineKind(saved), at: saved.url }
  }
  const reported = getHomeEngineAddress()
  // A loopback address is the ADE worker's own machine, which is the one
  // this page came from.
  const url =
    reported && engineKind(reported) !== 'local'
      ? reported
      : window.location.href
  return { url, kind: engineKind(url), at: reported ?? url }
}

/** The engine's address names another machine, so its files are likely there.
 * One that was removed in another tab may have been a tunnel: ask. */
export function filesAreElsewhere(): boolean {
  return engineAddress().kind !== 'local' || connectedEngineIsGone()
}

/** The engine's own address as a first guess, for a person to confirm. A
 * cloud computer's address is no SSH host. */
export function suggestedSshHost(): string | null {
  const { url, kind } = engineAddress()
  if (kind !== 'remote') return null
  const { hostname } = new URL(url)
  return parseSshHost(hostname) ? hostname : null
}
