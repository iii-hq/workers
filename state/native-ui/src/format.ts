/** Words and counts. The VM has no `Intl`; times are the host's to write. */

/** `1204` → `1,204`. */
export function count(n: number): string {
  return String(n).replace(/\B(?=(\d{3})+$)/g, ',')
}

/** `214 keys`, `1 key`. */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${count(n)} ${n === 1 ? one : many}`
}

/** A number for a sentence: at most two decimals, with the thousands apart (`1,204.5`). */
export function decimal(n: number): string {
  if (!Number.isFinite(n) || Math.abs(n) >= 1e15) return String(n)
  const [whole, rest] = String(Math.abs(Math.round(n * 100) / 100)).split('.')
  return `${n < 0 ? '-' : ''}${count(Number(whole))}${rest ? `.${rest}` : ''}`
}

/** `a`, `a and b`, `a, b and 2 more`. */
export function listed(names: readonly string[], most = 3): string {
  if (names.length <= 1) return names[0] ?? ''
  const shown = names.length > most ? names.slice(0, most - 1) : names.slice(0, -1)
  const last = names.length > most ? `${count(names.length - shown.length)} more` : names[names.length - 1]
  return `${shown.join(', ')} and ${last}`
}

export const clip = (text: string, most: number): string => (text.length > most ? `${text.slice(0, most - 1)}…` : text)

/** `6.6 MB`, `12 KB`. */
export function sizeText(bytes: number): string {
  return bytes >= 1e6
    ? `${decimal(Math.round(bytes / 1e5) / 10)} MB`
    : `${count(Math.max(1, Math.round(bytes / 1e3)))} KB`
}
