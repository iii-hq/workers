import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation, Person, Prefs } from '../src/api'
import { twelveHours } from '../src/clock'
import {
  inCommon,
  isNotes,
  keywordsIn,
  overNight,
  pausedWords,
  presence,
  quietOf,
  untilWords,
  withDay,
} from '../src/people'

const person = (display_name: string, more: Partial<Person> = {}): Person => ({
  name: display_name.split(' ')[0].toLowerCase(),
  display_name,
  avatar_url: null,
  me: false,
  admin: false,
  joined_at: null,
  active: true,
  in_chat: true,
  key_changed: false,
  verified: false,
  active_now: false,
  status: null,
  title: null,
  zone: null,
  paused: false,
  paused_until: null,
  ...more,
})
const ana = person('Ana Souza', { me: true })
const bia = person('Bia Ramos')
const caio = person('Caio Lima')
const prefs: Prefs = {
  level: 'mentions',
  keywords: [],
  quiet: null,
  paused_until: null,
  away: false,
  sound: true,
  previews: true,
  sort: null,
  unread_only: false,
}

describe('what is said of people', () => {
  it('the dot says who is there, where that is known', () => {
    expect(presence({ ...bia, active_now: true }, true)).toBe('active')
    expect(presence(bia, true)).toBe('away')
    // An older server does not know, somebody who left or never came has nothing to say.
    expect(presence({ ...bia, active_now: true }, false)).toBeNull()
    expect(presence({ ...bia, active: false }, true)).toBeNull()
    expect(presence({ ...bia, in_chat: false }, true)).toBeNull()
    expect(presence(undefined, true)).toBeNull()
  })

  it('until when a status is, when it ends', () => {
    expect(untilWords('At the dentist', 'midnight')).toBe('At the dentist, until midnight')
    expect(untilWords('', '15:00')).toBe('Until 15:00')
    expect(untilWords('At the dentist', null)).toBe('At the dentist')
  })

  it('the notes to oneself are the conversation with nobody else', () => {
    const talk = (kind: string, ...people: Person[]) => ({ kind, people }) as unknown as Conversation
    expect(isNotes(talk('direct', ana))).toBe(true)
    expect(isNotes(talk('direct', ana, bia))).toBe(false)
    // A channel that only one person is in is a channel.
    expect(isNotes(talk('private', ana))).toBe(false)
    expect(isNotes(undefined)).toBe(false)
  })

  it('who takes no notices now, over the field of a direct message', () => {
    const direct = (...people: Person[]) => ({ kind: 'direct', people }) as unknown as Conversation
    const quiet = [{ ...bia, paused: true }, caio, ana]
    expect(pausedWords(direct(ana, bia), quiet)).toBe('Bia has paused notifications.')
    expect(pausedWords(direct(ana, bia, caio), quiet)).toBe('Bia Ramos has paused notifications.')
    expect(pausedWords(direct(ana, caio), quiet)).toBeNull()
    const both = [quiet[0], { ...caio, paused: true }, ana]
    expect(pausedWords(direct(ana, bia, caio), both)).toBe('Bia Ramos and Caio Lima have paused notifications.')
    // One's own pause is no news to oneself, and a channel does not name everybody's.
    expect(pausedWords(direct(ana), [{ ...ana, paused: true }])).toBeNull()
    expect(pausedWords({ ...direct(ana, bia), kind: 'open' }, quiet)).toBeNull()
  })

  it('the channels that two are in', () => {
    const c = (title: string, more: Partial<Conversation> = {}) =>
      ({ title, kind: 'open', member: true, archived: false, people: [ana, bia], ...more }) as Conversation
    const all = [
      c('website'),
      c('hiring', { kind: 'private' }),
      c('Bia Ramos', { kind: 'direct' }),
      c('old', { archived: true }),
      c('support', { member: false }),
      c('launch', { people: [ana] }),
    ]
    expect(inCommon(all, 'bia').map((x) => x.title)).toEqual(['hiring', 'website'])
  })
})

describe('preferences', () => {
  it('keywords have a comma between them', () => {
    expect(keywordsIn(' billing,, on  call , ')).toEqual(['billing', 'on call'])
    expect(keywordsIn(' ')).toEqual([])
  })

  it('quiet hours begin with the nights of a working week, where the person is', () => {
    const first = quietOf(prefs, 'Europe/Lisbon')
    expect(first).toEqual({ days: [1, 2, 3, 4, 5], from: '19:00', to: '08:00', zone: 'Europe/Lisbon' })
    // Those of before come back as they were, in the zone of now.
    const kept = { days: [6], from: '10:00', to: '12:00', zone: 'UTC', off: true }
    expect(quietOf({ ...prefs, quiet: kept }, 'Europe/Lisbon')).toEqual({ ...kept, zone: 'Europe/Lisbon' })
    expect(withDay(first, 7, true).days).toEqual([1, 2, 3, 4, 5, 7])
    expect(withDay(first, 1, true).days).toEqual([1, 2, 3, 4, 5])
    expect(withDay(first, 1, false).days).toEqual([2, 3, 4, 5])
  })

  it('they can end on the next day', () => {
    expect(overNight({ from: '22:00', to: '08:00' })).toBe(true)
    expect(overNight({ from: '08:00', to: '08:00' })).toBe(true)
    expect(overNight({ from: '12:00', to: '13:30' })).toBe(false)
  })
})

