/**
 * The one line a person types: "weekdays at 9, summarise open PRs". It is
 * read whole or not at all. A line with a word this does not know says which
 * and changes nothing: a schedule that runs at a time nobody meant is worse
 * than one that has to be typed again.
 */

import { expressionOf, type Form, weekdayField } from './sentence'
import { type Clock, DAY, fields, HOUR, instant, MINUTE, parts, SECOND, two, WEEKDAY_NAMES, wall } from './time'

export interface Understood {
  form: Form
  /** The timezone it names, when it names one. */
  timezone?: string
  /** What it should do, as it was typed. */
  task?: string
}
export type Said = Understood | { why: string }

interface Token {
  /** Lower case, with no accents and no dots at its end. */
  text: string
  from: number
  to: number
}

/** Words and what they stand for: only these, not what every object has (`constructor`). */
const table = <T>(words: Record<string, T> = {}): Record<string, T> => Object.assign(Object.create(null), words)

/** The accents of city names and of the languages people mix in. Not `normalize`: a VM built without the Unicode tables has none. */
const ACCENTS = table<string>()
for (const [to, of] of ['aáàâãäå', 'cçč', 'eéèêë', 'iíìîï', 'nñ', 'oóòôõöø', 'sš', 'uúùûü', 'yý', 'zž'].map(
  (w) => [w[0], w.slice(1)] as const,
)) {
  for (const c of of) ACCENTS[c] = to
}
const plain = (s: string) => s.toLowerCase().replace(/[\u0080-\uffff]/g, (c) => ACCENTS[c] ?? c)

function tokensOf(line: string): Token[] {
  const out: Token[] = []
  for (const m of line.matchAll(/[,;]|[^\s,;]+/g)) {
    let text = plain(m[0]).replace(/’/g, "'")
    if (/^[ap]\.m\.?$/.test(text)) text = text.replace(/\./g, '')
    const at = m.index ?? 0
    out.push({ text: text.length > 1 ? text.replace(/[.!:]+$/, '') : text, from: at, to: at + m[0].length })
  }
  return out
}

const NUMBERS = table({
  one: 1,
  two: 2,
  three: 3,
  four: 4,
  five: 5,
  six: 6,
  seven: 7,
  eight: 8,
  nine: 9,
  ten: 10,
  eleven: 11,
  twelve: 12,
  fifteen: 15,
  twenty: 20,
  thirty: 30,
})
const UNITS = table<number>()
for (const [ms, names] of [
  [SECOND, 's sec secs second seconds'],
  [MINUTE, 'm min mins minute minutes'],
  [HOUR, 'h hr hrs hour hours'],
] as const) {
  for (const name of names.split(' ')) UNITS[name] = ms
}

const DAYS = table<number>()
for (const [i, names] of [
  'mon monday',
  'tue tues tuesday',
  'wed weds wednesday',
  'thu thur thurs thursday',
  'fri friday',
  'sat saturday',
  'sun sunday',
].entries()) {
  for (const name of names.split(' ')) DAYS[name] = i
}
const PLURAL_DAYS = table(Object.fromEntries(WEEKDAY_NAMES.map((d, i) => [`${d.toLowerCase()}s`, i])))
const MONTH = table<number>()
for (const [i, names] of [
  'jan january',
  'feb february',
  'mar march',
  'apr april',
  'may',
  'jun june',
  'jul july',
  'aug august',
  'sep sept september',
  'oct october',
  'nov november',
  'dec december',
].entries()) {
  for (const name of names.split(' ')) MONTH[name] = i + 1
}

/** What narrows or bends a schedule: an expression in this app's sentence can't say any of it. */
const BENDS = new Set(
  'except until till unless but from between starting beginning for not never during before after while if when only twice every each at on in ending without excluding'.split(
    ' ',
  ),
)
/**
 * In what comes before the time, with no comma to part them, these are about
 * time too. Not `daily` or `Monday`: they name reports.
 */
const ABOUT_TIME = new Set(
  'every each except until unless never not once twice before after between weekday weekdays weekend weekends today tomorrow utc am pm'.split(
    ' ',
  ),
)
const isAboutTime = (word: string) => ABOUT_TIME.has(word) || word in PLURAL_DAYS || /^\d{1,2}[:.h]\d{2}/.test(word)

const EXAMPLE = 'Try “weekdays at 9, summarise open PRs”'

