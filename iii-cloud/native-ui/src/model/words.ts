/** How things are said: plain, short, and never what something costs. */

import type { Deployment, Env, Level } from './api'

export const SECOND = 1000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

/** 12691 → 12,691. */
export const grouped = (n: number): string => String(Math.round(n)).replace(/\B(?=(\d{3})+(?!\d))/g, ',')

export const many = (n: number, one: string, more = `${one}s`): string => `${grouped(n)} ${n === 1 ? one : more}`

/** `40 seconds`, `16 minutes`, `1 h 2 min`, `3 days`: how long, never a time of day. */
export function lasting(ms: number): string {
  const s = Math.max(0, Math.round(ms / SECOND))
  if (s < 60) return many(s, 'second')
  const m = Math.floor(s / 60)
  if (m < 60) return many(m, 'minute')
  const h = Math.floor(m / 60)
  if (h < 48) return m % 60 && h < 10 ? `${h} h ${m % 60} min` : h === 1 ? '1 hour' : `${h} hours`
  return many(Math.floor(h / 24), 'day')
}
/** The same in little room: `16 min`, `1 h 2 min`, `3 d`. */
export function short(ms: number): string {
  const m = Math.max(0, Math.floor(ms / MINUTE))
  if (m < 60) return `${m} min`
  const h = Math.floor(m / 60)
  if (h < 48) return m % 60 && h < 10 ? `${h} h ${m % 60} min` : `${h} h`
  return `${Math.floor(h / 24)} d`
}

/** One in how many: `1 request in 11 fails`. */
export function shareText(errors: number, requests: number): string {
  if (!errors) return 'None of the requests fail'
  if (errors >= requests) return 'Every request fails'
  const n = Math.round(requests / errors)
  if (n >= 2) return `1 request in ${grouped(n)} fails`
  return `${Math.round((100 * errors) / requests)} of 100 requests fail`
}

/** `7.6%`, `0.4%`, `12%`. */
export const percent = (part: number, whole: number): string => {
  if (!whole) return '0%'
  const p = (100 * part) / whole
  return `${p > 0 && p < 10 ? Math.max(0.1, Math.round(p * 10) / 10) : Math.round(p)}%`
}

export const capital = (text: string): string => `${text.charAt(0).toUpperCase()}${text.slice(1)}`
/** `512 MiB`, `1 GiB`, `1.5 GiB`. */
export function bytes(n: number): string {
  const mib = n / 1024 / 1024
  if (mib < 1000) return `${Math.round(mib)} MiB`
  return `${Math.round((mib / 1024) * 10) / 10} GiB`
}

export const and = (names: readonly string[], most = 3): string => {
  if (names.length <= 1) return names[0] ?? ''
  const shown = names.slice(0, names.length > most ? most - 1 : most)
  const rest = names.length - shown.length
  return rest
    ? `${shown.join(', ')} and ${rest} more`
    : `${shown.slice(0, -1).join(', ')} and ${shown[shown.length - 1]}`
}

/** What a version is called in a line: its commit, or what it went back to. */
export function titleOf(d: Deployment, all: readonly Deployment[] = []): string {
  if (d.type === 'rollback') {
    const to = all.find((x) => x.id === d.rollbackOf)?.number
    return to ? `Back to #${to}` : 'Back to an earlier version'
  }
  return d.message || (d.sha ? d.sha.slice(0, 7) : 'Code sent without a commit')
}

/** Each stage of a version: its name, what it does while it runs, and where a version stopped. */
const STAGES: Record<string, readonly [name: string, doing: string, stopped: string]> = {
  validation: ['Validation', 'checking the plan', 'at the check'],
  build: ['Build', 'building', 'while building'],
  resources: ['Resources', 'making what it needs', 'while making what it needs'],
  config_secrets: ['Config and secrets', 'setting its values', 'while setting its values'],
  release: ['Release command', 'running its release command', 'at its release command'],
  workers: ['Workers', 'starting the workers', 'while starting the workers'],
  routes_tls: ['Address', 'setting up the address', 'at the address'],
}
/** A stage this app doesn't know yet keeps the name iii cloud gives it. */
export const stageName = (stage: string): string =>
  STAGES[stage]?.[0] ?? stage.charAt(0).toUpperCase() + stage.slice(1).replace(/_/g, ' ')
/** What a version is doing now. */
export function doing(d: Deployment): string {
  if (d.status === 'queued') return 'waiting its turn'
  const now = d.stages.find((s) => s.status === 'running')
  return (now && STAGES[now.name]?.[1]) ?? 'on its way'
}
/** Where a version stopped. */
export const stoppedAt = (d: Deployment): string => STAGES[d.failure?.stage ?? '']?.[2] ?? 'on the way'

/** What failed, as the biggest line of its page: `site didn’t build`. */
export function failedTitle(d: Deployment): string {
  const who = d.failure?.worker
  switch (d.failure?.stage) {
    case 'validation':
      return 'Its plan didn’t pass the check'
    case 'build':
      return `${who ?? 'The code'} didn’t build`
    case 'resources':
      return 'What it needs couldn’t be made'
    case 'config_secrets':
      return 'Its values couldn’t be set'
    case 'release':
      return 'Its release command failed'
    case 'workers':
      return `${who ?? 'A worker'} didn’t start`
    case 'routes_tls':
      return 'Its address couldn’t be set up'
    default:
      return 'It didn’t go live'
  }
}
/** iii cloud's own words about a failure, as sentences. What is paid isn't this screen's to say. */
export function reasonOf(d: Deployment): string | null {
  // What the title says already isn't said twice.
  const bare = (x: string) => x.replace(/did not/g, 'didn’t').replace(/\.$/, '')
  const said = [d.failure?.hint, d.failure?.next].filter((x): x is string => !!x && bare(x) !== failedTitle(d))
  if (!said.length) return null
  // A worker may be called `billing`: its name says nothing of what is paid.
  const unnamed = (x: string) => (d.failure?.worker ? x.split(d.failure.worker).join('') : x)
  if (OWNERS.test(d.failure?.code ?? '') || said.some((x) => speaksOfMoney(unnamed(x)))) return `${OWNER_ASKED}.`
  return said.flatMap((x) => (here(x) ? `${here(x).replace(/\.$/, '')}.` : [])).join(' ') || null
}

