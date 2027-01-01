import { describe, expect, it } from 'vitest'
import { parseAskEntry } from '@/lib/backend/ask-entries'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  type AskNeed,
  alwaysOptions,
  askNeedKey,
  denialOf,
  type Need,
  needMarks,
  needShape,
  needsOf,
  needWords,
} from './needs-you'

const call = (
  over: Partial<FunctionCallMessage> = {},
  id = 'm1',
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId: 'shell::exec',
  input: { command: 'npm', args: ['test'] },
  functionCallId: `fc-${id}`,
  sessionId: 's',
  pendingApproval: true,
  pendingAt: 10,
  createdAt: 1,
  ...over,
})
const held = (over?: Partial<FunctionCallMessage>): Need =>
  needsOf([call(over)], [], new Map())[0]

const ask = (over: object = {}, question: object = {}): AskNeed => {
  const entry = parseAskEntry({
    session_id: 's',
    question_id: 'q',
    state: 'open',
    asked_at: 5,
    questions: [
      {
        header: 'Permission',
        question: 'May Claude Code run npm test?',
        options: ['Allow once', 'Allow always', 'Deny'].map((label) => ({
          label,
        })),
        ...question,
      },
    ],
    permission: {
      kind: 'shell',
      kind_label: 'Bash command',
      plain: 'run npm test',
      details: { command: 'npm test' },
      choices: [
        { label: 'Allow once', kind: 'allow_once' },
        {
          label: 'Allow always',
          kind: 'allow_always',
          scope: 'project',
          rule: { text: 'Bash(npm test:*)', plain: 'npm test, any arguments' },
        },
        { label: 'Deny', kind: 'deny' },
      ],
    },
    ...over,
  })
  if (!entry) throw new Error('not a card')
  return { kind: 'ask', key: askNeedKey(entry), entry, askedAt: 5 }
}

describe('needsOf', () => {
  it('lists what waits, the oldest first, and nothing that is over', () => {
    const settled = { ...ask().entry, questionId: 'old', state: 'answered' }
    const needs = needsOf(
      [
        call({}, 'm1'),
        call({ pendingApproval: undefined }, 'm2'),
        { id: 'u', role: 'user', content: 'hi', createdAt: 1 } as Message,
      ],
      [ask().entry, settled as AskNeed['entry']],
      new Map([['q', 'row']]),
    )
    expect(needs.map((need) => [need.kind, need.messageId])).toEqual([
      ['ask', 'row'],
      ['call', 'm1'],
    ])
  })

  it('makes a call that is held again another request', () => {
    expect(held({ pendingAt: 10 }).key).not.toBe(held({ pendingAt: 11 }).key)
  })
})

describe('needWords', () => {
  it('names a function it knows nothing about by its id', () => {
    expect(
      needWords(held({ functionId: 'notes::purge', input: {} })),
    ).toMatchObject({
      title: 'Run notes::purge',
      kind: 'Permission · Function',
    })
  })

  it('never shows part of a command as if it was all of it', () => {
    const long = `echo ${'a'.repeat(80)} && rm -rf /`
    for (const command of [long, 'echo ok\nrm -rf /']) {
      const words = needWords(held({ input: { command } }))
      expect(words.title).toBe('Run a command')
      expect(words.object).toBe('the command')
    }
  })
})

describe('needMarks', () => {
  it('warns about a function that is not known to only read', () => {
    expect(needMarks(held())).toMatchObject([{ tone: 'caution' }])
  })
})

describe('denialOf', () => {
  it('sends the words with the denial when the request takes them', () => {
    expect(denialOf(held(), 'Use staging').with).toBe('decision')
    expect(denialOf(ask(), 'Use staging').with).toBe('decision')
  })

  // The harness reads words that are a label as that choice.
  it.each(['Allow once', ' allow ONCE. ', 'Allow always!', 'Deny'])(
    'never sends "%s" as the words of a card that has that answer',
    (reason) => {
      expect(denialOf(ask(), reason).with).toBe('message')
    },
  )

  it('denies first and writes after when the card takes no words', () => {
    const need = ask({}, { free_text: false })
    expect(denialOf(need, 'Use staging').with).toBe('message')
  })
})

describe('alwaysOptions', () => {
  it('says that a function is allowed with any arguments', () => {
    expect(alwaysOptions(held({ namespace: 'laptop' }))).toMatchObject([
      {
        rule: 'shell::exec',
        where: 'This conversation',
        plain: 'Every later call, with any arguments, in namespace laptop',
      },
    ])
    expect(alwaysOptions(held(), 'Docs reader')[0].where).toBe(
      'Sub-agent · Docs reader',
    )
  })

  it('sends the card’s own label and shows the rule it writes', () => {
    expect(alwaysOptions(ask())).toMatchObject([
      {
        value: 'Allow always',
        where: 'This project',
        rule: 'Bash(npm test:*)',
        plain: 'npm test, any arguments',
      },
    ])
  })

  it('offers nothing for a folder that is asked for each time', () => {
    const folder = (onceOnly: boolean) =>
      held({
        filesystemAccess: { requestedRoot: '/data', onceOnly },
      } as Partial<FunctionCallMessage>)
    expect(needShape(folder(true))).toBe('folder')
    expect(alwaysOptions(folder(true))).toEqual([])
    expect(alwaysOptions(folder(false)).map((o) => o.value)).toEqual([
      'session',
      'always',
    ])
  })
})
