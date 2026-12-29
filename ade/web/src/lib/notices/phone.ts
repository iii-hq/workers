/**
 * Notices on the phone: once for all devices, so they are among the harness's
 * chat settings (`notices`). The phone itself is a function some worker
 * offers; until one does, nothing here speaks of a phone.
 */

export const PHONE_LABELS = {
  off: 'Off',
  'needs-you': 'When a chat needs me',
  all: 'Everything',
}
export type PhoneChoice = keyof typeof PHONE_LABELS

export interface QuietHours {
  /** Times of day, `HH:MM`, in `time_zone`. */
  from: string
  to: string
  time_zone: string
}

export interface PhoneNotices {
  phone: PhoneChoice
  quiet_hours: QuietHours | null
}

const TIME = /^([01]\d|2[0-3]):[0-5]\d$/

const record = (value: unknown): Record<string, unknown> =>
  value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {}

export const isTimeOfDay = (value: unknown): value is string =>
  typeof value === 'string' && TIME.test(value)

export const rawNotices = (settings: unknown): Record<string, unknown> =>
  record(record(settings).notices)

/** `null` where there is no way to a phone. */
export function parsePhoneNotices(settings: unknown): PhoneNotices | null {
  const { phone, quiet_hours, phone_available } = rawNotices(settings)
  if ((phone_available ?? record(settings).phone_available) !== true)
    return null
  const { from, to, time_zone } = record(quiet_hours)
  return {
    phone: phone === 'needs-you' || phone === 'all' ? phone : 'off',
    quiet_hours:
      isTimeOfDay(from) && isTimeOfDay(to)
        ? {
            from,
            to,
            time_zone: typeof time_zone === 'string' ? time_zone : timeZone(),
          }
        : null,
  }
}

export const timeZone = (): string =>
  Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
