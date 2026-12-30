import {
  defaultEngineName,
  mixedContentError,
  parseEngineAddress,
  type SavedEngine,
} from './engines'

/** What the "Edit engine" form holds. */
export interface EngineEdit {
  address: string
  /** Typed now. Empty: the saved one stays, as far as it may. */
  token: string
  /** The saved token is to go. */
  dropToken: boolean
  namespace: string
}

/** An address without its `?token=`, which belongs in the token's field. */
export function splitToken(url: string): { url: string; token?: string } {
  const parsed = new URL(url)
  const token = parsed.searchParams.get('token')
  if (token === null) return { url }
  parsed.searchParams.delete('token')
  const bare = parsed.pathname === '/' && !parsed.search
  return {
    url: bare ? parsed.href.replace(/\/$/, '') : parsed.href,
    ...(token ? { token } : {}),
  }
}

/** The engine saved under this address, whatever token stands in it. */
export function engineAt(
  url: string,
  list: readonly SavedEngine[],
): SavedEngine | undefined {
  return list.find((e) => splitToken(e.url).url === url)
}

export function alreadyListed(engine: SavedEngine): string {
  return engine.off
    ? `This engine is already in the list as ${engine.name}, switched off.`
    : `This engine is already in the list as ${engine.name}.`
}

/** Whether another tab changed what the form was opened on. */
export function editedElsewhere(
  opened: SavedEngine,
  now: SavedEngine,
): boolean {
  return (
    opened.url !== now.url ||
    opened.token !== now.token ||
    opened.namespace !== now.namespace
  )
}

/** Scheme, host and port of an address; `null` for one that can't be read. */
export function serverOf(address: string): string | null {
  const parsed = parseEngineAddress(address)
  if (!parsed.ok) return null
  const url = new URL(parsed.url)
  return `${url.protocol}//${url.host}`
}

/** The token saved with an engine, in its field or in its address. */
export function savedToken(engine: SavedEngine): string | undefined {
  return engine.token ?? splitToken(engine.url).token
}

/** The form as it opens. The saved token is not in it. */
export function engineEdit(engine: SavedEngine): EngineEdit {
  return {
    address: splitToken(engine.url).url,
    token: '',
    dropToken: false,
    namespace: engine.namespace ?? '',
  }
}

/** Whether the saved token can stay with what is in the address field. */
export function keepsToken(engine: SavedEngine, address: string): boolean {
  return (
    savedToken(engine) !== undefined &&
    serverOf(address) === serverOf(engine.url)
  )
}

/**
 * `engine` with the form's address, token and namespace, or why it can't be
 * saved. Its id stays, and with it everything this browser keeps for it.
 *
 * A token is only ever for the server it was entered for: another scheme,
 * host or port starts without one.
 */
export function editedEngine(
  engine: SavedEngine,
  edit: EngineEdit,
  others: readonly SavedEngine[],
): SavedEngine | string {
  const parsed = parseEngineAddress(edit.address)
  if (!parsed.ok) return parsed.error
  const insecure = mixedContentError(parsed.url)
  if (insecure) return insecure
  const { url, token: pasted } = splitToken(parsed.url)
  const taken = engineAt(
    url,
    others.filter((e) => e.id !== engine.id),
  )
  if (taken) return alreadyListed(taken)
  const kept =
    keepsToken(engine, url) && !edit.dropToken ? savedToken(engine) : undefined
  const token = edit.token.trim() || pasted || kept
  const namespace = edit.namespace.trim()
  const { token: _t, namespace: _n, trusted, given, ...rest } = engine
  // Trust and its own name belong to the server, like the token.
  const same = serverOf(url) === serverOf(engine.url)
  return {
    ...rest,
    ...(same && trusted ? { trusted } : {}),
    ...(same && given ? { given } : {}),
    // A name made from the address follows it.
    name:
      engine.name === defaultEngineName(engine.url)
        ? defaultEngineName(url)
        : engine.name,
    url,
    ...(token ? { token } : {}),
    ...(namespace ? { namespace } : {}),
  }
}
