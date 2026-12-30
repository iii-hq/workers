/**
 * What the words of every `browser::*` row share: reading the call loosely,
 * naming a page without its secrets, and the sentence itself.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, type CallState, callState } from '@iii-dev/console-ui/row-words'
import { isLocalHost } from '../lib/address'
import { decodeBrowserResult } from '../lib/browser'

export type Fields = Record<string, unknown>
export type RowLink = NonNullable<FunctionCallRowSummary['link']>

export const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
export const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

export interface Call {
  state: CallState
  input: Fields
  output: Fields
  /** Why a call that never succeeded did not. */
  reason?: string
}

export function readCall(message: FunctionCallMessage): Call {
  let output = fields(decodeBrowserResult(message.output))
  // A screenshot is an envelope itself, so the harness's makes it two.
  if (Array.isArray(output.content) && output.details) output = fields(output.details)
  const { error } = fields(message.output)
  return {
    state: callState(message),
    input: fields(decodeBrowserResult(message.input)),
    output,
    reason: reasonLine(text(error) ?? text(fields(error).message)),
  }
}

/** The first line of a reason; the addresses in it lose their query too. */
export function reasonLine(value: unknown): string | undefined {
  const line = text(value)?.split('\n')[0].slice(0, 1000)
  // The parser's own words quote the value, which here can be typed text.
  if (line && /\b(?:invalid (?:type|value|length)|unknown (?:variant|field))\b/.test(line)) return WRONG_VALUE
  // An address ends at a space or a quote, not at the first bracket in it.
  return line?.replace(
    /\b[a-z][a-z0-9+.-]*:\/\/[^\s"`]+?(?=[)'.,:;]*(?:[\s"`]|$))/gi,
    (url) => pageName(url) ?? 'a page',
  )
}
const WRONG_VALUE = 'The call had a value of the wrong kind'

/** Why a script ended: the name of its error. What it says about it can be
    anything the page holds. */
export function scriptReason(value: unknown): string | undefined {
  const reason = text(value)
  if (!reason) return undefined
  if (/\btim(?:ed|e) ?out\b/i.test(reason)) return 'It took too long'
  const name = /^(?:Uncaught\s+)?(?:\(in promise\)\s+)?((?:Eval|Range|Reference|Syntax|Type|URI|Aggregate)Error)\b/.exec(reason)?.[1]
  return name ? `The script failed with a ${name}` : 'The script failed'
}

/** A page by its host and path: its query and its sign-in can be secrets. */
export function pageName(value: unknown): string | undefined {
  const url = text(value)
  if (!url) return undefined
  if (/^about:/i.test(url)) return 'an empty page'
  if (/^chrome-error:/i.test(url)) return 'an error page'
  if (/^(data|blob):/i.test(url)) return 'a page without an address'
  try {
    const { host, pathname, protocol } = new URL(url)
    if (protocol === 'file:') return pathname.split('/').filter(Boolean).at(-1) ?? 'a local file'
    // `https://ghp_x` can be a sign-in whose `@` is still to come.
    if (host && !host.includes('.') && !isLocalHost(host) && !/^\w+:\/\/[^/]+\//.test(url)) return undefined
    if (host) return `${host}${pathname === '/' ? '' : pathname}`
  } catch {
    // Still being written, or never one.
  }
  // Without a scheme, only what surely is a host: `me:secret` is not.
  return /^(?:localhost|[\w-]+(?:\.[\w-]+)+)(?::\d+)?(?:\/[^?#]*)?(?=$|[?#])/i.exec(url)?.[0]
}

/** A name anybody can look up: no number, no machine of a home or an office. */
function isPublicHost(hostname: string): boolean {
  const name = hostname.toLowerCase().replace(/\.$/, '')
  return name.includes('.') && !/^[\d.]+$/.test(name) && !/\.(?:local|internal|lan|home\.arpa|localhost)$/.test(name)
}

/** Opens the page itself. Only a public one: a dev server may be gone, or on
    another machine. Not one with a sign-in, nor with a query: that can be a
    link that works once, and it would show on hover. What follows a `#` can be
    a token too, and is left out. */
export function pageLink(value: unknown): RowLink | undefined {
  const url = text(value)
  const name = pageName(url)
  if (!url || !name || !/^https?:\/\//i.test(url)) return undefined
  try {
    const { hostname, username, password, search } = new URL(url)
    if (username || password || search || !isPublicHost(hostname)) return undefined
  } catch {
    return undefined
  }
  return { text: name, to: { url: url.replace(/#.*$/s, '') } }
}

interface Told {
  /** What went wrong inside a call that succeeded; '' when it gives no reason. */
  problem?: string
  /** With `problem`: nothing came of the call at all. */
  nothing?: boolean
  /** A line under a call that did succeed. */
  note?: string
  link?: RowLink
}

export function say(call: Call, forms: ActionForms, thing: string, told: Told = {}): FunctionCallRowSummary {
  const done = call.state === 'done'
  if (done && told.problem === undefined && call.output.ok === false)
    told = { ...told, problem: reasonLine(call.output.error) ?? '', nothing: true }
  const failed = done && told.problem !== undefined
  // A denial keeps the console's own line, which names who said no.
  const over = call.state === 'failed' || call.state === 'stopped'
  const subtitle = failed ? told.problem : done ? told.note : over ? call.reason : undefined
  return {
    title: actionTitle(failed && told.nothing ? 'failed' : call.state, forms, thing),
    ...(subtitle ? { subtitle } : {}),
    ...(failed ? { failed: true } : {}),
    ...(done && !failed && told.link ? { link: told.link } : {}),
  }
}
