// After T3 Code's `format.ts`: see NOTICE.

/** The story is in English, and so are its dates and numbers. */
export const useLocale = () => 'en-US'

export const count = (n: number, locale: string) => n.toLocaleString(locale)

export const percent = (share: number, locale: string) =>
  share.toLocaleString(locale, { style: 'percent', maximumFractionDigits: 0 })

/** "8 hours" */
export const unit = (n: number, name: 'minute' | 'hour' | 'day' | 'week' | 'month', locale: string) =>
  n.toLocaleString(locale, { style: 'unit', unit: name, unitDisplay: 'long' })

export const dollars = (usd: number, locale: string) =>
  Math.round(usd).toLocaleString(locale, {
    style: 'currency',
    currency: 'USD',
    maximumFractionDigits: 0,
  })

const date = (day: string | number, locale: string, options: Intl.DateTimeFormatOptions) =>
  new Intl.DateTimeFormat(locale, { ...options, timeZone: 'UTC' }).format(
    typeof day === 'string' ? Date.parse(day) : day,
  )

export const longDay = (day: string, locale: string) => date(day, locale, { month: 'long', day: 'numeric' })
/** "December 14 – 19" */
export const longDays = (first: string, last: string, locale: string) =>
  new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric', timeZone: 'UTC' }).formatRange(
    Date.parse(first),
    Date.parse(last),
  )
export const shortDay = (day: string | number, locale: string) => date(day, locale, { month: 'short', day: 'numeric' })
export const shortMonth = (day: string, locale: string) => date(day, locale, { month: 'short' })
export const longMonth = (day: string, locale: string) => date(day, locale, { month: 'long' })

/** "Opus 5.5" is "Opus" and "GPT-6.1 Sol" is "Sol", as people say them. */
export function nickname(name: string): string {
  const words = name.split(' ').filter((word) => !/\d/u.test(word))
  return words.at(-1) ?? name
}
