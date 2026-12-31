/**
 * What of an answer looks as if it isn't for everybody who reads the conversation. By the names of the columns and by
 * what is in them, so it keeps things from being shown by accident: it is no protection. A column with another name, or
 * a value of another shape, is shown, and the rows are in the conversation either way.
 */

/** The names of `is_secret_key` in harness/src/judge.rs, which test/private.test.ts reads to see that they are the same. */
export const SECRET_KEYS = [
  'password',
  'token',
  'api_key',
  'apikey',
  'secret',
  'auth',
  'authorization',
  'access_key',
  'access_token',
  'refresh_token',
  'private_key',
]
const MORE_SECRETS = [
  'passwd',
  'pwd',
  'passphrase',
  'credential',
  'credentials',
  'cookie',
  'jwt',
  'otp',
  'cvv',
  'cvc',
  'card_number',
]

/** `apiKey` and `API-Key` → `api_key`. */
const snake = (name: string): string =>
  name
    .replace(/([a-z\d])([A-Z])/g, '$1_$2')
    .replace(/[^A-Za-z\d]+/g, '_')
    .toLowerCase()
const has = (name: string, words: readonly string[]): boolean => {
  const all = `_${snake(name)}_`
  return words.some((w) => all.includes(`_${w}_`))
}

/** A name of something that opens a door: `password_hash`, `apiKey`. */
export const isSecretName = (name: string): boolean => has(name, SECRET_KEYS) || has(name, MORE_SECRETS)

const SECRETS = [
  /^(sk|pk|rk|whsec)[-_][\w-]{8,}/,
  /^(gh[pousr]_|github_pat_|glpat-|xox[abeprs]-|npm_|AIza)[\w-]{10,}/,
  /^AKIA[0-9A-Z]{12,}/,
  /^eyJ[\w-]+\.[\w-]+/,
  /^\$(2[abxy]|argon2\w*|scrypt|pbkdf2[\w-]*)\$/,
  /-----BEGIN [A-Z ]*PRIVATE KEY/,
  /^[a-z][a-z\d+.-]*:\/\/[^\s/@:]*:[^\s/@]+@/i,
]
export const isSecretValue = (text: string): boolean => SECRETS.some((s) => s.test(text))

/** Of a person, by what a button calls it. The first that fits: an e-mail address is no address. */
const PERSONAL: [word: string, names: string[]][] = [
  ['email', ['email', 'emails', 'e_mail', 'mail']],
  ['phone', ['phone', 'phones', 'mobile', 'telephone', 'tel', 'whatsapp', 'fax']],
  ['IP address', ['ip', 'ip_address', 'ip_addr']],
  ['date of birth', ['birth', 'birthday', 'birthdate', 'dob']],
  ['ID number', ['ssn', 'cpf', 'passport', 'tax_id', 'national_id', 'id_number']],
  ['account number', ['iban', 'account_number', 'bank_account']],
  ['address', ['address', 'street', 'zip', 'zipcode', 'postcode', 'postal_code']],
]
const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/
const PHONE = /^(\+\d|\(\d)[\d ().-]{7,}$/

/** What a column of `values` holds of a person, in a button's words; null for nothing. */
export function personalOf(name: string, values: readonly unknown[]): string | null {
  const is = (shape: RegExp) => values.some((v) => typeof v === 'string' && shape.test(v))
  if (is(EMAIL)) return 'email'
  if (is(PHONE)) return 'phone'
  // Yes or no, and how many: `email_verified`, `emails_sent`.
  if (values.every((v) => v == null || typeof v === 'boolean' || (typeof v === 'number' && Math.abs(v) < 1_000_000)))
    return null
  return PERSONAL.find(([, names]) => has(name, names))?.[0] ?? null
}
