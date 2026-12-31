/**
 * The values and secrets of a project's environments beside each other
 * (`iii-cloud::values`): the ones that aren't the same everywhere, and the
 * ones an environment lacks for what is about to arrive. Of a secret only
 * whether it is there is ever kept: not its value, and not its length.
 */

import { type Env, list, obj, str, time } from './api'
import { clean } from './logs'
import { and } from './words'

/** `absent`: this environment's list doesn't have the name, so nobody says whether it is set. */
export type Had = 'set' | 'unset' | 'unread' | 'absent'
export interface Value {
  name: string
  had: Exclude<Had, 'absent'>
  /** What reads it can't start without it. */
  required: boolean
  variable: boolean
  /** What a variable is worth; null for a secret, always. */
  value: string | null
  /** The same as it is kept, to the letter: to compare and to change it. What is shown may be only its beginning. */
  raw: string | null
  /** What the code takes when nothing is set; null: nothing. It is written in the repository. */
  fallback: string | null
  /** The workers that read it. */
  readers: readonly string[]
  /** When it was set. */
  at: number | null
  /** An agent had it filled in, for a try: nobody gave it a value of its own yet. */
  filled: 'generate' | 'placeholder' | null
  /** The environments of its project it may be copied from. */
  copies: readonly string[]
}
export interface Values {
  environmentId: string
  values: readonly Value[]
  /** Whether this person may change them: `role`, only an owner or an admin may. */
  save: 'ok' | 'role' | 'api_key'
}

const HAD: Record<string, Value['had']> = { set: 'set', unset: 'unset' }
export function readValues(raw: unknown): Values | null {
  const o = obj(raw)
  const environmentId = str(o?.environment_id)
  if (!o || !environmentId || !Array.isArray(o.items)) return null
  return {
    environmentId,
    save: o.save === 'role' || o.save === 'api_key' ? o.save : 'ok',
    values: list(o.items).flatMap((entry) => {
      const v = obj(entry)
      const name = str(v?.name)
      // A database of iii cloud's is made by it: there is nothing to set.
      if (!v || !name || v.database === true) return []
      const variable = v.type === 'variable'
      const had = HAD[String(v.in_cloud)] ?? 'unread'
      return [
        {
          name: clean(name, 120),
          had,
          required: v.need === 'required',
          variable,
          value: variable && had === 'set' && typeof v.value === 'string' ? clean(v.value, 200) : null,
          raw: variable && had === 'set' && typeof v.value === 'string' ? v.value : null,
          fallback: v.need === 'has_default' && typeof v.default === 'string' ? clean(v.default, 200) : null,
          readers: list(v.containers).flatMap((c) => str(c) ?? []),
          at: had === 'set' ? time(v.updated_at) : null,
          filled: v.filled_by_agent === 'generate' || v.filled_by_agent === 'placeholder' ? v.filled_by_agent : null,
          copies: list(v.suggestions).flatMap((s) => {
            const from = obj(s)
            return from?.source === 'copy' ? (str(from.environment_id) ?? []) : []
          }),
        },
      ]
    }),
  }
}

export interface Cell {
  had: Had
  /** `set`, `not set`, or what a variable is worth. */
  text: string
}
/** A name that isn't the same in every environment. */
export interface Uneven {
  name: string
  variable: boolean
  cells: ReadonlyMap<string, Cell>
}

function cellOf(v: Value | undefined, variable: boolean): Cell {
  if (!v) return { had: 'absent', text: 'not asked for' }
  if (v.had === 'unread') return { had: 'unread', text: 'not read' }
  if (v.had === 'set') return { had: 'set', text: variable && v.value !== null ? v.value || 'empty' : 'set' }
  // Nobody says what a name is until it is set somewhere: as long as it may be a secret its default stays unsaid.
  if (v.fallback === null) return { had: 'unset', text: 'not set' }
  return { had: 'set', text: variable ? v.fallback || 'empty' : 'its default' }
}

