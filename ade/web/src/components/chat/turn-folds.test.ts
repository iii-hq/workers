import { describe, expect, it } from 'vitest'
import {
  groupTimelineActivities,
  observerActivityRows,
} from '@/components/observer-activity/grouping'
import { createModelTroubles } from '@/lib/model-trouble'
import { clearTurnStartsForTests, noteTurnStart } from '@/lib/turn-starts'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  SystemMessage,
  UserMessage,
} from '@/types/chat'
import { functionCallGroups } from './function-call-groups'
import { mergeThoughtRuns } from './thought-runs'
import {
  type FlatTimelineRow,
  flattenTimelineRows,
  rowEntryIds,
} from './transcript-window'
import { createTurnFolds, type Fold, foldRows, foldView } from './turn-folds'

const ask = (
  id: string,
  second = 0,
  over: Partial<UserMessage> = {},
): UserMessage => ({
  id,
  role: 'user',
  content: id,
  createdAt: second * 1000,
  ...over,
})
const say = (
  id: string,
  second = 0,
  over: Partial<AssistantMessage> = {},
): AssistantMessage => ({
  id,
  role: 'assistant',
  content: id,
  stopReason: 'end',
  createdAt: second * 1000,
  ...over,
})
/** A reply of the claude-code worker, whose steps say `end` as well. */
const EACH_ENDS = 'cc-00000000-0000-4000-8000-000000000000:0'
const step = (id: string, second = 0, content = id) =>
  say(id, second, { stopReason: 'function_call', content })
const call = (
  id: string,
  over: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId: 'garden::water',
  input: {},
  output: {},
  createdAt: 0,
  ...over,
})
const thought = (id: string): Message => ({
  id,
  role: 'thought',
  content: id,
  durationMs: 1,
  createdAt: 0,
})
const notice = (
  id: string,
  over: Partial<SystemMessage> = {},
): SystemMessage => ({
  id,
  role: 'system',
  kind: 'notice',
  content: id,
  createdAt: 0,
  ...over,
})
/** An observer's delivery: the message that wakes the agent and its record. */
const wake = (n: number, second = 0): Message[] => [
  {
    ...ask(`e_fire_obs_${n}`, second),
    content: '[notification] CI: {}',
    notification: true,
  },
  notice(`e_obsfired_obs_${n}`, {
    kind: 'observer-fired',
    observer: {
      observer_id: 'obs',
      target: 'harness::send',
      once: false,
      retired: false,
      fired_at: 0,
    },
  }),
]
/** A row of the harness's turn `turn`. */
const of = (turn: string, step: number, block = 0) =>
  `e_${turn}_${step}_assistant:${block}`

const rowsOf = (messages: Message[]) =>
  flattenTimelineRows(
    mergeThoughtRuns(
      groupTimelineActivities(
        observerActivityRows(functionCallGroups(messages)),
      ),
    ),
  )
const words = (row: FlatTimelineRow) => {
  if (row.kind === 'fold') return `[${row.label}]`
  if (row.kind !== 'activity-group') return row.message.id
  const { kept } = row
  return row.row.items
    .map((item) => item.message.id)
    .filter((id) => !kept || kept.has(id))
    .join('+')
}
type FoldOptions = Partial<Parameters<ReturnType<typeof createTurnFolds>>[1]>
type Options = FoldOptions & { open?: boolean }
const turnFolds = (rows: FlatTimelineRow[], options: FoldOptions = {}) =>
  createTurnFolds()(rows, {
    idle: true,
    keepsInSight: () => false,
    ...options,
  })
/** What the list draws: ids, a batch as `a+b`, a line as `[its label]`. */
const drawn = (
  messages: Message[],
  { open = false, ...options }: Options = {},
) => {
  const rows = rowsOf(messages)
  const view = foldView(turnFolds(rows, options), () => open)
  return foldRows(rows, view).map(words)
}

