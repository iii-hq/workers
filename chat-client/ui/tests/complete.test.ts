import { describe, expect, it } from 'vitest'
import type { Command, Conversation, Person, TeamEmoji } from '../src/api'
import { begin, beginsCommand, commandLine, commandsFor, readCommand, saidIn } from '../src/commands'
import { type Around, asksBefore, choicesFor, tells, told, wordAt } from '../src/complete'

const person = (name: string, display_name: string, more: Partial<Person> = {}) =>
  ({ name, display_name, active: true, me: false, active_now: false, ...more }) as Person
const people = [
  person('ana', 'Ana Souza', { me: true, active_now: true }),
  person('bia', 'Bia Ramos', { active_now: true }),
  person('caio', 'Caio Lima'),
  person('joao', 'João Dias', { active_now: true }),
  person('left', 'Left Before', { active: false }),
]
const launch = {
  id: 'c',
  kind: 'open',
  title: 'launch',
  topic: 'Release 1.4',
  archived: false,
  people: people.filter((p) => p.name !== 'joao'),
} as unknown as Conversation
const command = (name: string, shown: string, least: number, here = true): Command => ({
  name,
  shown,
  about: name,
  least,
  here,
})
const commands = [
  command('me', '/me', 1),
  command('msg', '/msg @ana', 1),
  command('topic', '/topic', 1, false),
  command('remind', '/remind me', 3),
  command('pause', '/pause 1h', 1),
  command('mute', '/mute', 0),
]
const around: Around = {
  conversation: launch,
  people,
  conversations: [launch, { ...launch, id: 'd', title: 'ação' }, { ...launch, id: 'e', title: 'old', archived: true }],
  emoji: ['ship_day', 'lgtm'].map((name) => ({ name }) as TeamEmoji),
  commands,
  presence: true,
}
const offered = (text: string, more: Partial<Around> = {}) =>
  choicesFor({ ...around, ...more }, text, text.length).map((c) => c.insert.trim())

describe('what is offered', () => {
  it('knows the word that is being written', () => {
    const at = (text: string) => wordAt(text, text.length)
    expect(at('hi @Bi')).toEqual({ start: 3, mark: '@', query: 'bi' })
    expect(at('(:ro')).toEqual({ start: 1, mark: ':', query: 'ro' })
    expect(at('/re')).toEqual({ start: 0, mark: '/', query: 're' })
    for (const text of ['a@b', 'at 10:30', 'see /re', '/re me', 'hi @bia ']) expect(at(text)).toBeNull()
    expect(wordAt('/remind', 3)).toBeNull()
  })

  it('people by any of their names, those who are here first, without their accents', () => {
    expect(offered('@')).toEqual(['@bia', '@caio', '@joao', '@channel', '@here'])
    expect(offered('@ra')).toEqual(['@bia'])
    expect(offered('@joa')).toEqual(['@joao'])
    expect(offered('@joã')).toEqual(['@joao'])
    expect(choicesFor(around, '@jo', 3)[0].hint).toBe('Not in this channel')
    expect(choicesFor(around, '@bi', 3)[0].hint).toBe('In this conversation')
    const twins = [...people, person('bia2', 'Bia Ramos')]
    expect(choicesFor({ ...around, people: twins }, '@bi', 3).map((c) => c.hint)).toEqual([
      '@bia, in this conversation',
      '@bia2, not in this channel',
    ])
    // One who is not among the first six counts too.
    const many = Array.from({ length: 9 }, (_, i) => person(`z${i}`, i % 8 ? `Z ${i}` : 'Zoe'))
    expect(choicesFor({ ...around, people: many }, '@z', 2)[0].hint).toBe('@z0, not in this channel')
  })

  it('says how many get a notice', () => {
    const hint = (text: string) => choicesFor(around, text, text.length).at(-1)?.hint
    expect(hint('@chan')).toBe('Everyone here, 2 people')
    expect(hint('@he')).toBe('Who is active now, 1 person')
    expect(offered('@he', { presence: false })).toEqual([])
    const two = { ...launch, people: people.slice(0, 2) }
    expect(offered('@chan', { conversation: two })).toEqual([])
  })

  it('channels that can be written in', () => {
    expect(offered('#')).toEqual(['#launch', '#ação'])
    expect(offered('#acao')).toEqual(['#ação'])
  })

  it('no private channel where everybody reads', () => {
    const hiring = { ...launch, id: 'h', kind: 'private', title: 'hiring' } as Conversation
    const conversations = [launch, hiring]
    expect(offered('#', { conversations })).toEqual(['#launch'])
    expect(offered('#', { conversations, conversation: hiring })).toEqual(['#launch', '#hiring'])
  })

  it('the emoji of the team first', () => {
    const [first, ...rest] = choicesFor(around, ':ship', 5)
    expect(first).toMatchObject({ insert: ':ship_day: ', label: ':ship_day:', hint: 'Team' })
    expect(rest.map((c) => c.emoji)).toContain('🚀')
    expect(offered(':s')).toEqual([])
    const many = Array.from({ length: 9 }, (_, i) => ({ name: `ship_${i}` }) as TeamEmoji)
    expect(offered(':ship', { emoji: many })).toHaveLength(6)
  })
})

