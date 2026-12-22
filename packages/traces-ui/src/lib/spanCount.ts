/**
 * "4 spans", "1 span", "3 of 15 spans" — the span count the detail
 * toolbars show. One place, so a single span never reads "1 spans".
 */

const plural = new Intl.PluralRules('en')
const number = new Intl.NumberFormat('en')

function noun(n: number): string {
  return plural.select(n) === 'one' ? 'span' : 'spans'
}

/** `shown` below `total` (a filter hides some) reads "3 of 15 spans". */
export function formatSpanCount(total: number, shown = total): string {
  if (shown < total) {
    return `${number.format(shown)} of ${number.format(total)} ${noun(total)}`
  }
  return `${number.format(total)} ${noun(total)}`
}