/** What a version waits for, as the end of a sentence: `needs one secret`. */
export function needsOf(d: Deployment): string {
  const secrets = d.asks.filter((a) => a.code === 'SECRET_MISSING' && a.name)
  if (secrets.length === 1) return `needs a value for ${secrets[0].name}`
  if (secrets.length) return `needs ${secrets.length} values`
  return 'waits for your answer'
}

export const LEVEL: Record<Level, string> = { debug: 'debug', info: 'info', warn: 'warning', error: 'error' }

/** `courier production`, as it is said in a sentence. */
export const called = (e: Pick<Env, 'project' | 'name'>): string => `${e.project} ${e.name}`

// ── What went wrong ─────────────────────────────────────────────────────────

/** An answer that is no answer: iii cloud refused, or nobody answered. */
export class Refusal extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly status = 0,
  ) {
    super(message)
  }
}

export const OWNER_ASKED = 'Ask an owner of the team'
/** Codes about what the team pays for: the reason is the owner's, not this screen's. */
const OWNERS = /BILL|INCLUDED_USE|TRIAL|PAYMENT|SUBSCRIPTION|PLAN_LIMIT|QUOTA|SPEND|BUDGET|CREDIT/
/** The same in a sentence of iii cloud's. */
const MONEY =
  /[$€£]|\b(bill|billing|billed|price|pricing|paid|pay|payment|payments|invoice|trial|upgrade|subscription|credit|credits|charge|charged|cost|costs|included use|spending)\b|\b(your|the team.s|current|free|pro|startup) plan\b/i

const CODES: Record<string, string> = {
  timeout: 'iii cloud took too long to answer',
  CLOUD_UNREACHABLE: 'iii cloud can’t be reached',
  CLOUD_UNREADABLE: 'iii cloud can’t be reached',
  NOT_CONNECTED: 'You are signed out of iii cloud',
  SIGNED_OUT: 'You are signed out of iii cloud',
  UNAUTHENTICATED: 'You are signed out of iii cloud',
  FORBIDDEN: 'Your role in the team doesn’t allow it',
  RATE_LIMITED: 'iii cloud asks to wait a little',
  CONFIRM_AGAIN: 'That took too long, or something changed meanwhile. You can ask for it again',
  function_not_found: 'The iii-cloud worker here is too old for it',
}

/** How the first version of a place comes, where nothing serves yet. */
export const firstComes = (branch: string | null): string =>
  branch ? `Push to ${branch}, and its first version goes up here.` : 'Its first version shows here when it goes up.'
const OLD = 'he iii-cloud worker on this computer is too old for it.'
export const TOO_OLD = `T${OLD}`
/** What the worker here is too old for: `They can’t be changed`. */
export const notFromHere = (what: string): string => `${what} from here: t${OLD}`

/** Whether a sentence speaks of what is paid. */
export const speaksOfMoney = (text: string): boolean => MONEY.test(text)

/** What the worker says, as a person reads it: a name in it stands without the marks of a page of code. */
export const plain = (text: string): string => text.replace(/`/g, '')

/** What a reason says without the sentences that send a person to iii cloud's own pages: these screens open none. */
const here = (message: string): string =>
  plain(message)
    .split(/(?<=[.!?])\s+/)
    .filter((sentence) => !/https?:\/\/|\bwebsite\b|\bconsole\b/i.test(sentence))
    .join(' ')

/** Why it didn't work, for a person: no code, no dot at the end, and nothing about what is paid. */
export function why(error: unknown): string {
  const e = error as { code?: unknown; message?: unknown; status?: unknown } | null
  const code = typeof e?.code === 'string' ? e.code : ''
  const message = typeof e?.message === 'string' && e.message ? e.message : String(error)
  if (OWNERS.test(code) || e?.status === 402 || speaksOfMoney(message)) return OWNER_ASKED
  const known = CODES[code]
  if (known) return known
  if (typeof e?.status === 'number' && e.status >= 500) return 'iii cloud has a problem of its own'
  return here(message).replace(/\.$/, '') || 'iii cloud gave no reason'
}

/** Why the code didn't come: `there`, where it was to go. What git itself said stays on its computer. */
export function cloneWhy(error: unknown, repository: string, there: string): string {
  const { code, message } = (error ?? {}) as { code?: unknown; message?: unknown }
  if (code !== 'CLONE_FAILED') return why(error)
  const said = String(message)
  if (/already a folder/i.test(said)) return `Something else is in ${there} already. Write another folder`
  if (/too long/i.test(said)) return 'It took longer than ten minutes, and was stopped. Nothing is left of it'
  if (/could not read/i.test(said)) {
    return `Git on that computer can’t read ${repository}. Sign it in to GitHub there: gh auth setup-git, in a terminal`
  }
  return `Git couldn’t copy ${repository}. On that computer, git clone in a terminal says why`
}

export const isMissing = (error: unknown): boolean => {
  const e = error as { code?: unknown; message?: unknown } | null
  return /function[_ ]not[_ ]found/i.test(`${e?.code} ${e?.message}`)
}