describe('a finished turn', () => {
  const messages = [
    ask('ask', 0),
    thought('t1'),
    step('note', 2),
    call('c1'),
    call('c2'),
    thought('t2'),
    say('answer', 9),
  ]

  it('is one line between the question and the answer', () => {
    expect(drawn(messages)).toEqual(['ask', '[Worked for 9s]', 'answer'])
  })

  it('shows every step in its place once it is open', () => {
    const plain = rowsOf(messages).map(words)
    const open = drawn(messages, { open: true })
    expect(open).toEqual([plain[0], '[Worked for 9s]', ...plain.slice(1)])
  })

  it('stays as it is while the agent works on it', () => {
    expect(drawn(messages, { idle: false })).toEqual(
      rowsOf(messages).map(words),
    )
    const streaming = say('answer', 9, { streaming: true })
    expect(drawn([...messages.slice(0, -1), streaming])).toContain('c1+c2')
  })

  it('stays folded when the next message is sent', () => {
    expect(drawn([...messages, ask('next')], { idle: false })).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
      'next',
    ])
  })

  it('folds one thought, and draws no line where nothing is hidden', () => {
    expect(drawn([ask('ask'), thought('t'), say('answer', 3)])).toEqual([
      'ask',
      '[Worked for 3s]',
      'answer',
    ])
    expect(drawn([ask('ask'), say('answer', 3)])).toEqual(['ask', 'answer'])
  })

  it('says only "Worked" where nobody knows for how long', () => {
    expect(drawn([call('c1'), say('answer', 9)])).toEqual([
      '[Worked]',
      'answer',
    ])
  })

  it('is not over while the chat rests on an approval', () => {
    const messages = [
      ask('ask'),
      call('c1'),
      step('note'),
      call('x', { pendingApproval: true }),
    ]
    expect(drawn(messages)).toEqual(['ask', 'c1', 'note', 'x'])
  })

  it('has no line without an answer', () => {
    expect(drawn([ask('ask'), call('c1'), call('c2')])).toEqual([
      'ask',
      'c1+c2',
    ])
  })

  it('hides nothing that was said after the last call', () => {
    const picture = {
      ...say('shot', 7),
      content: '',
      pictures: [{ id: 'p', name: 'a.png' } as never],
    }
    expect(
      drawn([ask('ask'), call('c1'), say('one', 6), picture, say('two', 9)]),
    ).toEqual(['ask', '[Worked for 9s]', 'one', 'shot', 'two'])
    expect(
      drawn([
        ask('ask'),
        thought('t1'),
        call('c1'),
        say('one', 6),
        thought('t2'),
        say('two', 9),
      ]),
    ).toEqual(['ask', '[Worked for 9s]', 'one', 't2', 'two'])
  })

  it('takes a reply that was sent back for no answer', () => {
    const nudge = ask('nudge', 0, { validation: true })
    expect(
      drawn([ask('ask'), call('c1'), say('one', 6), nudge, say('two', 9)]),
    ).toEqual(['ask', '[Worked for 9s]', 'two'])
  })

  it.each<[string, Message[]]>([
    ['a call', [step('words', 4), call('c2')]],
    ['words that a call follows', [call('c2'), step('words', 4)]],
    ['words that are not finished', [say('x', 4, { stopReason: undefined })]],
  ])('is not over at %s, though the chat rests', (_, rest) => {
    // The last rows and the notice of a stop come after it does.
    const messages = [ask('ask'), call('c1'), ...rest]
    expect(drawn(messages)).toEqual(rowsOf(messages).map(words))
  })

  it('folds an older one that does not say how its reply ended', () => {
    const old = say('answer', 9, { stopReason: undefined })
    expect(drawn([ask('ask'), call('c1'), old, ask('next')])).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
      'next',
    ])
  })

  it('stays as it is around `/compact`', () => {
    const compact = ask('compact', 0, { command: true })
    const done = notice('k', { kind: 'compaction' })
    expect(drawn([...messages, compact, done], { idle: false })).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
      'compact',
      'k',
    ])
    expect(
      drawn([ask('ask'), call('c1'), compact, call('c2'), say('answer', 9)]),
    ).toEqual(['ask', '[Worked for 9s]', 'compact', 'answer'])
  })
})

