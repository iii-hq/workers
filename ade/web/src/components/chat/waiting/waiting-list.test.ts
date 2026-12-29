import { describe, expect, it } from 'vitest'
import {
  besideTurn,
  clockTime,
  needingYou,
  ownAction,
  parseWaitingList,
  readAgainIn,
  uncheckedWords,
  type WaitingEntry,
  workLine,
} from './waiting-list'

const NOW = new Date(2026, 11, 25, 13, 0).getTime()
const entry = (more: Partial<WaitingEntry> = {}): WaitingEntry => ({
  id: 'x',
  kind: 'command',
  state: 'waiting',
  canStop: true,
  askFirst: false,
  needsPerson: false,
  ...more,
})
const said = (...entries: WaitingEntry[]) => workLine(entries, NOW)

describe('the words of the row', () => {
  it('one thing goes by its name', () => {
    expect(said(entry({ title: 'Run the tests', sinceMs: 5 }))).toMatchObject({
      title: 'Waiting · Run the tests',
      sinceMs: 5,
    })
    expect(said(entry({ state: 'running', title: 'vite' }))?.title).toBe(
      'Running · vite',
    )
  })

  it('one thing nobody named goes by its kind', () => {
    expect(said(entry())?.title).toBe('Waiting on a command')
    expect(said(entry({ kind: 'observer' }))?.title).toBe('Waiting on an event')
    expect(said(entry({ kind: 'something new' }))?.title).toBe(
      'Waiting on a task',
    )
  })

  it('several are counted by kind, since the oldest', () => {
    const line = said(
      entry({ title: 'Build', sinceMs: 9 }),
      entry({ kind: 'subagent', title: 'Read the tests', sinceMs: 7 }),
      entry({ kind: 'subagent', title: 'Read the docs', sinceMs: 8 }),
    )
    expect(line?.title).toBe('Waiting on 2 sub-agents and 1 command')
    expect(line?.short).toBe('Waiting on 3')
    expect(line?.detail).toBe('Build, Read the tests, Read the docs')
    expect(line?.sinceMs).toBe(7)
  })

  it('a server beside what is waited for is not counted', () => {
    const line = said(
      entry({ kind: 'server', state: 'running', title: 'vite', sinceMs: 1 }),
      entry({ kind: 'subagent', title: 'Read the tests', sinceMs: 7 }),
    )
    expect(line?.title).toBe('Waiting · Read the tests')
    expect(line?.sinceMs).toBe(7)
  })

  it('a timer says until when', () => {
    const untilMs = new Date(2026, 11, 25, 14, 0).getTime()
    const line = said(
      entry({ kind: 'timer', title: 'check the build', untilMs, sinceMs: 1 }),
    )
    expect(line?.title).toBe(`Waiting until ${clockTime(untilMs, NOW)}`)
    expect(line?.detail).toBe('check the build')
    expect(line?.sinceMs).toBeUndefined()
  })

  it('stuck comes before what only runs along', () => {
    const line = said(
      entry({ state: 'running', title: 'vite' }),
      entry({ state: 'stuck', kind: 'observer', title: 'the build is done' }),
    )
    expect(line).toMatchObject({
      state: 'stuck',
      title: 'Stuck · the build is done',
    })
  })

  // Prevents: "Running · new message received", as if the message had come.
  it('an observer nobody waits for listens', () => {
    const listens = (title?: string) =>
      entry({ kind: 'observer', state: 'running', title })
    expect(said(listens('a new message'))?.title).toBe(
      'Listening · a new message',
    )
    expect(said(listens())?.title).toBe('Listening for an event')
    expect(said(listens(), listens())).toMatchObject({
      title: 'Listening for 2 events',
      short: undefined,
    })
    expect(
      said(listens(), entry({ kind: 'server', state: 'running' }))?.title,
    ).toBe('Running 1 server and 1 observer')
    expect(said(entry({ kind: 'observer' }), entry())?.title).toBe(
      'Waiting on 1 command and 1 event',
    )
  })

  it('nothing is no line', () => {
    expect(said()).toBeNull()
    expect(said(entry({ state: 'needs_you' }))).toBeNull()
  })
})

it('a sub-agent that asks shows, unless the chat itself asks', () => {
  const child = entry({ state: 'needs_you', sessionId: 'child' })
  const own = entry({ state: 'needs_you', sessionId: 's1' })
  expect(needingYou([child, entry()], 's1')).toEqual([child])
  expect(needingYou([child, own], 's1')).toEqual([])
})