describe('a command', () => {
  it('is told from a path', () => {
    expect(readCommand('/remind me  x')).toEqual({ name: 'remind', rest: 'me  x', ended: true })
    for (const text of ['/usr/bin', '/', '/ me', 'a /me', '/1', '/a.txt']) expect(readCommand(text)).toBeNull()
  })

  it('counts what others will read of it', () => {
    expect(['/me waves', '/msg @ana hi there', '/topic x', '/mean it', 'a /me b'].map(saidIn)).toEqual([
      'waves',
      'hi there',
      '/topic x',
      '/mean it',
      'a /me b',
    ])
  })

  it('is offered as it is typed, and only where it does something', () => {
    expect(offered('/')).toEqual(['/me', '/msg @', '/remind me', '/pause', '/mute'])
    expect(offered('/m')).toEqual(['/me', '/msg @', '/mute'])
    expect(commandsFor('/mute', commands)).toEqual([])
    expect(offered('/me ')).toEqual([])
    expect(commands.map(begin)).toEqual(['/me ', '/msg @', '/topic ', '/remind me ', '/pause ', '/mute'])
  })

  it('goes once its name is whole: the worker says what else it needs', () => {
    const is = (text: string) => commandLine(text, commands)?.is
    for (const text of ['/me', '/me waves', '/remind me lunch', '/mute']) expect(is(text)).toBe('known')
    for (const text of ['/mu', '/']) expect(is(text)).toBe('begun')
    expect(is('hello')).toBeUndefined()
  })

  it('that is none is said', () => {
    const why = (text: string) => {
      const line = commandLine(text, commands)
      return line?.is === 'none' && line.why
    }
    expect(why('/xyz')).toBe('No command is called /xyz.')
    expect(why('/mu now')).toBe('No command is called /mu.')
    expect(why('/topic x')).toBe('/topic does nothing here.')
  })
})

describe('a word that tells many', () => {
  it('is found wherever it stands, but not inside another', () => {
    const word = (text: string, presence = true) => {
      const found = tells(text, launch, people, presence)
      return found && `${found.word} ${found.count}`
    }
    expect(word('hi @channel!')).toBe('@channel 2')
    expect(word('(@here)')).toBe('@here 1')
    expect(word('@here', false)).toBe('@here 2')
    expect(word('@here and @all')).toBe('@all 2')
    for (const text of ['a@all', '@heretic', '@all-hands', '@bia']) expect(word(text)).toBeNull()
  })

  it('is asked about from ten people on', () => {
    const many = (n: number) => Array.from({ length: n }, (_, i) => person(`p${i}`, `P ${i}`, { active_now: i < 3 }))
    const of = (n: number, text: string) => {
      const all = [...people.slice(0, 1), ...many(n)]
      return asksBefore(text, { ...launch, people: all }, all, true)
    }
    expect(of(9, '@channel lunch')).toBeNull()
    expect(of(10, '@channel lunch')).toEqual({
      title: 'Tell 10 people?',
      words: '@channel sends a notice to everyone in #launch.',
    })
    expect(of(12, '@here lunch')).toBeNull()
    expect(of(12, 'lunch')).toBeNull()
  })

  it('counts who is on the team still, and not oneself', () => {
    expect(told(launch, people, false)).toBe(2)
  })
})

it('nobody is told that a command is written', () => {
  for (const text of ['/', '/re', '/remind me at 10', ' /mute']) expect(beginsCommand(text)).toBe(true)
  for (const text of ['/usr/bin is full', 'see /remind', 'hi']) expect(beginsCommand(text)).toBe(false)
})
