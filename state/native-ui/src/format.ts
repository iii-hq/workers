/** Words and counts. The VM has no `Intl`; times are the host's to write. */

/** `1204` → `1,204`. */
export function count(n: number): string {
  return String(n).replace(/\B(?=(\d{3})+$)/g, ',')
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
  return `${n < 0 ? '-' : ''}${count(Number(whole))}${rest ? `.${rest}` : ''}`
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
  return `${negative ? '-' : ''}${count(Number(whole))}${rest ? `.${rest}` : ''}`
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
