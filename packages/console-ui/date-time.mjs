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

function numericDate(date, order, timeZone) {
  // Keep the calendar day in the caller's zone, even around midnight.
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone, day: '2-digit', month: '2-digit', year: 'numeric',
  }).formatToParts(date)
  const { day, month, year } = Object.fromEntries(parts.map(({ type, value }) => [type, value]))
  switch (order) {
    case 'dmy-dot': return `${day}.${month}.${year}`
    case 'dmy': return `${day}/${month}/${year}`
    case 'mdy': return `${month}/${day}/${year}`
    case 'ymd': return `${year}-${month}-${day}`
  }
}

function clockTime(date, clock, options, timeZone) {
  const seconds = options.second || options.fractionalSecondDigits ||
    (options.timeStyle ? options.timeStyle !== 'short' : !options.hour && !options.minute)
  return date.toLocaleTimeString('en-US', {
    timeZone,
    hourCycle: clock === '24h' ? 'h23' : 'h12',
    hour: clock === '24h' ? '2-digit' : 'numeric',
    minute: '2-digit',
    second: seconds ? '2-digit' : undefined,
    fractionalSecondDigits: options.fractionalSecondDigits,
  })
}

/** System uses the caller's original Intl operation, including its punctuation. */
export function formatDateTime(input, options = {}, preferences = getDateTimeFormat()) {
  const value = input instanceof Date ? input : new Date(input)
  if (!Number.isFinite(value.getTime())) return ''
  const { date = {}, time = {}, locale, timeZone } = options
  const { date: order, clock } = preferences
  if (date && time && order === 'system' && clock === 'system') {
    return value.toLocaleString(locale, { ...date, ...time, timeZone })
  }
  const day = !date ? '' : order === 'system'
    ? value.toLocaleDateString(locale, { ...date, timeZone })
    : numericDate(value, order, timeZone)
  const at = !time ? '' : clock === 'system'
    ? value.toLocaleTimeString(locale, { ...time, timeZone })
    : clockTime(value, clock, time, timeZone)
  return day && at ? `${day} ${at}` : day || at
}