/** `9am`, `17`, `09:00`, `5pm` as `HH:MM`: one word, a bare number counting. */
function clockTime(word: string): string | null {
  const m = /^(\d{1,2})(?:[:.h](\d{2}))?(am|pm)?$/.exec(word)
  if (!m) return null
  let hour = Number(m[1])
  const minute = Number(m[2] ?? 0)
  if (m[3] && (hour < 1 || hour > 12)) return null
  if (m[3]) hour = (hour % 12) + (m[3] === 'pm' ? 12 : 0)
  return hour > 23 || minute > 59 ? null : `${two(hour)}:${two(minute)}`
}
const MONTHLY = 'A day of the month does not fit this sentence. Choose Expression and write it, like 0 0 9 1 * *'

interface Read<T> {
  value: T
  next: number
}

class Reader {
  constructor(
    readonly line: string,
    readonly tokens: Token[],
    readonly clock: Clock,
    readonly now: number,
    readonly zones: readonly string[],
  ) {}

  word(i: number): string {
    return this.tokens[i]?.text ?? ''
  }

  raw(from: number, to = this.tokens.length): string {
    if (from >= to) return ''
    return this.line.slice(this.tokens[from].from, this.tokens[to - 1].to)
  }

  number(i: number): number | null {
    const w = this.word(i)
    return /^\d+$/.test(w) ? Number(w) : (NUMBERS[w] ?? null)
  }

  /**
   * A stretch of the day: `from 8 to 18`, `between 9 and 17`, `9am–5pm`,
   * `9-17`, after a comma too.
   */
  stretch(i: number): Read<[string, string]> | null {
    let at = this.word(i) === ',' ? i + 1 : i
    const lead = /^(from|between)$/.test(this.word(at))
    if (lead) at++
    const halves = /^(\d[^–-]*)[–-](\d[^–-]*)$/.exec(this.word(at))
    if (halves) {
      const [from, to] = [clockTime(halves[1]), clockTime(halves[2])]
      return from && to ? { value: [from, to], next: at + 1 } : null
    }
    const from = this.time(at, true)
    if (!from) return null
    const join = this.word(from.next)
    if (!(lead ? /^(to|and|till|until|through|-|–)$/ : /^(to|till|until|through|-|–)$/).test(join)) return null
    const to = this.time(from.next + 1, true)
    return to ? { value: [from.value, to.value], next: to.next } : null
  }

  /** Every `every` ms within `stretch` of the days `days`. */
  within(
    every: number,
    stretch: [string, string],
    days: readonly number[],
    next: number,
  ): Read<Form> | { why: string } {
    const [a, b] = stretch.map((t) => {
      const [h, m] = t.split(':').map(Number)
      return h * 60 + m
    })
    if (b < a)
      return { why: `From ${stretch[0]} to ${stretch[1]} crosses midnight: make a schedule for each side of it` }
    if (every % HOUR === 0) {
      const times: string[] = []
      for (let t = a; t <= b; t += every / MINUTE) times.push(`${two(Math.floor(t / 60))}:${two(t % 60)}`)
      return { value: { kind: 'days', days, times }, next }
    }
    if (every % MINUTE !== 0) return { why: 'A stretch of the day goes by the minute or by the hour' }
    const n = every / MINUTE
    if (60 % n !== 0) return { why: `Every ${n} minutes does not come out even in an hour` }
    if (a % 60 || b % 60 || a === b) {
      return { why: `Every ${n} minutes runs within whole hours: say it like “from 9 to 17”` }
    }
    const [first, last] = [a / 60, b / 60 - 1]
    const hours = first === last ? `${first}` : `${first}-${last}`
    return {
      value: { kind: 'expression', expression: `0 ${n === 1 ? '*' : `*/${n}`} ${hours} * * ${weekdayField(days)}` },
      next,
    }
  }

  /** `every 2 hours from 8 to 18`, then its days, if a stretch follows the interval at `next`. */
  intervalWithin(every: number, next: number, before: readonly number[] | null): Read<Form> | { why: string } | null {
    const stretch = this.stretch(next)
    if (!stretch) return null
    let at = stretch.next
    let days = before
    if (!days) {
      const after = this.days(this.word(at) === ',' ? at + 1 : at)
      if (after?.one !== undefined) {
        const name = WEEKDAY_NAMES[after.one]
        return { why: `Once, or every ${name}? Say “every ${name}” or “once on ${name}”` }
      }
      if (after) [days, at] = [after.value, after.next]
    }
    return this.within(every, stretch.value, days ?? [0, 1, 2, 3, 4, 5, 6], at)
  }