describe('work that a message came into the middle of', () => {
  const cut = [
    ask('ask'),
    call('c1'),
    step('note', 2),
    call('c2'),
    step('last note', 4),
    call('c3', { createdAt: 6000 }),
    ask('next', 7),
  ]
  const answered = [...cut, call('c4'), say('answer', 16)]
  /** Counts the lines of a chat as it grows, in one list. */
  const counting = () => {
    const folds = createTurnFolds()
    return (chat: Message[], idle: boolean) =>
      folds(rowsOf(chat), { idle, keepsInSight: () => false }).length
  }

  it('folds with the next answer, all but its last note', () => {
    expect(drawn(answered)).toEqual([
      'ask',
      '[Worked for 6s so far]',
      'last note',
      'next',
      '[Worked for 9s]',
      'answer',
    ])
  })

  it('is open until that answer is there', () => {
    for (const idle of [true, false]) {
      expect(drawn(cut, { idle })).toEqual(rowsOf(cut).map(words))
      const atWork = [...cut, call('c4'), step('on it', 9), call('c5')]
      expect(drawn(atWork, { idle })).toEqual(rowsOf(atWork).map(words))
    }
    const all = rowsOf(answered).map(words)
    expect(drawn(answered, { idle: false })).toEqual(all)
    const failed = notice('failure', { kind: 'turn-failure' })
    expect(drawn([...answered, failed])).toEqual([...all, 'failure'])
    // Neither is a turn that was stopped.
    const stopped = [...cut, call('c4'), notice('e_t1_0_stopped'), ask('go on')]
    expect(drawn(stopped)).toEqual([
      ...rowsOf(cut).map(words),
      '[Stopped]',
      'go on',
    ])
  })

  it('folds every piece above the answer, also one without a word', () => {
    const chat = [
      ...cut,
      call('c4', { createdAt: 9000 }),
      ask('third', 10),
      ask('fourth', 11),
      call('c5'),
      say('answer', 16),
    ]
    expect(drawn(chat)).toEqual([
      'ask',
      '[Worked for 6s so far]',
      'last note',
      'next',
      '[Worked for 2s so far]',
      'third',
      'fourth',
      '[Worked for 5s]',
      'answer',
    ])
  })

  it('has no line where the agent had not begun', () => {
    const told = notice('told', { kind: 'model-note' })
    const chat = [ask('ask'), told, ask('next', 7), say('answer', 9)]
    expect(drawn(chat)).toEqual(['ask', 'told', 'next', 'answer'])
    // Unless it was stopped before it could.
    chat[1] = notice('e_t1_0_stopped')
    expect(drawn(chat)).toEqual(['ask', '[Stopped]', 'next', 'answer'])
  })

  it('stays folded once it was, whatever comes below', () => {
    const count = counting()
    expect(count(cut, false)).toBe(0)
    expect(count(answered, true)).toBe(2)
    // The chat is busy a moment before the new message is there.
    expect(count(answered, false)).toBe(1)
    // The answer was none after all.
    expect(count([...answered, call('c5')], false)).toBe(1)
  })

  it('does not fold at once what went on after its answer', () => {
    const count = counting()
    const done = [ask('ask'), call('c1'), say('answer', 3)]
    expect(count(done, true)).toBe(1)
    expect(count([...done, call('c2'), ask('next')], false)).toBe(0)
  })

  it('keeps what needs the person, and every answer in it', () => {
    const chat = [
      ask('ask'),
      say('cc_1:0', 1),
      call('cc_2:0'),
      call('waits', { pendingApproval: true }),
      call('runs', { running: true }),
      call('asks', { functionId: 'harness::ask' }),
      step('last note', 4),
      call('failed'),
      call('c1'),
      ask('next', 7),
      say('answer', 9),
    ]
    const rows = rowsOf(chat)
    const [fold] = turnFolds(rows, {
      keepsInSight: ({ id }) => id === 'failed',
    })
    expect([...fold.hidden]).toEqual(['cc_2:0', 'c1'])
  })

  it('keeps a step whose call never came, which is its last note', () => {
    const chat = [ask('ask'), call('c1'), step('note', 4), ask('next', 5)]
    expect(drawn([...chat, say('answer', 9)])).toEqual([
      'ask',
      '[Worked for 4s so far]',
      'note',
      'next',
      'answer',
    ])
  })

  it('says "so far" once in a turn of several parts', () => {
    const chat = [
      ask('ask'),
      call(of('t1', 0)),
      ask('into it', 3),
      call(of('t1', 1), { createdAt: 5000 }),
      ask('next', 20),
      say(of('t2', 0), 29),
    ]
    expect(drawn(chat)).toEqual([
      'ask',
      '[Worked for 5s so far]',
      'into it',
      '[Continued for 2s]',
      'next',
      of('t2', 0),
    ])
  })

  it('says only "Worked so far" where nobody knows for how long', () => {
    const chat = [ask('ask', 0, { createdAt: undefined }), ...answered.slice(1)]
    expect(drawn(chat)[1]).toBe('[Worked so far]')
  })
})

