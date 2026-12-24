/** Times and dates as the person chose to read them (the console's settings), else in the page's own words. */

import { formatDateTime } from '@iii-dev/console-ui/format'

/** "14:02". */
export const hhmm = (at: number): string => formatDateTime(at, { date: false, time: { hour: '2-digit', minute: '2-digit', hour12: false }, locale: 'en-GB' })

/** "Dec 12", and "Dec 12, 2025" with the year. */
export const monthDay = (at: number, year = false): string => formatDateTime(at, { date: { month: 'short', day: 'numeric', ...(year ? { year: 'numeric' as const } : {}) }, time: false, locale: 'en-US' })