  /** One time of day. `loose`: a bare number counts (after "at"). */
  time(i: number, loose: boolean): Read<string> | null {
    const w = this.word(i)
    if (w === 'noon' || w === 'midday') return { value: '12:00', next: i + 1 }
    if (w === 'midnight') return { value: '00:00', next: i + 1 }
    const m = /^(\d{1,2})(?:[:.h](\d{2}))?(am|pm|h)?$/.exec(w)
    if (!m) return null
    let next = i + 1
    let half = m[3] === 'h' ? '' : (m[3] ?? '')
    if (!m[2] && !m[3] && !loose && !/^(am|pm)$/.test(this.word(next))) return null
    if (!half && /^(am|pm)$/.test(this.word(next))) half = this.word(next++)
    if (!half && this.word(next) === "o'clock") next++
    let hour = Number(m[1])
    const minute = Number(m[2] ?? 0)
    if (!half && this.word(next) === 'in' && this.word(next + 1) === 'the') {
      const part = this.word(next + 2)
      if (part === 'morning') half = 'am'
      if (part === 'afternoon' || part === 'evening') half = 'pm'
      // "15:00 in the afternoon" says the same thing twice.
      if (half) next += 3
      if (half && hour > 12) half = half === 'pm' ? '' : 'wrong'
    }
    if (half === 'wrong' || (half && (hour < 1 || hour > 12))) return null
    if (half) hour = (hour % 12) + (half === 'pm' ? 12 : 0)
    if (hour > 23 || minute > 59) return null
    return { value: `${two(hour)}:${two(minute)}`, next }
  }

  /** `at 9`, `at 9:00, 13:00 and 17:00`. */
  times(i: number): Read<string[]> | null {
    const at = this.word(i) === 'at'
    const first = this.time(at ? i + 1 : i, at)
    if (!first) return null
    const value = [first.value]
    let { next } = first
    for (;;) {
      const join = this.word(next)
      if (join !== ',' && join !== 'and' && join !== '&') break
      let from = next + 1
      if (join === ',' && this.word(from) === 'and') from++
      if (this.word(from) === 'at') from++
      const more = this.time(from, true)
      if (!more) break
      // "at 9, 5 reports": a bare number is a time only where the list goes on or the line ends.
      const bare = /^\d+$/.test(this.word(from)) && more.next === from + 1
      if (bare && !['', ',', 'and', '&', 'in'].includes(this.word(more.next))) break
      value.push(more.value)
      next = more.next
    }
    return { value: [...new Set(value)].sort(), next }
  }

  /** One weekday, a list of them, or a range. `plural`: `mondays` was said. */
  weekdays(i: number): (Read<number[]> & { plural: boolean }) | null {
    const one = (j: number): (Read<number[]> & { plural: boolean }) | null => {
      const w = this.word(j)
      if (w in PLURAL_DAYS) return { value: [PLURAL_DAYS[w]], next: j + 1, plural: true }
      const dash = /^([a-z]+)[-–]([a-z]+)$/.exec(w)
      if (dash && dash[1] in DAYS && dash[2] in DAYS) {
        return { value: range(DAYS[dash[1]], DAYS[dash[2]]), next: j + 1, plural: true }
      }
      if (!(w in DAYS)) return null
      if (/^(to|through|thru|-|–)$/.test(this.word(j + 1)) && this.word(j + 2) in DAYS) {
        return { value: range(DAYS[w], DAYS[this.word(j + 2)]), next: j + 3, plural: true }
      }
      return { value: [DAYS[w]], next: j + 1, plural: false }
    }
    const range = (a: number, b: number) => {
      const days: number[] = []
      for (let d = a; ; d = (d + 1) % 7) {
        days.push(d)
        if (d === b) return days
      }
    }
    const first = one(i)
    if (!first) return null
    const days = new Set(first.value)
    let { next, plural } = first
    for (;;) {
      const join = this.word(next)
      if (join !== ',' && join !== 'and' && join !== '&') break
      const more = one(join === ',' && this.word(next + 1) === 'and' ? next + 2 : next + 1)
      if (!more) break
      for (const d of more.value) days.add(d)
      next = more.next
      plural ||= more.plural
    }
    return { value: [...days].sort((a, b) => a - b), next, plural: plural || days.size > 1 }
  }