/** The names that aren't the same in the environments that could be read; null: fewer than two could. */
export function unevenOf(
  envs: readonly Pick<Env, 'id'>[],
  of: (envId: string) => Values | null | undefined,
): { odd: readonly Uneven[]; same: number } | null {
  const read = envs.flatMap((e) => {
    const v = of(e.id)
    return v?.values.some((x) => x.had !== 'unread') || v?.values.length === 0
      ? [{ id: e.id, by: new Map(v.values.map((x) => [x.name, x])) }]
      : []
  })
  if (read.length < 2) return null
  const names = [...new Set(read.flatMap((r) => [...r.by.keys()]))]
  const odd: Uneven[] = []
  for (const name of names) {
    const variable = read.some((r) => r.by.get(name)?.variable)
    const cells = new Map(read.map((r) => [r.id, cellOf(r.by.get(name), variable)]))
    if (new Set([...cells.values()].map((c) => `${c.had} ${c.text}`)).size > 1) odd.push({ name, variable, cells })
  }
  const lacking = (u: Uneven) => Number([...u.cells.values()].some((c) => c.had === 'unset'))
  return {
    odd: odd.sort(
      (a, b) =>
        lacking(b) - lacking(a) ||
        Number(a.variable) - Number(b.variable) ||
        (a.name < b.name ? -1 : Number(a.name > b.name)),
    ),
    same: names.length - odd.length,
  }
}

/** What arrives with the commits that wait needs a value where they go, and there is none. */
export function lackingFor(
  from: Values | null | undefined,
  to: Values | null | undefined,
): { name: string; known: boolean }[] {
  if (!from || !to) return []
  const there = new Map(to.values.map((v) => [v.name, v]))
  const lacking = to.values.filter((v) => v.required && v.had === 'unset').map((v) => ({ name: v.name, known: true }))
  // It isn't asked for there yet: it will be, with what comes.
  const coming = from.values
    .filter((v) => v.required && !there.has(v.name))
    .map((v) => ({ name: v.name, known: false }))
  return [...lacking, ...coming].sort((a, b) => (a.name < b.name ? -1 : 1))
}

/** A row in words, where there is no room for columns: `production not set, staging and dev set`. */
export function inWords(u: Uneven, envs: readonly Pick<Env, 'id' | 'name'>[]): string {
  const by = new Map<string, string[]>()
  for (const e of envs) {
    const cell = u.cells.get(e.id)
    if (cell) by.set(cell.text, [...(by.get(cell.text) ?? []), e.name])
  }
  return [...by].map(([text, names]) => `${and(names)} ${text}`).join(', ')
}

// ── What can be made at random ──────────────────────────────────────────────

const words = (text: string): ReadonlySet<string> => new Set(text.split(' '))
/** What a project signs or locks with by itself. */
const ITS_OWN = words('SIGNING SESSION ENCRYPTION JWT COOKIE HMAC SALT')
/** What somebody else gives, one half of a pair, or an address. */
const GIVEN = words('API APIKEY TOKEN WEBHOOK CLIENT DSN URL URI PUBLIC PRIVATE')
/** They give their keys themselves, whatever they call them. */
const SERVICES = words(
  'ADYEN ALGOLIA ANTHROPIC APPLE AUTH0 AWS AZURE BRAINTREE CLERK CLOUDFLARE DATADOG DISCORD DROPBOX FACEBOOK FIREBASE GCP GITHUB GITLAB GOOGLE HUBSPOT INNGEST INTERCOM KNOCK LINEAR LINKEDIN MAILCHIMP MAILGUN MAPBOX META MICROSOFT MIXPANEL MONGODB NEON NETLIFY NOTION OKTA OPENAI PADDLE PAYPAL PLAID POSTHOG POSTMARK PUSHER RESEND SEGMENT SENDGRID SENTRY SHOPIFY SLACK SQUARE STRIPE SUPABASE SVIX TELEGRAM TWILIO TWITCH TWITTER UPSTASH VERCEL WHATSAPP WORKOS ZENDESK ZOOM',
)
/** What is a value by itself, and not a length of time or a name. */
const WORTH = words('KEY SECRET SALT HMAC JWT PASSWORD')
/**
 * Whether any long random text works for a name. In somebody else's place it
 * would be taken and deployed, and fail later with nobody knowing why: in
 * doubt it doesn't.
 */
export function anyTextWorks(name: string): boolean {
  const all = name.toUpperCase().split(/[^A-Z0-9]+/)
  const some = (of: ReadonlySet<string>) => all.some((w) => of.has(w))
  return some(ITS_OWN) && !some(GIVEN) && !some(SERVICES) && WORTH.has(all[all.length - 1])
}
