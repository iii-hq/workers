/**
 * Time runs to the right in every chart and timeline, whatever way the
 * language is read: that is the catalogue's rule. A Row doesn't: from right
 * to left its first child stands at the right. So what a page lays over a
 * chart, or right under it, is put in the order of the time with `along`, and
 * a mark stays over its own bar.
 *
 * The host doesn't tell the script which way it lays out. It follows from
 * two things it does tell: Android turns its rows with the language of the
 * device, and the other apps are in English only and never turn them.
 */

import { iii } from '@iii-dev/native-ui'

const LEFTWARD = /^(ar|arc|ckb|dv|fa|he|iw|ji|ks|nqo|pnb|prs|ps|sd|syr|ug|ur|uz-arab|yi|[a-z]{2,3}-(arab|hebr))(-|$)/i
/** Whether an app on this device lays its rows from right to left. */
export const isMirrored = (platform: string, locale: string): boolean =>
  platform === 'android' && LEFTWARD.test(locale) && !/-latn(-|$)/i.test(locale)

const mirrored = (): boolean => isMirrored(iii.env.platform, iii.env.locale)

/** The children of a Row in the order of the time, the oldest at the left. */
export const along = <T>(items: readonly T[]): T[] => (mirrored() ? [...items].reverse() : [...items])
/** The side of a column that is the left one. */
export const left = (): 'start' | 'end' => (mirrored() ? 'end' : 'start')
export const right = (): 'start' | 'end' => (mirrored() ? 'start' : 'end')