  /** The days it repeats on. `one`: a single weekday with neither "every" nor an s. */
  days(i: number): (Read<number[]> & { one?: number }) | null {
    const all = [0, 1, 2, 3, 4, 5, 6]
    let at = i
    const every = /^(every|each)$/.test(this.word(at))
    if (every) at++
    else if (this.word(at) === 'on' || this.word(at) === 'from') at++
    const w = this.word(at)
    if (every ? w === 'day' : w === 'daily' || w === 'everyday') return { value: all, next: at + 1 }
    if (every ? w === 'weekday' : w === 'weekdays') return { value: all.slice(0, 5), next: at + 1 }
    if (every ? w === 'weekend' : w === 'weekends') return { value: [5, 6], next: at + 1 }
    const some = this.weekdays(at)
    if (!some) return null
    return every || some.plural
      ? { value: some.value, next: some.next }
      : { value: some.value, next: some.next, one: some.value[0] }
  }

  interval(i: number): Read<number> | { why: string } | null {
    if (this.word(i) === 'hourly') return { value: HOUR, next: i + 1 }
    if (!/^(every|each)$/.test(this.word(i))) return null
    const w = this.word(i + 1)
    if (w === 'other') {
      return { why: 'A schedule can’t skip every other one: it has no memory of the one before' }
    }
    if (w === 'half') {
      const j = this.word(i + 2) === 'an' ? i + 3 : i + 2
      return this.word(j) === 'hour' ? { value: 30 * MINUTE, next: j + 1 } : null
    }
    const some = (n: number, unit: string, next: number) =>
      n > 0 ? { value: n * UNITS[unit], next } : { why: `Every ${this.raw(i + 1, next)} is never. Count from 1` }
    const stuck = /^(\d+)([a-z]+)$/.exec(w)
    if (stuck && stuck[2] in UNITS) return some(Number(stuck[1]), stuck[2], i + 2)
    if (w === 'second' && (this.word(i + 2) in DAYS || this.word(i + 2) === 'day')) {
      return { why: `A schedule can’t skip every other ${this.word(i + 2)}: it has no memory of the one before` }
    }
    // "every minute": neither "every m" nor "every minutes" says one.
    if (/^(second|minute|hour)$/.test(w)) return { value: UNITS[w], next: i + 2 }
    const n = this.number(i + 1)
    if (n === null) return null
    const unit = this.word(i + 2)
    if (unit in UNITS) return some(n, unit, i + 3)
    if (/^(day|week)s?$/.test(unit)) {
      return { why: `A schedule can’t count ${unit.replace(/s?$/, 's')}: it knows days of the week and dates` }
    }
    return null
  }

  /** A date: `tomorrow`, `24 December`, `Dec 24th 2027`, `2026-12-24`, or, after "once" or "next", a weekday. */
  date(i: number, once: boolean): Read<string> | { why: string } | null {
    const today = parts(this.clock, this.now)
    const day = (n: number) => {
      const p = fields(Date.UTC(today.year, today.month - 1, today.day + n))
      return `${p.year}-${two(p.month)}-${two(p.day)}`
    }
    const w = this.word(i)
    if (w === 'today') return { value: day(0), next: i + 1 }
    if (w === 'tomorrow') return { value: day(1), next: i + 1 }
    let at = w === 'on' ? i + 1 : i
    const nextWord = this.word(at) === 'next'
    if (nextWord) at++
    if ((once || nextWord) && this.word(at) in DAYS) {
      const ahead = (DAYS[this.word(at)] - today.weekday + 7) % 7 || 7
      return { value: day(ahead), next: at + 1 }
    }
    if (nextWord) return null
    const iso = /^(\d{4})-(\d{2})-(\d{2})$/.exec(this.word(at))
    if (iso) return { value: iso[0], next: at + 1 }
    const nth = (j: number) => {
      const m = /^(\d{1,2})(?:st|nd|rd|th)?$/.exec(this.word(j))
      return m ? Number(m[1]) : null
    }
    let month = MONTH[this.word(at)]
    let dom: number | null
    let next: number
    if (month) {
      dom = nth(at + 1)
      next = at + 2
    } else {
      dom = nth(at)
      const j = this.word(at + 1) === 'of' ? at + 2 : at + 1
      month = MONTH[this.word(j)]
      next = j + 1
    }
    if (!month || dom === null) return null
    let year = today.year
    if (/^\d{4}$/.test(this.word(next))) year = Number(this.word(next++))
    else if (month < today.month || (month === today.month && dom < today.day)) year++
    return { value: `${year}-${two(month)}-${two(dom)}`, next }
  }

