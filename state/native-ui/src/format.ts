/** Words and counts. The VM has no `Intl`; times are the host's to write. */

import { iii } from '@iii-dev/native-ui'

/** How a locale writes a number: between the thousands, before the decimals, and from how many digits it groups. */
interface Marks {
  group: string
  point: string
  from: number
}
const COMMA: Marks = { group: ',', point: '.', from: 4 }
const DOT: Marks = { group: '.', point: ',', from: 4 }
const SPACE: Marks = { group: '\u00a0', point: ',', from: 4 }
const APOSTROPHE: Marks = { group: '’', point: '.', from: 4 }
const BY_LANGUAGE: Record<string, Marks> = {}
for (const language of 'de pt es it nl da id tr el ro hr sl sr vi is ca gl eu'.split(' ')) BY_LANGUAGE[language] = DOT
for (const language of 'sv nb no nn fi cs sk ru uk hu bg lt lv et kk be'.split(' ')) BY_LANGUAGE[language] = SPACE
BY_LANGUAGE.fr = { ...SPACE, group: '\u202f' }
BY_LANGUAGE.pl = { ...SPACE, from: 5 }
const BY_LOCALE: Record<string, Marks> = {
  'de-CH': APOSTROPHE,
  'de-LI': APOSTROPHE,
  'it-CH': APOSTROPHE,
  'de-AT': SPACE,
  'pt-PT': { ...SPACE, from: 5 },
  'es-ES': { ...DOT, from: 5 },
  es: { ...DOT, from: 5 },
  'en-ZA': SPACE,
}
for (const region of 'MX US 419 PR DO GT HN NI PA SV'.split(' ')) BY_LOCALE[`es-${region}`] = COMMA

/** As CLDR has them, for the common locales; the others as English. */
export function marksOf(locale: string): Marks {
  const [language = '', region = ''] = locale.split(/[-_]/)
  return BY_LOCALE[region ? `${language}-${region.toUpperCase()}` : language] ?? BY_LANGUAGE[language] ?? COMMA
}

let known: { locale: string; marks: Marks } | null = null
/** The person's: `iii.env.locale`, read where it is followed. */
const marks = (): Marks => {
  const locale = iii.env.locale || 'en-US'
  if (known?.locale !== locale) known = { locale, marks: marksOf(locale) }
  return known.marks
}

/** `1204` → `1,204`, as the person's locale writes it (`1.204`, `1 204`). */
export function count(n: number): string {
  const { group, from } = marks()
  const text = String(n)
  return text.replace(/^-/, '').length < from ? text : text.replace(/\B(?=(\d{3})+$)/g, group)
}

/** `214 keys`, `1 key`. */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${count(n)} ${n === 1 ? one : many}`
}

/** The number as it is, with the thousands apart (`1,204.125`). */
export function exact(n: number): string {
  const text = String(Math.abs(n))
  if (!Number.isFinite(n) || text.includes('e')) return String(n)
  const [whole, rest] = text.split('.')
  return `${n < 0 ? '-' : ''}${count(Number(whole))}${rest ? `${marks().point}${rest}` : ''}`
}

/** A number for a sentence: two decimals, or two digits that count when it is too small for them (`0.0042`). */
export function decimal(n: number): string {
  if (!Number.isFinite(n) || Math.abs(n) >= 1e15) return exact(n)
  return exact(n !== 0 && Math.abs(n) < 0.1 ? Number(n.toPrecision(2)) : Math.round(n * 100) / 100)
}

/** With so many decimals, and the thousands apart: `1,204.50`. */
export function fixed(n: number, places: number): string {
  if (!Number.isFinite(n) || Math.abs(n) >= 1e15) return exact(n)
  const [whole, rest] = Math.abs(n).toFixed(places).split('.')
  const negative = n < 0 && Number(`${whole}.${rest ?? 0}`) !== 0
  return `${negative ? '-' : ''}${count(Number(whole))}${rest ? `${marks().point}${rest}` : ''}`
}

/** `a`, `a and b`, `a, b and 2 more`. */
export function listed(names: readonly string[], most = 3): string {
  if (names.length <= 1) return names[0] ?? ''
  const shown = names.length > most ? names.slice(0, most - 1) : names.slice(0, -1)
  const last = names.length > most ? `${count(names.length - shown.length)} more` : names[names.length - 1]
  return `${shown.join(', ')} and ${last}`
}

/** Never between the halves of an emoji. */
export const clip = (text: string, most: number): string =>
  text.length > most ? `${text.slice(0, most - 1).replace(/[\ud800-\udbff]$/, '')}…` : text

/** How large a value is: in bytes (`floor`: at least), or more than so many fields. */
export type Size = { bytes: number; floor?: boolean } | { fields: number }

/** `6.6 MB`, `12 KB`, `over 200 KB`, `over 3,000 fields`. */
export function sizeText(size: Size): string {
  if ('fields' in size) return `over ${plural(size.fields, 'field')}`
  const { bytes, floor } = size
  const round = floor ? Math.floor : Math.round
  const text = bytes >= 1e6 ? `${decimal(round(bytes / 1e5) / 10)} MB` : `${count(Math.max(1, round(bytes / 1e3)))} KB`
  return floor ? `over ${text}` : text
}