/** The model over a worker that answers from here. */
async function started(stage = 'ready') {
  const { ChatModel } = await import('../src/model')
  const called: { name: string; payload: Record<string, unknown> }[] = []
  const used = new Map<string, () => void>()
  vi.stubGlobal('document', {
    visibilityState: 'visible',
    hasFocus: () => true,
    addEventListener: (name: string, listener: () => void) => used.set(name, listener),
    removeEventListener: (name: string) => used.delete(name),
  })
  let hear: (event: unknown) => void = () => {}
  const answers: Record<string, (payload: Record<string, unknown>) => unknown> = {
    status: () => ({ stage, online: true, locked: 0, me: ana, team: { id: 't', name: 'Team' } }),
    'conversation::list': () => ({ conversations: [], sections: [] }),
    'person::list': () => ({ people: [ana, bia] }),
    'machine::list': () => ({ machines: [], waiting: [] }),
    'thread::list': () => ({ threads: [] }),
    'prefs::get': () => prefs,
    'prefs::set': (change) => ({ ...prefs, ...change }),
  }
  const model = new ChatModel({
    browserId: 'b',
    on: (_: string, listener: (event: unknown) => void) => {
      hear = listener
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
    call: async (id: string, payload: Record<string, unknown>) => {
      const name = id.replace('chat-client::', '')
      called.push({ name, payload })
      return answers[name]?.(payload) ?? {}
    },
  } as never)
  model.subscribe(() => {})
  await vi.advanceTimersByTimeAsync(0)
  const calls = (name: string) => called.filter((c) => c.name === name)
  return { model, called, calls, answers, use: (what: string) => used.get(what)?.(), hear: (e: unknown) => hear(e) }
}

describe('the page', () => {
  beforeEach(() => {
    vi.resetModules()
    vi.useFakeTimers()
    vi.stubGlobal('localStorage', { getItem: () => null, setItem() {}, removeItem() {} })
    vi.stubGlobal('sessionStorage', { getItem: () => null, setItem() {}, removeItem() {} })
  })

  it('puts people in place and reads no list for it', async () => {
    const { model, called, hear } = await started()
    const before = called.length
    hear({ type: 'people', people: [{ ...bia, active_now: true }, caio] })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.people).toEqual([ana, { ...bia, active_now: true }])
    expect(called.length).toBe(before)
  })

  it('says at most once a minute that somebody is there, and nothing while nobody is', async () => {
    const { calls, use } = await started()
    const { timeZone } = Intl.DateTimeFormat().resolvedOptions()
    expect(calls('presence::set').map((c) => c.payload)).toEqual([{ zone: timeZone }])
    for (let i = 0; i < 59; i++) {
      use('pointermove')
      await vi.advanceTimersByTimeAsync(1_000)
    }
    expect(calls('presence::set').length).toBe(1)
    await vi.advanceTimersByTimeAsync(600_000)
    expect(calls('presence::set').length).toBe(1)
    use('keydown')
    use('wheel')
    expect(calls('presence::set').length).toBe(2)
  })

  it('a machine that waits to be let in says nothing of its person', async () => {
    const { calls, use } = await started('new_machine')
    use('pointerdown')
    expect(calls('presence::set')).toEqual([])
  })

  it('shows a preference at once, and as it was when it could not be kept', async () => {
    const { model, answers } = await started()
    const setting = model.setPrefs({ sound: false })
    expect(model.state.prefs?.sound).toBe(false)
    await setting
    expect(model.state.prefs?.sound).toBe(false)
    answers['prefs::get'] = () => ({ ...prefs, sound: false })
    answers['prefs::set'] = () => {
      throw new Error('INVALID: No.')
    }
    const refused = model.setPrefs({ keywords: ['x'], away: true })
    expect(model.state.prefs?.away).toBe(true)
    await expect(refused).rejects.toThrow('No.')
    expect(model.state.prefs).toMatchObject({ away: false, keywords: [], sound: false })
  })

  it('an answer to an earlier change does not undo the next one', async () => {
    const { model, answers } = await started()
    let first: (kept: Prefs) => void = () => {}
    answers['prefs::set'] = () => new Promise((done) => (first = done as typeof first))
    const one = model.setPrefs({ level: 'all' })
    await vi.advanceTimersByTimeAsync(0)
    answers['prefs::set'] = () => ({ ...prefs, level: 'all', sound: false })
    await model.setPrefs({ sound: false })
    first({ ...prefs, level: 'all' })
    await one
    expect(model.state.prefs).toMatchObject({ level: 'all', sound: false })
  })

  it('follows what another machine of the person chose', async () => {
    const { model, answers, hear } = await started()
    answers['prefs::get'] = () => ({ ...prefs, level: 'nothing' })
    hear({ type: 'personal', keys: ['star:c'] })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.prefs?.level).toBe('mentions')
    hear({ type: 'personal', keys: ['prefs'] })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.prefs?.level).toBe('nothing')
  })
})

it('times are written as the person chose, else as the browser does', () => {
  // The console says `system` for who never chose; it is not empty.
  expect(twelveHours('system', true)).toBe(true)
  expect(twelveHours('system', false)).toBe(false)
  expect(twelveHours('24h', true)).toBe(false)
  expect(twelveHours('12h', false)).toBe(true)
})

it('a notice is heard in one tab, and many at once are one sound', async () => {
  const store = new Map<string, string>()
  vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: store.set.bind(store) })
  const { takesTurn } = await import('../src/sound')
  expect(takesTurn(10_000)).toBe(true)
  expect(takesTurn(10_004)).toBe(false)
  expect(takesTurn(11_999)).toBe(false)
  expect(takesTurn(12_100)).toBe(true)
  // The clock was set back.
  expect(takesTurn(5_000)).toBe(true)
})