  /** `in UTC`, `in America/Sao_Paulo`, or the city of a timezone the app already knows. */
  zone(i: number): Read<string> | { why: string } | null {
    const at = this.word(i) === 'in' ? i + 1 : i
    if (this.word(at) === 'utc') return { value: 'UTC', next: at + 1 }
    if (at === i) return null
    if (at >= this.tokens.length) return { why: 'In which time zone? Write it like Europe/Lisbon' }
    const raw = this.raw(at, at + 1).replace(/[.!]+$/, '')
    if (/^[A-Za-z_]+(\/[A-Za-z0-9_+-]+)+$/.test(raw)) return { value: raw, next: at + 1 }
    for (const zone of this.zones) {
      const city = plain(zone.slice(zone.lastIndexOf('/') + 1)).split('_')
      if (zone.includes('/') && city.every((part, k) => this.word(at + k) === part)) {
        return { value: zone, next: at + city.length }
      }
    }
    return { why: `I don’t know the time zone of “${this.raw(at, at + 1)}”. Write it like Europe/Lisbon` }
  }

  /**
   * The minute that comes `ms` from now, on the person's clock. In UTC when
   * that clock would not say which instant it is: it shows it twice, or it is
   * past the changes the clock knows.
   */
  wait(ms: number): { form: Form; timezone: string } {
    const at = Math.ceil((this.now + ms) / MINUTE) * MINUTE
    const shown = wall(this.clock, at)
    const local = ms < 365 * DAY && instant(this.clock, shown) === at
    const p = fields(local ? shown : at)
    return {
      form: { kind: 'once', date: `${p.year}-${two(p.month)}-${two(p.day)}`, time: `${two(p.hour)}:${two(p.minute)}` },
      timezone: local ? this.clock.timezone : 'UTC',
    }
  }

  /** The time a line says, from word `i` on. */
  when(i: number): (Read<Form> & { timezone?: string; relative?: boolean }) | { why: string } | null {
    const step = this.interval(i)
    if (step) {
      if ('why' in step) return step
      return (
        this.intervalWithin(step.value, step.next, null) ?? {
          value: { kind: 'every', every: step.value },
          next: step.next,
        }
      )
    }

    // "in 30 minutes"
    if (this.word(i) === 'in') {
      const n = this.number(i + 1)
      const unit = UNITS[this.word(i + 2)]
      if (n !== null && unit) {
        const { form, timezone } = this.wait(n * unit)
        return { value: form, next: i + 3, timezone, relative: true }
      }
    }

    const once = this.word(i) === 'once'
    let at = once ? i + 1 : i
    // The time may come before the day: "at 9 every weekday".
    let times = this.times(at)
    if (times) at = times.next
    const date = this.date(at, once)
    if (date && 'why' in date) return date
    const days = date ? null : this.days(at)
    if (!date && !days) {
      if (once && times) return { why: 'On which day? Add “today”, “tomorrow” or a date' }
      return times ? { why: 'On which days? Add “every day” or “weekdays”' } : null
    }
    at = (date ?? days)?.next ?? at
    // "weekdays every 3 hours from 9 to 18"
    const often = days && !times && days.one === undefined ? this.interval(this.word(at) === ',' ? at + 1 : at) : null
    if (often && 'why' in often) return often
    if (often) {
      const within = this.intervalWithin(often.value, often.next, days?.value ?? null)
      if (within) return within
    }
    // "tomorrow, at 9" and "every Monday, at 9".
    times ??= this.times(this.word(at) === ',' && this.word(at + 1) === 'at' ? at + 1 : at)
    if (days?.one !== undefined) {
      const name = WEEKDAY_NAMES[days.one]
      return { why: `Once, or every ${name}? Say “every ${name}” or “once on ${name}”` }
    }
    if (!times) return { why: 'At what time? Add “at 9”' }
    at = Math.max(at, times.next)
    if (!date) return { value: { kind: 'days', days: days?.value ?? [], times: times.value }, next: at }
    if (times.value.length > 1) return { why: 'Once is one time. Say each in its own schedule' }
    return { value: { kind: 'once', date: date.value, time: times.value[0] }, next: at }
  }