describe('what is never behind the line', () => {
  const shown = (kept: Message, options?: Options) =>
    drawn([ask('ask'), call('c1'), kept, call('c2'), say('answer', 9)], options)

  it.each<[string, FunctionCallMessage]>([
    ['an approval', call('x', { pendingApproval: true })],
    ['a call that runs', call('x', { running: true })],
    ['a question', call('x', { functionId: 'harness::ask' })],
    [
      'a folder to choose',
      call('x', { functionId: 'ade::working-directory::propose' }),
    ],
  ])('keeps %s out of a batch of others', (_, kept) => {
    expect(shown(kept)).toEqual(['ask', '[Worked for 9s]', 'x', 'answer'])
  })

  it('keeps a call the list wants to have in sight', () => {
    const keepsInSight = (c: FunctionCallMessage) => c.id === 'x'
    expect(shown(call('x'), { keepsInSight })).toEqual([
      'ask',
      '[Worked for 9s]',
      'x',
      'answer',
    ])
  })

  it.each<[string, Message]>([
    ['a picture', step('x', 0, '![After](/tmp/after.png)')],
    [
      'a picture of the agent',
      { ...step('x'), pictures: [{ id: 'p', name: 'a.png' } as never] },
    ],
    ['a notice', notice('x')],
    ['a question in words', step('x', 0, 'Is the API v2? Or **v3?**')],
    ['a question in Chinese', step('x', 0, '可以合并吗？')],
    ['a question in Arabic', step('x', 0, 'هل أدمجه الآن؟')],
    [
      'a link to a stored file',
      step('x', 0, 'Here is [it](iii://storage/out/report.pdf).'),
    ],
    ['another harness', notice('x', { kind: 'harness-switch' })],
  ])('keeps %s', (_, kept) => {
    expect(shown(kept)).toEqual(['ask', '[Worked for 9s]', 'x', 'answer'])
  })

  it.each<[string, Message]>([
    ['the checklist', notice('c0:checklist')],
    ['a link to a page', step('x', 0, 'Read [this](https://example.com).')],
    ['a link to a line', step('x', 0, 'It is in [a.ts](/repo/a.ts:12).')],
    ['the file it is at', step('x', 0, 'Updated [a.ts](/repo/a.ts), next one')],
    ['what the model was told', notice('x', { kind: 'model-note' })],
    ['a nudge of the harness', ask('x', 0, { validation: true })],
  ])('takes %s for a step', (_, hidden) => {
    expect(shown(hidden)).toEqual(['ask', '[Worked for 9s]', 'answer'])
  })

  it('keeps a longer reply that links to a file, and no progress note', () => {
    const rest = 'It has all the steps in it. '.repeat(7)
    const longer = step('longer', 6, rest.repeat(3))
    const chat = (x: string) =>
      drawn([
        ask('ask'),
        step('x', 5, x),
        call('c1'),
        longer,
        call('c2'),
        say('answer', 9),
      ])
    expect(chat(`Wrote [the plan](docs/plan.md). ${rest}`)).toContain('x')
    expect(chat(`It is in [a.ts](/repo/a.ts:12). ${rest}`)).not.toContain('x')
    expect(chat(`I'm writing [the plan](docs/plan.md). ${rest}`)).not.toContain(
      'x',
    )
  })

  it('keeps the words that lead up to a question', () => {
    expect(
      drawn([
        ask('ask'),
        call('c1'),
        step('which'),
        call('question', { functionId: 'harness::ask' }),
        say('answer', 9),
      ]),
    ).toEqual(['ask', '[Worked for 9s]', 'which', 'question', 'answer'])
  })

  it('keeps the long answer before a short sign-off', () => {
    const long = step('long', 5, 'Closed the ones that were fixed. '.repeat(8))
    expect(
      drawn([
        ask('ask'),
        call('c1'),
        long,
        call('watch', { functionId: 'github::pr::watch' }),
        say('answer', 9, { content: 'Watching #12.' }),
      ]),
    ).toEqual(['ask', '[Worked for 9s]', 'long', 'answer'])
    const table = step('table', 5, '| a |\n| - |\n| 1 |')
    expect(
      drawn([ask('ask'), table, call('c1'), call('c2'), say('answer', 9)]),
    ).toEqual(['ask', '[Worked for 9s]', 'table', 'answer'])
  })

  it('keeps only the newest of several compactions, and needs more to fold', () => {
    const compaction = (id: string) => notice(id, { kind: 'compaction' })
    const [one, two] = [compaction('k1'), compaction('k2')]
    expect(drawn([ask('ask'), one, call('c1'), two, say('answer', 9)])).toEqual(
      ['ask', '[Worked for 9s]', 'k2', 'answer'],
    )
    expect(drawn([ask('ask'), one, two, say('answer', 9)])).toEqual([
      'ask',
      'k1',
      'k2',
      'answer',
    ])
  })
})

