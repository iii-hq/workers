import type { Chat, Entry, Session } from '../src/history.ts'

export const MINUTE = 60_000
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR
export const at = (iso: string) => Date.parse(iso)

let keys = 0
const entry = (id: string, role: string, timestamp: number, rest: object = {}): Entry => ({
  entry_id: id,
  // The session manager keeps whole milliseconds.
  message: { role, timestamp: Math.round(timestamp), ...rest },
})

export const typed = (when: number) => entry(`e_idem_msg-${++keys}`, 'user', when)
export const sent = (when: number) => entry(`e_${++keys}`, 'user', when)
/** An agent that woke itself, say when its command was done. */
export const woke = (when: number) => entry(`e_idem_wake-${++keys}`, 'custom', when)
export const answered = (when: number, model = 'claude-opus-5-6', usd?: number) =>
  entry(`e_${++keys}`, 'assistant', when, {
    model,
    provider: model.startsWith('gpt') ? 'openai-codex' : 'anthropic',
    ...(usd === undefined ? {} : { usage: { cost_usd: usd } }),
  })

export const chat = (id: string, entries: Entry[], session: Partial<Session> = {}): Chat => {
  const times = entries.map(({ message }) => message?.timestamp ?? 0)
  return {
    session: {
      session_id: id,
      title: `Chat ${id}`,
      created_at: Math.min(...times),
      updated_at: Math.max(...times),
      ...session,
    },
    entries,
  }
}

/** A generator with a seed, so the made-up year is the same on every machine. */
const random = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
  return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296
}

/** A whole year of an invented person who came to work with several agents at once. */
export function madeUpYear(year: number): Chat[] {
  const next = random(year)
  const pick = <T>(list: readonly T[]) => list[Math.floor(next() * list.length)]!
  const chats: Chat[] = []
  const first = Date.UTC(year, 1, 9)
  const last = Date.UTC(year, 11, 20)
  const quietDay = Date.UTC(year, 10, 12)
  for (let day = first, n = 0; day <= last; day += DAY) {
    const month = new Date(day).getUTCMonth()
    const weekend = [0, 6].includes(new Date(day).getUTCDay())
    if (day === quietDay || next() < (weekend ? 0.7 : 0.06)) continue
    const models =
      month < 5
        ? ['claude-opus-4-6', 'claude-opus-4-6', 'claude-sonnet-4-6', 'gpt-5.5']
        : month < 9
          ? ['claude-opus-5', 'gpt-5.6-sol', 'claude-opus-5', 'claude-sonnet-5', 'gemini-3.8-flash']
          : ['claude-opus-5-6', 'gpt-6-astra', 'claude-opus-5-6', 'gpt-6-astra', 'claude-fable-5-2', 'gpt-6-luna']
    const count = 2 + Math.floor(next() * (1 + month / 3))
    for (let c = 0; c < count; c += 1) {
      const id = `made-up-${++n}`
      const model = pick(models)
      const entries: Entry[] = []
      let now = Math.round(day + (8 + next() * 8) * HOUR)
      const turns = 2 + Math.floor(next() * (4 + month))
      for (let turn = 0; turn < turns; turn += 1) {
        entries.push(typed(now))
        const works = (4 + next() * (6 + month * 6)) * MINUTE
        entries.push(answered(now + works / 2, model, next() * 0.3), answered(now + works, model, next() * 0.5))
        for (let child = 0; month > 5 && child < Math.floor(next() * 4); child += 1) {
          const begins = now + works / 2 + 1_000
          const worker = pick(models)
          chats.push(
            chat(
              `${id}-${turn}-${child}`,
              [
                sent(begins),
                answered(begins + 5 * MINUTE, worker, next() * 0.2),
                answered(begins + (20 + next() * 60) * MINUTE, worker, next() * 0.4),
              ],
              { metadata: { parent_session_id: id } },
            ),
          )
        }
        now = Math.round(now + works + next() * 25 * MINUTE)
      }
      const settled = next() < 0.7 ? { archived_at: now + HOUR } : {}
      chats.push(chat(id, entries, { title: 'Move the shop to the new checkout', metadata: settled }))
    }
  }
  // The one chat that would not end.
  const long: Entry[] = []
  for (let day = Date.UTC(year, 9, 5), n = 0; n < 19; n += 1, day += DAY)
    for (let turn = 0; turn < 9; turn += 1) {
      const when = day + 9 * HOUR + turn * 50 * MINUTE
      long.push(typed(when), answered(when + 30 * MINUTE, 'gpt-6-astra', 0.4))
    }
  chats.push(chat('made-up-long', long, { title: 'Rebuild the search page' }))
  // One evening several agents were sent off, and worked through the night.
  const evening = Date.UTC(year, 10, 12, 21)
  for (let n = 0; n < 7; n += 1) {
    const night: Entry[] = [typed(evening + n * MINUTE)]
    for (let step = 1; step <= 8; step += 1) night.push(answered(evening + step * 20 * MINUTE, 'claude-opus-5-6', 0.6))
    chats.push(chat(`made-up-night-${n}`, night, { title: 'Port the tests' }))
  }
  const morning = evening + 10.5 * HOUR
  chats.push(chat('made-up-morning', [typed(morning), answered(morning + 9 * MINUTE)], { title: 'Read what they did' }))
  return chats
}
