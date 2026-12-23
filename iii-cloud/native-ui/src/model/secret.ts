/**
 * What says that a value is a secret, where nobody marks it as one (`/config`
 * doesn't): the name it is under, or how it looks. The words are the ones of
 * the worker's `src/veil.rs`, which hides the same from an agent: a test reads
 * both. In doubt it is hidden: a setting that isn't shown costs less than a
 * key that is.
 */

import type { JsonValue } from '@iii-dev/native-ui'

export const WORDS = {
  /** The last word of a setting about a secret, and not of the secret: `TOKEN_TTL`. */
  LAST: 'addr address alg algorithm arn at audience backend branch bucket class column cost count days dir domain driver enabled endpoint engine env expires expiry field file format header host hostname hours id ids image interval issuer label length level limit locale max method min minutes mode model name path port prefix provider queue realm ref region required rounds samesite scope scopes seconds secure size stage store strategy table tag timeout ttl type uri url user username version zone',
  /** Anywhere in a name. */
  SECRET:
    'accesskey apikey authtoken cred credential credentials creds dsn masterauth otp pass passcode passphrase passwd password passwords pat pepper pin privatekey pw pwd requirepass salt secret secretkey secrets token',
  /** What a word ends with, written as one: `mypassword`. */
  ENDS: 'password passwd secret token apikey passphrase',
  /** What a key is of. */
  KEYS: 'access account admin api app auth client deploy encryption license master private secret service shared signing storage webhook',
  /** It may be one. */
  PERHAPS: 'auth authorization cookie hook jwt key license login seed session tokens webhook',
  /** A value everybody has. */
  COMMON:
    'aes-256-gcm apple argon2 argon2id auth0 auto basic bcrypt bearer bytes cognito cookie cookies database db debug default dev development digest disabled ed25519 eddsa enabled error es256 es384 es512 facebook false file files github gitlab google hs256 hs384 hs512 include info inherit integer jwks jwt kafka keycloak lax local localhost md5 memcached memory microsoft mongodb mysql nil no none null number oauth oauth2 off oidc ok okta omit on optional pbkdf2 postgres postgresql prod production rabbitmq read redis required rs256 rs384 rs512 s3 same-origin saml scrypt session sha1 sha256 sha384 sha512 smtp sqlite stage staging str strict string test testing text trace true undefined unknown warn write yes ~',
  /** How a known kind of token begins. */
  KINDS:
    'AGE-SECRET-KEY-1 AIza AKIA ASIA GOCSPX- dckr_pat_ dop_v1_ gho_ ghp_ ghr_ ghs_ ghu_ github_pat_ glpat- hf_ npm_ pypi- rk_live_ shpat_ sk- sk_live_ sk_test_ tskey- whsec_ xapp- xoxb- xoxp-',
  /** What only a person's screen looks for: the worker hides these by other lists of its own. */
  MORE: 'bearer hmac nonce pem signature',
} as const
const set = (of: string): ReadonlySet<string> => new Set(of.split(' '))
const [LAST, SECRET, KEYS] = [set(WORDS.LAST), set(WORDS.SECRET), set(WORDS.KEYS)]
const [PERHAPS, COMMON] = [set(`${WORDS.PERHAPS} ${WORDS.MORE}`), set(WORDS.COMMON)]
const ENDS = WORDS.ENDS.split(' ')

/** `dbPassword`, `DB_PASSWORD` and `db.password` are two words. */
const wordsOf = (name: string): string[] =>
  name
    .replace(/([^\p{Lu}])(\p{Lu})/gu, '$1 $2')
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean)

/** How far a name says that what is under it is a secret. */
export function says(name: string): 'secret' | 'perhaps' | 'nothing' {
  const all = wordsOf(name)
  const last = all[all.length - 1] ?? ''
  const before = all[all.length - 2] ?? ''
  // Whoever has the address of a webhook may call it.
  if (/^(url|uri|address|endpoint)$/.test(last) ? /hook/.test(before) : /hook(url|uri)$/.test(last)) return 'secret'
  if (LAST.has(last)) return 'nothing'
  if (last === 'key' && before === 'token') return 'perhaps'
  if (all.some((w) => SECRET.has(w) || ENDS.some((e) => w.endsWith(e)))) return 'secret'
  if (/^keys?$/.test(last) && KEYS.has(before)) return 'secret'
  // `signingkey`, all in small letters.
  if (KEYS.has(/^(.+)keys?$/.exec(last)?.[1] ?? '')) return 'secret'
  if ((last === 'data' && before === 'key') || name === '_auth') return 'secret'
  return all.some((w) => PERHAPS.has(w)) ? 'perhaps' : 'nothing'
}

const KNOWN = new RegExp(`(^|[^A-Za-z0-9])(${WORDS.KINDS.split(' ').join('|')})(?=[\\w-]*\\d)[\\w-]{8,}`)
/** An address that lets somebody in, a private key, a signed token, iii cloud's own keys, and where a webhook of others listens. */
const LOOKS = [
  /:\/\/[^\s@]*:[^\s@]+@/,
  /-----BEGIN /,
  /\beyJ[\w-]{8,}/,
  /\biiia?_[\w]{20,}/,
  /:\/\/(hooks\.|\S*hooks?\/[^/\s]+\/[^/\s]+)/i,
]
const UUID = /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/i
/** Nobody writes it by hand. */
const isLong = (v: string): boolean => /^[\w+=-]{32,}$/.test(v) && /\d/.test(v) && /[a-z]/i.test(v) && !UUID.test(v)
const isRandom = (v: string): boolean =>
  v.split(/[^A-Za-z0-9]+/).some((p) => p.length >= 8 && (p.match(/\d(?=\D)|\D(?=\d)/g) ?? []).length >= 3)
/** A part of it is under the name of a secret: `?token=…`, `Password=…;`. */
const holdsOne = (v: string): boolean =>
  [...v.matchAll(/([\w.-]+)=([^\s;&,"']+)/g)].some(([, name, part]) => says(name) === 'secret' && !SWITCH.test(part))

const SWITCH = /^(true|false|on|off|yes|no|null|none|)$/i
/** A name that stands for a value kept elsewhere: `${API_KEY}`. */
const POINTER = /^\$\{[A-Za-z_][\w.:-]*\}$|^(secret|env):\/\//
const isCommon = (v: string): boolean =>
  COMMON.has(v.toLowerCase()) || /^\d{1,5}$/.test(v) || (/^[\^~<>=v ]*[\d.]+$/.test(v) && v.includes('.'))

/** Whether showing it may show a secret: by its name, or by what is inside. */
export function isHidden(name: string, value: JsonValue): boolean {
  if (typeof value === 'number') return says(name) === 'secret' && !isCommon(String(value))
  if (Array.isArray(value)) return value.some((v) => isHidden(name, v))
  // `credentials: { value }`: what is inside is under both names.
  if (value && typeof value === 'object') return Object.entries(value).some(([k, v]) => isHidden(`${name}.${k}`, v))
  if (typeof value !== 'string') return false
  const v = value.trim()
  if (SWITCH.test(v) || POINTER.test(v)) return false
  if (KNOWN.test(v) || LOOKS.some((x) => x.test(v)) || isLong(v) || holdsOne(v)) return true
  const told = says(name)
  if (told === 'secret') return true
  if (told === 'nothing' || isCommon(v)) return false
  // `jwt` is one; `session.adapter` only when it looks like one.
  const words = wordsOf(name)
  return PERHAPS.has(words[words.length - 1]) || isRandom(v)
}
