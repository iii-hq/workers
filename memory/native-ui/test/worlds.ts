/** Worlds of thousands of memories, or of ones as long as they can be; and what each step of the script costs in them. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { memoryOf, NOW, records, SHOP, YOU } from './data'
import { type World, world } from './fake'

const HOUR = 3_600_000
const SOUNDS = 'ba ce di fo gu ha je ki lo mu na pe ri so tu va we xi yo zu'.split(' ')
/** One of 160,000 words: no two memories say the same, as nothing a page keeps by its words may count on that. */
export const word = (n: number): string => {
  const at = Math.imul(n, 2_654_435_761) >>> 0
  return [1, 20, 400, 8000].map((by) => SOUNDS[Math.floor(at / by) % 20]).join('')
}
export const sentence = (from: number, words: number): string =>
  Array.from({ length: words }, (_, k) => word(from + k)).join(' ')

/** What they are about: 400 things, some of them much more often than others. */
export const thing = (i: number): string => word(9_000_000 + Math.floor(((i * 7919) % 1000) ** 2 / 2500))

/** The same words in Cyrillic: letters whose accents are looked for, which costs many times more. */
const LETTERS = 'ба це ди фо гу ха же ки ло му на пе ри со ту ва вэ хи йо зу'.split(' ')
export const cyrillic = (text: string): string =>
  text.replace(/\b(?:[a-z]{2}){4}\b/g, (w) => w.replace(/../g, (two) => LETTERS[SOUNDS.indexOf(two)] ?? two))

export function many(n = 3000, words = 16, written = (text: string) => text): World {
  const all = records()
  for (let i = 0; i < n; i++) {
    const at = NOW - (i + 1) * HOUR
    const text = written(`The ${thing(i)} number ${i} goes with ${sentence(i * 100, words)}, every ${i % 60} minutes.`)
    all[i % 3 ? SHOP : YOU].push(
      memoryOf(`b${i}`, text, {
        entities: [thing(i), thing(i + 1)],
        source: { session_id: `s${i % 300}` },
        corroboration: i % 5,
        created_at: at,
        updated_at: at,
        stated_at: at,
      }),
    )
  }
  return world({ records: all })
}

/** Three hundred that differ, as long as a memory can be, each of a ticket; and conversations and rules of 20 KB. */
export function long(): World {
  const all = records()
  const filler = (i: number) => sentence(i * 1000, 285)
  for (let i = 0; i < 300; i++) {
    const at = NOW - i * 60_000
    const text = `ABC-${i} waits for ${thing(i)} and ${thing(i * 3)} ${i}. ${filler(i)}`.slice(0, 1990)
    all[SHOP].push(
      memoryOf(`l${i}`, text, {
        entities: [thing(i)],
        source: { session_id: `s${i}` },
        corroboration: i % 3,
        created_at: at,
        updated_at: at,
        stated_at: at,
      }),
    )
  }
  // The worker answers 24,000 letters of a conversation at most.
  const lines = Array.from({ length: 12 }, (_, i) => ({
    role: i % 2 ? 'assistant' : 'user',
    date: '2026-12-18 Friday',
    text: filler(i).slice(0, 2000),
  }))
  const rule = Array.from({ length: 400 }, (_, i) => `- Rule ${i}: never ${filler(i).slice(0, 30)}`).join('\n')
  return world({
    records: all,
    source: Object.fromEntries(all[SHOP].map((m) => [m.id, { title: 'A long one', lines }])),
    rules: { [SHOP]: [{ name: 'long.md', content: rule }] },
  })
}

/** All of them of a ticket: each runs out. */
export const tickets = (n: number): World => many(n, 16, (text) => `ABC-${text.length} ${text}`)

export interface Step {
  /** Which of a turn's three it was, and what the test was doing. */
  what: string
  /** How many times QuickJS asked whether to go on: once every 10,000 calls and turns of a loop, on any machine. */
  work: number
  /** Letters the host handed over in it. */
  letters: number
}

/** Counts what each step costs from here on; no clock, so a busy machine changes nothing. */
export function counting(host: TestHost): { steps: Step[]; doing: (what: string) => void } {
  const inner = host as unknown as {
    deadline: number
    toVm: string[]
    _budget: (ms: number, where: string, act: () => unknown) => unknown
  }
  const steps: Step[] = []
  let [work, end, doing] = [0, inner.deadline, '']
  Object.defineProperty(inner, 'deadline', {
    get: () => {
      work++
      return end
    },
    set: (at: number) => {
      end = at
    },
  })
  const spend = inner._budget.bind(host)
  inner._budget = (ms, where, act) => {
    work = 0
    const had = inner.toVm.length
    try {
      return spend(ms, where, act)
    } finally {
      const letters = where === 'deliver' ? inner.toVm.slice(had).reduce((n, m) => n + m.length, 0) : 0
      steps.push({ what: `${doing}: ${where}`, work, letters })
    }
  }
  return { steps, doing: (what) => (doing = what) }
}