describe('a turn that did not go well', () => {
  const failure = notice('x', { kind: 'turn-failure' })
  const stop = notice('e_t1_stopped', { createdAt: 99_000 })
  const stopped = [
    ask('ask'),
    call('c1', { createdAt: 4000 }),
    step('words', 5),
    call('c2', { createdAt: 9000 }),
    stop,
  ]

  it('stays open when it failed and is the last, its error always in sight', () => {
    const messages = [ask('ask'), call('c1'), say('answer', 9), failure]
    expect(drawn(messages)).toEqual(['ask', 'c1', 'answer', 'x'])
    expect(drawn([...messages, ask('next', 20)])).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
      'x',
      'next',
    ])
  })

  it('folds a turn that failed before it said a word', () => {
    const messages = [ask('ask'), call('c1'), failure, ask('next', 20)]
    const [first, line, ...rest] = drawn(messages)
    expect([first, ...rest]).toEqual(['ask', 'x', 'next'])
    expect(line).toMatch(/^\[Worked(?! so far)/)
  })

  it('is no failed turn once it was tried again', () => {
    const again = [
      ask('ask'),
      call('c1'),
      failure,
      call('c2'),
      say('answer', 9),
    ]
    expect(drawn(again)).toEqual(['ask', '[Worked for 9s]', 'x', 'answer'])
    // Nor while that second try is at work under a message.
    const folds = createTurnFolds()
    const count = (chat: Message[], idle: boolean) =>
      folds(rowsOf(chat), { idle, keepsInSight: () => false }).length
    expect(count([ask('ask'), call('c1'), failure, call('c2')], false)).toBe(0)
    expect(
      count(
        [ask('ask'), call('c1'), failure, call('c2'), ask('next', 20)],
        false,
      ),
    ).toBe(0)
  })

  it('takes the error above its work for the turn before', () => {
    const chat = [ask('next', 1), failure, call('c1'), say('answer', 9)]
    expect(drawn(chat)).toEqual(['next', '[Worked for 8s]', 'x', 'answer'])
  })

  it('folds what the agent only tidied up after its answer', () => {
    const answer = say('e_t1_1:0', 9)
    expect(drawn([ask('ask'), call('c1'), answer, call('c2')])).toEqual([
      'ask',
      '[Worked for 9s]',
      'e_t1_1:0',
    ])
    const waits = call('c2', { pendingApproval: true })
    expect(drawn([ask('ask'), call('c1'), answer, waits])).toContain('c1')
    const runs = call('c2', { running: true })
    expect(drawn([ask('ask'), call('c1'), answer, runs])).toContain('c1')
  })

  it('takes a spell of trouble it got over behind the line, as a step', () => {
    const attempt = notice('r', { recovery: { status: 'recovering' } })
    const turn = [ask('ask'), attempt, call('c1'), say('answer', 9)]
    const idle = { working: false, carriesOnAt: null }
    expect(drawn(createModelTroubles()(turn, idle))).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
    ])
    // A try that failed on the way, and the next one got through: a step too.
    const both = createModelTroubles()([failure, attempt, turn[3]], idle)
    expect(drawn([ask('ask'), call('c1'), ...both])).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
    ])
  })

  it('keeps the trouble in sight that is there now, or that a turn ended on', () => {
    const attempt = notice('r', { recovery: { status: 'recovering' } })
    const idle = { working: false, carriesOnAt: null }
    const steps = [ask('ask'), call('c1'), say('answer', 9)]
    // It still tries.
    const trying = createModelTroubles()([ask('ask'), call('c1'), attempt], {
      ...idle,
      working: true,
    })
    expect(drawn(trying, { idle: false })).toEqual(['ask', 'c1', 'r'])
    // The last turn gave up.
    const [failed] = createModelTroubles()([failure], idle)
    expect(drawn([...steps, failed])).toEqual(['ask', 'c1', 'answer', 'x'])
    // The person wrote again, which gets over it. The turn still ended on it.
    const later = createModelTroubles()([...steps, failure, ask('again')], idle)
    expect(drawn(later)).toEqual([
      'ask',
      '[Worked for 9s]',
      'answer',
      'x',
      'again',
    ])
  })

  it('stays open when it was stopped and is the last', () => {
    expect(drawn(stopped)).toEqual(['ask', 'c1', 'words', 'c2', 'e_t1_stopped'])
  })

  it('says that it was stopped once the chat went on', () => {
    expect(drawn([...stopped, ask('next')], { idle: false })).toEqual([
      'ask',
      '[Stopped after 9s]',
      'words',
      'next',
    ])
    expect(
      drawn([ask('ask'), thought('t'), stop, ask('next')]).slice(1, 2),
    ).toEqual(['[Stopped]'])
  })
})