// Prevents: "Wake the Mac" taken for a card of the chat, which would hide a sub-agent's
// question beside it.
it('what only the person can do hides nobody else that asks', () => {
  const at = (kind: string, sessionId: string) =>
    entry({ id: kind + sessionId, kind, state: 'needs_you', sessionId })
  const [own, theirs] = [at('action', 's1'), at('question', 'child')]
  expect(ownAction([theirs, own], 's1')).toBe(own)
  expect(needingYou([own, theirs], 's1')).toEqual([theirs])
  // A sub-agent's own is that sub-agent's to open.
  expect(ownAction([at('action', 'child')], 's1')).toBeUndefined()
  expect(needingYou([at('action', 'child')], 's1')).toHaveLength(1)
  // What can be answered here comes first, however long the other waits.
  const approval = at('approval', 'child')
  expect(needingYou([at('action', 'child'), approval], 's1')).toEqual([
    approval,
  ])
})

// Prevents: a sub-agent's question that nobody sees, because its approval is a card here.
it('a question shows although the approval beside it is a card already', () => {
  const asks = (kind: string) =>
    entry({ id: kind, kind, state: 'needs_you', sessionId: 'child' })
  const both = [asks('approval'), asks('question')]
  expect(needingYou(both, 's1')).toEqual([both[0]])
  expect(needingYou(both, 's1', new Set(['child']))).toEqual([both[1]])
})

it('what the running turn started is left to it, and sub-agents to their chips', () => {
  const old = entry({ id: 'old', sinceMs: 1 })
  const asks = entry({ id: 'asks', state: 'needs_you', sinceMs: 9 })
  const mine = entry({ id: 'mine', sinceMs: 9 })
  const agent = entry({ id: 'agent', kind: 'subagent', sinceMs: 1 })
  expect(besideTurn([old, asks, mine, agent], 5)).toEqual([old, asks])
  expect(besideTurn([old, asks, mine, agent])).toEqual([old, asks, mine])
})

// Prevents: a chat that asks the harness every few seconds for as long as a server runs.
it('is read again only for what a ring does not say', () => {
  const list = (unknown: string[], ...entries: WaitingEntry[]) => ({
    entries,
    unknown,
    skewMs: 0,
  })
  expect(readAgainIn(list([], entry()), 0, false)).toBeNull()
  const timer = entry({ kind: 'timer', untilMs: 5_000 })
  expect(readAgainIn(list([], timer), 0, false)).toBe(66_000)
  // A monitor that goes on after its time isn't asked for every second.
  expect(readAgainIn(list([], timer), 600_000, false)).toBe(30_000)
  expect(readAgainIn(list(['commands']), 0, true)).toBe(30_000)
  expect(readAgainIn(list(['subagents']), 0, false)).toBe(30_000)
  expect(readAgainIn(list(['commands', 'servers']), 0, false)).toBeNull()
  // Less and less, then not at all; what has a time of its own still is.
  const tries = [0, 1, 4, 5].map((n) =>
    readAgainIn(list(['subagents']), 0, false, n),
  )
  expect(tries).toEqual([30_000, 60_000, 480_000, null])
  expect(readAgainIn(list([], timer), 600_000, false, 5)).toBeNull()
  expect(readAgainIn(list(['subagents'], timer), 0, false, 5)).toBe(
    readAgainIn(list([], timer), 0, false),
  )
})

// Prevents: a chat that seems to wait for nothing, because the answer said something else.
it('an answer that is no list is a reading that failed', () => {
  for (const answer of [null, {}, { items: 'none' }])
    expect(() => parseWaitingList(answer, 1)).toThrow('no list')
  expect(parseWaitingList({ items: [] }, 1).unknown).toEqual([])
})

it('an answer is read as it is, and a row nobody can read is said', () => {
  const list = parseWaitingList(
    {
      waiting: true,
      now_ms: 1_500,
      items: [
        {
          id: 'command:b1',
          kind: 'command',
          state: 'waiting',
          title: '  ',
          since_ms: 3,
          can_stop: true,
          ask_first: true,
        },
        { id: 'y', kind: 'timer', state: 'a new state' },
        null,
      ],
      unknown: ['commands', 7],
    },
    1_000,
  )
  expect(list.skewMs).toBe(500)
  expect(list.unknown).toEqual(['commands', 'unreadable'])
  expect(uncheckedWords(list.unknown, false)).toBe(
    "Couldn't check part of the list",
  )
  // Asking again would bring the same.
  const again = { ...list, entries: [], unknown: ['unreadable'] }
  expect(readAgainIn(again, 0, false)).toBeNull()
  expect(list.entries).toEqual([
    entry({ id: 'command:b1', title: undefined, sinceMs: 3, askFirst: true }),
  ])
})

it('what could not be checked is said', () => {
  expect(uncheckedWords(['commands'], true)).toBe(
    "Couldn't check background commands",
  )
  // Without a shell worker that would stand in every chat.
  expect(uncheckedWords(['commands', 'servers'], false)).toBeNull()
  expect(uncheckedWords(['subagents'], false)).toBe("Couldn't check sub-agents")
  // Which of them are servers is not worth a sentence.
  expect(uncheckedWords(['servers'], true)).toBeNull()
  // From a newer harness: this page has no name for it, but says so.
  expect(uncheckedWords(['plans', 'servers'], false)).toBe(
    "Couldn't check part of the list",
  )
})