  /** The time from word `i` on with its timezone, checked. */
  whole(i: number): (Understood & { next: number }) | { why: string } | null {
    const read = this.when(i)
    if (!read || 'why' in read) return read
    let { next } = read
    const said: Understood = { form: read.value, ...(read.timezone ? { timezone: read.timezone } : {}) }
    const zone = this.zone(this.word(next) === ',' && this.word(next + 1) === 'in' ? next + 1 : next)
    if (zone) {
      if ('why' in zone) return zone
      if (read.relative) return { why: 'A wait needs no time zone' }
      said.timezone = zone.value
      next = zone.next
    }
    const written = expressionOf(said.form)
    const wrong = 'error' in written && said.form.kind !== 'once' ? written.error : this.check(said)
    return wrong ? { why: wrong } : { ...said, next }
  }

  /** Whether a whole time is said somewhere from word `i` on. */
  holds(i: number): boolean {
    for (let j = i; j < this.tokens.length; j++) {
      const read = this.whole(j)
      if (read && 'form' in read) return true
    }
    return false
  }

  /** A date that does not exist, or that has passed. */
  check({ form, timezone }: Understood): string | null {
    if (form.kind !== 'once') return null
    const [year, month, day] = form.date.split('-').map(Number)
    const [hour, minute] = form.time.split(':').map(Number)
    const at = Date.UTC(year, month - 1, day, hour, minute)
    const p = fields(at)
    if (p.month !== month || p.day !== day) return `There is no ${form.date}`
    // In another timezone only the worker knows what time it is.
    if ((timezone ?? this.clock.timezone) !== this.clock.timezone) return null
    return at <= wall(this.clock, this.now) ? `${form.date} at ${form.time} has already passed` : null
  }
}

/** A cron expression typed as such: its fields, with the seconds when they were left out. */
function typedExpression(line: string): Said | null {
  const all = line.trim().split(/\s+/)
  if (all.length < 5 || all.length > 7 || !all.every((f) => /^[\dA-Za-z*/,?-]+$/.test(f)) || !/^[\d*]/.test(all[0]))
    return null
  if (!all.some((f) => f.includes('*'))) return null
  if (all.length > 5) return { form: { kind: 'expression', expression: all.join(' ') } }
  // Five fields are the Unix form, where Monday is 1. Here Sunday is.
  if (/\d/.test(all[4])) {
    return { why: 'Here the weekday 1 is Sunday, not Monday. Write its name, like Mon-Fri' }
  }
  return { form: { kind: 'expression', expression: `0 ${all.join(' ')}` } }
}

/**
 * Reads the line. `zones`: the timezones the app has seen, whose cities can
 * be named. A failure says what was not understood.
 */
export function say(line: string, clock: Clock, now: number, zones: readonly string[] = []): Said {
  const expression = typedExpression(line)
  if (expression) return expression
  const tokens = tokensOf(line)
  if (!tokens.length) return { why: EXAMPLE }
  const r = new Reader(line, tokens, clock, now, zones)

  const start = r.whole(0)
  if (start && 'form' in start) {
    const { next, ...said } = start
    if (next === tokens.length) return said
    const sep = r.word(next)
    const then = next + (sep === ',' && /^(then|and)$/.test(r.word(next + 1)) ? 2 : 1)
    if (/^(,|;|then|and|to|[-–—])$/.test(sep) && then < tokens.length) {
      // "Mondays at 9, Tuesdays at 10"
      if (r.holds(then)) return { why: 'That is two schedules. Say one at a time' }
      if (!BENDS.has(r.word(then))) return { ...said, task: r.raw(then) }
      return { why: `“${r.raw(then)}” is more than a schedule can say here` }
    }
    if (BENDS.has(sep)) return { why: `“${r.raw(next)}” is more than a schedule can say here` }
    return { why: `I understood “${r.raw(0, next)}” but not “${r.raw(next)}”. Put a comma before what it should do` }
  }
  // What it does may come first: "summarise open PRs every weekday at 9".
  let why = start?.why ?? null
  for (let i = 1; i < tokens.length; i++) {
    if (BENDS.has(r.word(0)) || tokens.slice(0, i).some((t) => isAboutTime(t.text))) break
    const end = r.whole(i)
    if (!end) continue
    if ('why' in end) {
      why ??= end.why
      continue
    }
    const { next, ...said } = end
    if (next !== tokens.length) continue
    const then = r.raw(0, i).replace(/[\s,;:–—-]+$/, '')
    return then ? { ...said, task: then } : said
  }
  if (tokens.some((t) => /^months?$/.test(t.text))) return { why: MONTHLY }
  return { why: why ?? `I did not understand when. ${EXAMPLE}` }
}