describe('several stretches', () => {
  it('gives an event its own line under it, and hides no answer', () => {
    const messages = [
      ask('ask'),
      call('c1'),
      say('first', 5),
      ...wake(1, 60),
      call('c2'),
      say('second', 67),
    ]
    expect(drawn(messages)).toEqual([
      'ask',
      '[Worked for 5s]',
      'first',
      'e_obsfired_obs_1',
      '[Worked for 7s]',
      'second',
    ])
  })

  it('counts from the message that was sent into a turn that ran again', () => {
    const [t, begun] = ['t_again', 0]
    noteTurnStart(t, begun)
    const messages = [
      call(`e_${t}_0_assistant:0`),
      ask('also', 10),
      call(`e_${t}_1_assistant:0`),
      say(`e_${t}_2_assistant:0`, 30),
    ]
    expect(drawn(messages)).toEqual([
      '[Worked for 30s]',
      'also',
      '[Continued for 20s]',
      messages[3].id,
    ])
    clearTurnStartsForTests()
  })

  it('looks for a picture once, however many brackets open', () => {
    const open = step('open', 3, `${'!['.repeat(50_000)} and no end`)
    const chat = [ask('ask'), call('c1'), open, call('c2'), say('answer', 9)]
    const before = performance.now()
    // It is by far the longest reply, so it stays.
    expect(drawn(chat)).toEqual(['ask', '[Worked for 9s]', 'open', 'answer'])
    expect(performance.now() - before).toBeLessThan(500)
  })

  it('splits a turn at a message sent into it, with the whole time on top', () => {
    const messages = [
      ask('ask', 0),
      call(of('t1', 0)),
      ask('also', 10),
      call(of('t1', 1)),
      say(of('t1', 2), 30),
    ]
    expect(drawn(messages)).toEqual([
      'ask',
      '[Worked for 30s]',
      'also',
      '[Continued for 20s]',
      of('t1', 2),
    ])
  })

  it('keeps the last words above every message sent into it, however short', () => {
    const chat = [
      ask('ask', 0),
      step(of('t1', 0), 2, 'Looking.'),
      call(of('t1', 0, 1)),
      step(of('t1', 1), 5, "I'll rename it to main unless you object"),
      call(of('t1', 1, 1)),
      ask('NO', 10),
      step(of('t1', 2), 12, 'Fine, it stays.'),
      ask('thanks', 14),
      step(of('t1', 3), 16, 'One more look.'),
      call(of('t1', 3, 1)),
      say(of('t1', 4), 30),
    ]
    expect(drawn(chat)).toEqual([
      'ask',
      '[Worked for 30s]',
      of('t1', 1),
      'NO',
      of('t1', 2),
      'thanks',
      '[Continued for 16s]',
      of('t1', 4),
    ])
  })

  it('leaves the turn alone while nobody knows whether a message is for it', () => {
    const running = [ask('ask'), call('c1'), step('note'), call('c2')]
    expect(drawn([...running, ask('also')], { idle: false })).toContain('c1')
  })

  it('starts nothing new at an event that lands in a running turn', () => {
    expect(
      drawn([
        ask('ask', 0),
        call(of('t1', 0)),
        ...wake(1, 10),
        call(of('t1', 1)),
        say(of('t1', 2), 30),
      ]),
    ).toEqual(['ask', '[Worked for 30s]', 'e_obsfired_obs_1', of('t1', 2)])
  })

  it('keeps an answer when an event lands as the agent finishes', () => {
    const chat = (stopReason: 'end' | 'function_call') => [
      ask('ask', 0),
      call(of('t1', 0)),
      say(of('t1', 1), 5, { content: 'All green.', stopReason }),
      ...wake(1, 5),
      call(of('t1', 2)),
      say(of('t1', 3), 30),
    ]
    expect(drawn(chat('end'))).toEqual([
      'ask',
      '[Worked for 30s]',
      of('t1', 1),
      'e_obsfired_obs_1',
      of('t1', 3),
    ])
    expect(drawn(chat('function_call'))).not.toContain(of('t1', 1))
  })

  describe('without a message of the person', () => {
    /** Claude Code's entries name no turn. */
    const cc = (n: number, block = 0) => `cc_msg_${n}:${block}`
    const woke = (id: string, second: number) =>
      notice(id, { content: 'A task ended', createdAt: second * 1000 })

    it.each([
      ['wakes', 'e_idem_cc_wake_0b1c-9f'],
      ['is clicked at on a surface', 'e_idem_a2ui-action-7'],
      ['takes a notice from the queue', 'e_q_1f'],
      ['is sent one without a key', `e_${'0a'.repeat(16)}`],
    ])('has an answer and a line each time it %s', (_, id) => {
      expect(
        drawn([
          ask('ask', 0),
          call(cc(1, 1)),
          say(cc(2), 5),
          woke(`${id}`, 60),
          call(cc(3, 1)),
          say(cc(4), 67),
          woke(id.replace(/.$/, 'b'), 100),
          call(cc(5, 1)),
          say(cc(6), 109),
        ]),
      ).toEqual([
        'ask',
        '[Worked for 5s]',
        cc(2),
        id,
        '[Worked for 7s]',
        cc(4),
        id.replace(/.$/, 'b'),
        '[Worked for 9s]',
        cc(6),
      ])
    })

    it.each([
      ['a message of another session', 'e_idem_cc_peer_1'],
      ['an observer that lost its events', 'e_claimfail_sub_1'],
      ['a condition that failed', 'e_condfail_sub_1'],
    ])('has a line of its own for %s', (_, id) => {
      const told = ask(id, 60, { notification: true })
      expect(
        drawn([
          ask('ask', 0),
          call('c1'),
          say('one', 5),
          told,
          call('c2'),
          say('two', 67),
        ]),
      ).toEqual(['ask', '[Worked for 5s]', 'one', id, '[Worked for 7s]', 'two'])
    })

    it('has one for what an agent says between its turns', () => {
      expect(
        drawn([
          ask('ask', 0),
          call(of('t1', 0)),
          say(of('t1', 1), 5),
          call(of('t1_after', 0)),
          say(of('t1_after', 1), 50),
        ]),
      ).toEqual([
        'ask',
        '[Worked for 5s]',
        of('t1', 1),
        '[Worked]',
        of('t1_after', 1),
      ])
    })

    it.each<[string, Message[]]>([
      ['nothing', []],
      ['a thought', [thought('t')]],
      ['a notice that was only written down', [notice('cc_n_1_a')]],
      ['a note for the model', [notice('n', { kind: 'model-note' })]],
    ])('keeps every answer when it goes on after %s', (_, between) => {
      const chat = [
        ask('ask', 0),
        call(cc(1, 1)),
        say(cc(2), 5),
        ...between,
        call(cc(3, 1)),
        say(cc(4), 30),
      ]
      expect(drawn(chat)).toContain(cc(2))
      expect(drawn(chat)).toContain(cc(4))
      expect(drawn(chat)).not.toContain(cc(1, 1))
    })

    it('knows a step by its own call, whatever it says of its end', () => {
      const same = [say(cc(1, 0), 1), call(cc(1, 1)), say(cc(2), 9)]
      expect(drawn([ask('ask', 0), ...same])).toEqual([
        'ask',
        '[Worked for 9s]',
        cc(2),
      ])
      // An imported chat: each block is an entry, and each entry an end.
      const imported = [say(EACH_ENDS, 1), call('c1'), say('two', 9)]
      expect(drawn([ask('ask', 0), ...imported])).toEqual([
        'ask',
        '[Worked for 9s]',
        'two',
      ])
      const noted = [say(EACH_ENDS, 1), notice('n'), ...imported.slice(1)]
      expect(drawn([ask('ask', 0), ...noted])).toContain(EACH_ENDS)
      // Whose ids nobody has written down is believed: no answer may hide.
      const unknown = [say('one', 1), ...imported.slice(1)]
      expect(drawn([ask('ask', 0), ...unknown])).toContain('one')
    })

    it('believes an end where the chat tells its steps apart', () => {
      const chat = [
        ask('ask', 0),
        say(EACH_ENDS, 1),
        call('c1'),
        say('two', 9),
        ask('next', 20),
      ]
      const folds = createTurnFolds()
      const hides = (...more: Message[]) =>
        folds(rowsOf([...chat, ...more]), {
          idle: true,
          keepsInSight: () => false,
        })[0].hidden.has(EACH_ENDS)
      expect(hides(say('three', 21))).toBe(true)
      // A step anywhere in it that says so, also one that comes later.
      const told = [step('note', 21), call('c2'), say('three', 29)]
      expect(hides(...told)).toBe(false)
      // A call without words says nothing about how its replies end.
      const silent = say('blank', 21, {
        content: '',
        stopReason: 'function_call',
      })
      expect(hides(silent, call('c2'), say('three', 29))).toBe(true)
    })

    it('keeps two replies that ended one after the other', () => {
      const chat = [
        ask('ask', 0),
        call('c1'),
        say('one', 5),
        say('two', 6),
        call('c2'),
        say('three', 9),
      ]
      expect(drawn(chat)).toContain('one')
      expect(drawn(chat)).toContain('two')
    })
  })

  it('waits for the agent when a message lands as it finishes', () => {
    const folds = createTurnFolds()
    const at = (idle: boolean, ...messages: Message[]) =>
      folds(rowsOf(messages), { idle, keepsInSight: () => false }).length
    const first = [
      ask('ask', 0),
      call(of('t1', 0)),
      say(of('t1', 1), 5, { content: 'All green.' }),
    ]
    const also = ask('also', 5)
    expect(at(false, ...first.slice(0, 2))).toBe(0)
    expect(at(false, ...first)).toBe(0)
    // It can be for this turn, or begin the next one.
    expect(at(false, ...first, also)).toBe(0)
    expect(at(false, ...first, also, call(of('t1', 2)))).toBe(0)
    expect(at(false, ...first, also, call(of('t2', 0)))).toBe(1)
  })

  it('stays folded under a new message once it had come to rest', () => {
    const folds = createTurnFolds()
    const at = (idle: boolean, ...messages: Message[]) =>
      folds(rowsOf(messages), { idle, keepsInSight: () => false }).length
    const first = [ask('ask', 0), call(of('t1', 0)), say(of('t1', 1), 5)]
    expect(at(false, ...first.slice(0, 2))).toBe(0)
    expect(at(true, ...first)).toBe(1)
    expect(at(false, ...first, ask('next'))).toBe(1)
  })

  it('measures no turn that was run again from the message of the first try', () => {
    expect(
      drawn([
        ask('ask', 0),
        call(of('t1', 0)),
        say(of('t1', 1), 5),
        call(of('t2', 0)),
        say(of('t2', 1), 50),
      ]),
    ).toEqual(['ask', '[Worked for 5s]', of('t1', 1), '[Worked]', of('t2', 1)])
  })
})

