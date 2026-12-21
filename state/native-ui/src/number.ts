/** Numbers as a person types them. */

import { hasUnsafeNumber } from './json'

/** Languages that write 1,5 for one and a half, and the countries that do not. The VM has no `Intl` to ask. */
const COMMA = new Set(
  'af az be bg bs ca cs da de el es et eu fi fo fr gl hr hu hy id is it ka kk ky lt lv mk mn nb nl nn no pl pt ro ru sk sl sq sr sv tr uk uz vi'.split(
    ' ',
  ),
)
const POINT = /^(?:es-(?:.*-)?(?:419|CU|DO|GT|HN|MX|NI|PA|PE|PR|SV|US)|(?:de|it)-(?:.*-)?(?:CH|LI))\b/i

/** Whether a comma is the decimal point there, as the app's number fields take it. */
const writesComma = (locale: string) =>
  COMMA.has(locale.split(/[-_]/)[0].toLowerCase()) && !POINT.test(locale.replace(/_/g, '-'))

/** A number as a person of that language writes it. What could be two numbers is none. */
export function readNumber(text: string, locale: string): { value: number } | { why: string } {
  const comma = writesComma(locale)
  const found = /^([+-]?)(\d+)(?:([.,])(\d+))?(e[+-]?\d+)?$/i.exec(text)
  if (!found) return { why: 'Not a number' }
  const [, sign, whole, mark, decimals = '', power = ''] = found
  // The other mark sets the thousands apart: 1,234 may be 1234, and 1.234 too where decimals have a comma.
  if (mark && mark !== (comma ? ',' : '.')) {
    if (decimals.length === 3 && whole.length <= 3 && !/^0/.test(whole))
      return {
        why: `It can be read in two ways. Write ${sign}${whole}${decimals}${power} or ${sign}${whole}${comma ? ',' : '.'}${decimals}${power}`,
      }
    if (!comma) return { why: 'Not a number: write its decimals after a point' }
  }
  const value = Number(`${sign}${whole}.${decimals || 0}${power}`)
  if (!Number.isFinite(value)) return { why: 'Not a number' }
  return hasUnsafeNumber(value) ? { why: 'Too large to hold exactly' } : { value }
}
