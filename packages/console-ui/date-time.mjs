// Worker builds bundle their own copy of /format and /hooks. Share the
// snapshot through the page, without requiring a new import-map export.
// Let bundles that only use unrelated helpers drop both initializers.
const key = /* @__PURE__ */ Symbol.for('iii.console.dateTime')
const event = 'iii:date-time-changed'
const system = /* @__PURE__ */ Object.freeze({ date: 'system', clock: 'system' })

export function parseDateTime(value) {
  return Object.freeze({
    date: ['dmy-dot', 'dmy', 'mdy', 'ymd'].includes(value?.date) ? value.date : 'system',
    clock: ['12h', '24h'].includes(value?.clock) ? value.clock : 'system',
  })
}

export function getDateTimeFormat() {
  return typeof window === 'undefined' ? system : window[key] ?? system
}

export function publishDateTimeFormat(value) {
  const next = parseDateTime(value)
  const current = getDateTimeFormat()
  if (current.date === next.date && current.clock === next.clock) return
  window[key] = next
  window.dispatchEvent(new Event(event))
}

export function subscribeDateTimeFormat(listener) {
  window.addEventListener(event, listener)
  return () => window.removeEventListener(event, listener)
}

function orderedDate(date, order, options, timeZone) {
  // A date style asks for a whole date. Explicit fields also serve short
  // labels, so only reorder the parts the caller asked for.
  const fields = options.dateStyle || !Object.keys(options).length
    ? { day: '2-digit', month: '2-digit', year: 'numeric' }
    : options
  const named = ['short', 'long', 'narrow'].includes(fields.month)
  const parts = new Intl.DateTimeFormat('en-US', { ...fields, timeZone }).formatToParts(date)
  const { weekday, day, month, year } = Object.fromEntries(parts.map(({ type, value }) => [type, value]))
  const values = order === 'ymd' ? [year, month, day]
    : order === 'mdy' ? [month, day, year] : [day, month, year]
  const separator = named ? ' ' : order === 'ymd' ? '-' : order === 'dmy-dot' ? '.' : '/'
  const label = values.filter(Boolean).join(separator)
  return [weekday, label].filter(Boolean).join(' ')
}

// Log batches have the same precision and zone. Keep only the last formatter.
let lastClock

function clockTime(date, clock, options, timeZone) {
  const seconds = !!(options.second || options.fractionalSecondDigits ||
    (options.timeStyle ? options.timeStyle !== 'short' : !options.hour && !options.minute))
  const digits = options.fractionalSecondDigits
  if (lastClock?.clock === clock && lastClock.timeZone === timeZone &&
      lastClock.seconds === seconds && lastClock.digits === digits) {
    return lastClock.formatter.format(date)
  }
  const formatter = new Intl.DateTimeFormat('en-US', {
    timeZone,
    hourCycle: clock === '24h' ? 'h23' : 'h12',
    hour: clock === '24h' ? '2-digit' : 'numeric',
    minute: '2-digit',
    second: seconds ? '2-digit' : undefined,
    fractionalSecondDigits: digits,
  })
  lastClock = { clock, timeZone, seconds, digits, formatter }
  return formatter.format(date)
}

/** System uses the caller's original Intl operation, including its punctuation. */
export function formatDateTime(input, options = {}, preferences = getDateTimeFormat()) {
  const value = input instanceof Date ? input : new Date(input)
  if (!Number.isFinite(value.getTime())) return ''
  const { date = {}, locale, timeZone } = options
  // As with toLocaleString, a request for date fields alone has no clock.
  const time = options.time ?? (date && Object.keys(date).length ? false : {})
  const { date: order, clock } = preferences
  if (date && time && order === 'system' && clock === 'system') {
    return value.toLocaleString(locale, { ...date, ...time, timeZone })
  }
  const day = !date ? '' : order === 'system'
    ? value.toLocaleDateString(locale, { ...date, timeZone })
    : orderedDate(value, order, date, timeZone)
  const at = !time ? '' : clock === 'system'
    ? value.toLocaleTimeString(locale, { ...time, timeZone })
    : clockTime(value, clock, time, timeZone)
  return day && at ? `${day} ${at}` : day || at
}