it('marks the rows of a fold that just closed, and names what stays', () => {
  const rows = rowsOf([
    ask('ask'),
    step('note'),
    call('c1'),
    call('x', { pendingApproval: true }),
    say('answer', 9),
  ])
  const closing = foldRows(
    rows,
    foldView(
      turnFolds(rows),
      () => false,
      () => true,
    ),
  )
  const leaving = closing.filter((row) => 'leaving' in row && row.leaving)
  expect(leaving.map(({ key }) => key)).toEqual(['note'])
  expect(closing[1]).toMatchObject({ kind: 'fold', open: false })
  expect(closing[3]).toMatchObject({ kept: new Set(['x']) })
  // It shows only that one, whoever asks.
  expect(rowEntryIds(closing[3])).toEqual(['x'])
})

describe('a fold behind another one', () => {
  const rows = rowsOf([ask('ask'), call('c1'), say('one'), say('two')])
  const fold = (key: string, anchor: string, ...hidden: string[]): Fold => ({
    key,
    label: key,
    anchor,
    hidden: new Set(hidden),
  })
  const inner = fold('inner', 'c1', 'c1')
  const outer = fold('outer', 'c1', 'c1', 'one')
  const lines = (...open: string[]) =>
    foldRows(
      rows,
      foldView([outer, inner], (key) => open.includes(key)),
    ).map(words)

  it('has no line of its own until that one is open', () => {
    expect(lines()).toEqual(['ask', '[outer]', 'two'])
    expect(lines('inner')).toEqual(['ask', '[outer]', 'two'])
    expect(lines('outer')).toEqual(['ask', '[outer]', '[inner]', 'one', 'two'])
  })
})

describe('on every word of a reply', () => {
  const past = [ask('ask'), thought('t1'), call('c1'), say('answer', 9)]
  const live = (content: string) =>
    rowsOf([
      ...past,
      ask('next'),
      say('live', 12, { content, streaming: true }),
    ])

  it('hands out the same folds, and reads no finished turn again', () => {
    const folds = createTurnFolds()
    let asked = 0
    const keepsInSight = () => {
      asked++
      return false
    }
    const options = { idle: false, keepsInSight }
    const before = folds(live('Wa'), options)
    expect(before).toHaveLength(1)
    expect(folds(live('Water'), options)).toBe(before)
    expect(asked).toBe(1)
    // A shell ended, say: what stays in sight can be something else now.
    const after = folds(live('Water'), {
      idle: false,
      keepsInSight: () => true,
    })
    expect(after).not.toBe(before)
    expect(after[0].hidden.has('c1')).toBe(false)
  })
})

describe('the key of a line', () => {
  const keys = (messages: Message[]) =>
    turnFolds(rowsOf(messages)).map(({ key }) => key)
  const turn = [
    ask('ask'),
    call(of('t1', 0)),
    ask('also'),
    call(of('t1', 1)),
    say(of('t1', 2)),
  ]

  it('is the turn, whatever part of it is loaded', () => {
    expect(keys(turn)).toEqual(['turn:t1', 'turn:t1:also'])
    expect(keys([call(of('t1', 1)), say(of('t1', 2))])).toEqual(['turn:t1'])
  })

  it('is the message that began it where the turn has no name', () => {
    expect(keys([ask('ask'), call('c1'), say('answer')])).toEqual(['turn:ask'])
  })
})
