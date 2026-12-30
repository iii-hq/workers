import { describe, expect, it } from 'vitest'
import { callFailed } from '@/components/function-call/call-failed'
import type { ChatDetail } from '@/lib/chat-detail'
import { createModelTroubles } from '@/lib/model-trouble'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  SystemMessage,
  UserMessage,
} from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { timelineRows, withWholeBatchKeys } from './batch-keys'
import {
  callFactsReader,
  chatAtDetail,
  createWiderFolds,
  type DetailContext,
  hiddenActivity,
  needsResult,
} from './detail-level'
import { flattenTimelineRows } from './transcript-window'
import { createTurnFolds, type Fold } from './turn-folds'

const LEVELS: ChatDetail[] = [
  'all',
  'fold',
  'hide-successful',
  'hide-all',
  'zen',
]
const NONE: ReadonlySet<never> = new Set()
const unread = {
  id: 'unread',
  role: 'function-call',
  functionId: 'shell::exec',
  input: undefined,
  unloaded: true,
  createdAt: 0,
} satisfies FunctionCallMessage

const ask = (id: string, over: Partial<UserMessage> = {}): UserMessage => ({
  id,
  role: 'user',
  content: id,
  createdAt: 0,
  ...over,
})
const say = (
  id: string,
  over: Partial<AssistantMessage> = {},
): AssistantMessage => ({
  id,
  role: 'assistant',
  content: id,
  createdAt: 0,
  ...over,
})
const step = (id: string) => say(id, { stopReason: 'function_call' })
const call = (
  id: string,
  over: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionCallId: `fc-${id}`,
  functionId: 'garden::water',
  input: {},
  output: { content: [], details: {} },
  createdAt: 0,
  ...over,
})
const command = (id: string, details: unknown) =>
  call(id, {
    functionId: 'shell::exec',
    output: { content: [{ type: 'text', text: '' }], details },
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
  content: id,
  createdAt: 0,
  ...over,
})
const failed = { error: { kind: 'function_error', message: 'boom' } }
const renderer = (over: Partial<FunctionCallRenderer>): FunctionCallRenderer =>
  ({
    id: 'test',
    isMatch: () => true,
    tryRender: () => 'card',
    ...over,
  }) as FunctionCallRenderer

function view(
  messages: Message[],
  detail: ChatDetail,
  over: Partial<DetailContext> = {},
  renderers: FunctionCallRenderer[] = [],
) {
  return chatAtDetail(messages, detail, {
    factsOf: callFactsReader(renderers),
    turnActive: false,
    awaitingQuestionIds: NONE,
    liveBackgroundCalls: NONE,
    asked: NONE,
    opened: NONE,
    ...over,
  })
}
/** The ids drawn, a turn's marker as `+N`. */
const drawn = (...args: Parameters<typeof view>) => {
  const { messages, steps } = view(...args)
  return messages
    .map(({ id }) => (steps.has(id) ? `+${steps.get(id)?.count}` : id))
    .join(' ')
}

it('shows at every level that the agent waits for the person in its browser', () => {
  const waits = call('waits', {
    functionId: 'browser::handoff',
    running: true,
    output: undefined,
  })
  for (const detail of ['hide-successful', 'hide-all', 'zen'] as const) {
    const at = (last: FunctionCallMessage) =>
      drawn([ask('ask'), call('c1'), last], detail, { turnActive: true })
    expect(at(waits)).toContain('waits')
    expect(at({ ...waits, running: false, output: {} })).not.toContain('waits')
  }
})

describe('a finished turn', () => {
  const messages = [
    ask('ask'),
    thought('think'),
    step('update'),
    call('ok'),
    call('bad', { output: failed }),
    say('reply', { stopReason: 'end' }),
  ]

  it('leaves out nothing at "all", nor where only finished turns fold', () => {
    for (const detail of ['all', 'fold'] as const)
      expect(view(messages, detail).messages).toBe(messages)
  })

  it.each([
    ['hide-successful', 'ask +1 think update bad reply'],
    ['hide-all', 'ask +1 think update bad reply'],
    ['zen', 'ask +3 bad reply'],
  ] as const)('at %s', (detail, expected) => {
    expect(drawn(messages, detail)).toBe(expected)
  })

  it('leaves no marker where nothing is hidden', () => {
    expect(drawn([ask('ask'), say('reply')], 'zen')).toBe('ask reply')
  })
})

describe('what is never hidden', () => {
  it.each(LEVELS)('at %s', (detail) => {
    const cases: [FunctionCallMessage, Partial<DetailContext>?][] = [
      [call('held', { pendingApproval: true, running: true })],
      [call('question', { functionId: 'harness::ask' })],
      [call('waits'), { awaitingQuestionIds: new Set(['waits']) }],
      [call('folder', { functionId: 'ade::working-directory::propose' })],
      [call('error', { output: failed })],
      [command('exit', { exit_code: 3 })],
      [command('signal', { exit_code: null })],
      [command('timeout', { exit_code: 0, timed_out: true })],
      [call('flagged', { unloaded: true, failed: true, output: undefined })],
      [unread, { asked: new Set([unread]) }],
    ]
    for (const [message, context] of cases) {
      expect(drawn([ask('ask'), message], detail, context)).toBe(
        `ask ${message.id}`,
      )
    }
    const problems = [
      notice('stopped', { kind: 'turn-failure', tone: 'error' }),
      notice('folder-gone', { kind: 'working-dir', tone: 'warn' }),
    ]
    expect(drawn([ask('ask'), ...problems], detail)).toBe(
      'ask stopped folder-gone',
    )
  })

  it("keeps a call its worker calls failed, and a worker's surface", () => {
    const says = renderer({
      rowSummary: () => ({ title: 'Watered', failed: true }),
    })
    expect(drawn([ask('ask'), call('a')], 'zen', {}, [says])).toBe('ask a')
    const surface = renderer({
      metadata: { display: true, displayAction: 'expand' },
    })
    expect(drawn([ask('ask'), call('a')], 'zen', {}, [surface])).toBe('ask a')
  })
})

it('keeps the cards that ask the person for something, or tell of a deploy', () => {
  const secret = call('secret', { functionId: 'iii-cloud::secret' })
  const picture = call('picture')
  const card = renderer({ metadata: { display: true } })
  expect(drawn([ask('ask'), picture, secret], 'zen', {}, [card])).toBe(
    'ask +1 secret',
  )
  // Any worker can say that its card asks.
  const asks = renderer({ metadata: { display: true, asksPerson: true } })
  for (const level of LEVELS)
    expect(drawn([ask('ask'), picture], level, {}, [asks])).toBe('ask picture')
})

describe('work that still runs', () => {
  const messages = [ask('ask'), call('done'), call('runs', { running: true })]
  const live = { turnActive: true }

  it('shows its call only where calls that run do', () => {
    expect(drawn(messages, 'hide-successful', live)).toBe('ask +1 runs')
    expect(drawn(messages, 'hide-all', live)).toBe('ask +2')
    const background = { liveBackgroundCalls: new Set(['fc-done']) }
    expect(drawn(messages, 'hide-successful', background)).toBe('ask done runs')
  })

  it('says so on the waiting line when its call is hidden', () => {
    const activity = (detail: ChatDetail) =>
      hiddenActivity(
        messages,
        view(messages, detail, live).hiddenIds,
        'calling',
      )
    expect(activity('hide-successful')).toBeNull()
    expect(activity('hide-all')).toBe('calling a function')
    expect(activity('zen')).toBe('calling a function')
  })

  it('counts no reply that is still being written, and says it is', () => {
    const writing = [ask('ask'), say('reply', { streaming: true })]
    const { hiddenIds, steps } = view(writing, 'zen', live)
    expect([...hiddenIds]).toEqual(['reply'])
    expect(steps.size).toBe(0)
    expect(hiddenActivity(writing, hiddenIds, 'answering')).toBe(
      'writing the reply',
    )
  })
})

describe('trouble around the model', () => {
  const failure = (code: string) =>
    notice('failed', {
      kind: 'turn-failure',
      technicalDetails: { code, provider: 'openai' },
    })
  const spells = (messages: Message[], working = false) =>
    createModelTroubles()(messages, { working, carriesOnAt: null })

  it.each([
    ['a sign-in that ended', 'router/provider_auth_expired'],
    ['a used-up limit', 'llm.usage_limit'],
    ['a refused key', 'router/provider_rejected'],
    ['a provider that is away', 'router/provider_unavailable'],
  ])('shows %s at every level', (_, code) => {
    const messages = spells([ask('ask'), call('a'), failure(code)])
    expect(messages.at(-1)).toMatchObject({ kind: 'model-trouble' })
    for (const level of LEVELS) {
      expect(view(messages, level).hiddenIds.has('failed'), level).toBe(false)
    }
  })

  it('leaves it out in Zen once it is over', () => {
    const over = notice('trouble', {
      kind: 'model-trouble',
      trouble: { state: 'over', events: [failure('x')], since: 0 },
    } as Partial<SystemMessage>)
    const messages = [ask('ask'), over, say('done')]
    expect(drawn(messages, 'zen')).toBe('ask +1 done')
    expect(drawn(messages, 'hide-all')).toBe('ask trouble done')
  })
})

describe('the final reply in Zen', () => {
  it('is the last words of a turn that was stopped, once it is over', () => {
    const messages = [
      ask('ask'),
      step('one'),
      call('a'),
      step('two'),
      call('b'),
    ]
    expect(drawn(messages, 'zen')).toBe('ask +3 two')
    expect(drawn(messages, 'zen', { turnActive: true })).toBe('ask +4')
  })

  it('keeps the words that lead up to a question', () => {
    const messages = [
      ask('ask'),
      step('which'),
      call('question', { functionId: 'harness::ask' }),
    ]
    expect(drawn(messages, 'zen')).toBe('ask which question')
  })

  it('takes no update for a reply when a message lands mid-turn', () => {
    const messages = [
      ask('ask'),
      step('e_t1_1_assistant'),
      call('a'),
      ask('also'),
      say('e_t1_2_assistant', { stopReason: 'end' }),
    ]
    expect(drawn(messages, 'zen')).toBe('ask +2 also e_t1_2_assistant')
  })

  it("answers an observer's event without showing the event", () => {
    const messages = [
      ask('ask'),
      say('first'),
      ask('event', { notification: true }),
      call('a'),
      say('second'),
    ]
    expect(drawn(messages, 'zen')).toBe('ask first +2 second')
    expect(drawn(messages, 'hide-all')).toBe('ask first +1 event second')
  })
})

describe('an answer before a short sign-off in Zen', () => {
  const words = 'Closed the three that were fixed, each with its reason. '
  const answer = step('answer')
  answer.content = words.repeat(4)
  const watch = call('watch', { functionId: 'github::pr::watch' })
  const last = say('last', { content: 'Watching #12.', stopReason: 'end' })
  const shown = (between: Message[], over?: Partial<DetailContext>) =>
    drawn([ask('ask'), call('a'), ...between, last], 'zen', over)

  it('shows, however many calls and small notes come after it', () => {
    expect(shown([answer, watch])).toBe('ask +2 answer last')
    expect(shown([answer, thought('think'), watch])).toBe('ask +3 answer last')
    expect(shown([answer, watch, step('It is on.'), watch])).toBe(
      'ask +4 answer last',
    )
    expect(shown([answer, ...Array(6).fill(call('b'))])).toBe(
      'ask +7 answer last',
    )
  })

  it('is no progress note, and none before a reply that says it itself', () => {
    const note = `I'm checking which of them are fixed. ${words.repeat(4)}`
    expect(shown([{ ...answer, content: note }, watch])).toBe('ask +3 last')
    const again = { ...last, content: words.repeat(4) }
    expect(drawn([ask('ask'), answer, watch, again], 'zen')).toBe('ask +2 last')
  })

  it('is found above a question, and not above a message sent mid-turn', () => {
    const question = call('question', { functionId: 'harness::ask' })
    const which = step('which')
    expect(shown([answer, watch, which, question])).toBe(
      'ask +2 answer which question last',
    )
    const steered = [ask('ask'), answer, watch, ask('also'), watch, last]
    expect(drawn(steered, 'zen', { turnActive: true })).toBe(
      'ask +2 also +1 last',
    )
  })

  it('waits until the closing words are known to be the last', () => {
    const live = { turnActive: true }
    expect(shown([answer, watch], live)).toBe('ask +2 answer last')
    const open = { ...last, stopReason: undefined }
    expect(drawn([ask('ask'), answer, watch, open], 'zen', live)).toBe(
      'ask +2 last',
    )
  })
})

describe('the final reply in Zen, while the turn goes on', () => {
  const live = { turnActive: true }

  it('shows no stand-in above a message nothing answers yet', () => {
    const above = [ask('ask'), step('e_t1_1_assistant'), call('a')]
    expect(drawn([...above, ask('also')], 'zen', live)).toBe('ask +2 also')
    // The agent has gone on, though with a call and no words.
    const on = say('e_t1_2_assistant', {
      content: '',
      stopReason: 'function_call',
    })
    expect(
      drawn(
        [...above, ask('also'), on, call('b', { running: true })],
        'zen',
        live,
      ),
    ).toBe('ask +2 also +1')
  })

  it('keeps the last words of a turn that was cut short before it', () => {
    const cut = [ask('ask'), step('words'), call('a', { output: undefined })]
    expect(drawn([...cut, ask('next')], 'zen', live)).toBe('ask +1 words next')
    // Stopped while the model was thinking: its last call had ended well.
    const stopped: Message = {
      id: 'e_t1_stopped',
      role: 'system',
      kind: 'notice',
      content: 'Stopped',
      createdAt: 0,
    }
    expect(
      drawn(
        [ask('ask'), step('words'), call('a'), stopped, ask('next')],
        'zen',
        live,
      ),
    ).toBe('ask +1 words e_t1_stopped next')
  })

  it('leaves out a reply that was sent back for its form', () => {
    expect(
      drawn(
        [
          ask('ask'),
          say('e_t1_1_assistant', { stopReason: 'end' }),
          ask('nudge', { validation: true }),
          say('e_t1_2_assistant', { stopReason: 'end' }),
        ],
        'zen',
      ),
    ).toBe('ask +1 +1 e_t1_2_assistant')
  })
})

describe('a turn that has its line already', () => {
  const messages = [
    ask('ask'),
    thought('think'),
    step('note'),
    call('ok'),
    call('picture'),
    notice('told', { kind: 'skills' }),
    say('reply', { stopReason: 'end' }),
    ask('next'),
    call('later'),
  ]
  const fold: Fold = {
    key: 'turn:ask',
    label: 'Worked for 9s',
    anchor: 'think',
    hidden: new Set(['think', 'ok']),
    members: new Set(messages.slice(0, 7).map(({ id }) => id)),
  }
  const card = renderer({
    isMatch: (id) => id === 'garden::picture',
    metadata: { display: true },
  })
  const pictured = messages.map((message) =>
    message.id === 'picture'
      ? { ...(message as FunctionCallMessage), functionId: 'garden::picture' }
      : message,
  )
  const at = (detail: ChatDetail) =>
    view(pictured, detail, { folds: [fold] }, [card])

  it('gets no second one, and the turn below it does', () => {
    for (const detail of ['hide-successful', 'hide-all', 'zen'] as const) {
      const { steps, messages: shown } = at(detail)
      expect([...steps.keys()]).toEqual(['next:hidden-steps'])
      expect(shown.slice(0, 7)).toEqual(pictured.slice(0, 7))
    }
  })

  it('hides behind it what Zen hides besides, and leaves it the replies', () => {
    expect(at('hide-all').besides.size).toBe(0)
    expect([...at('zen').besides]).toEqual([['turn:ask', ['picture', 'told']]])
  })

  it('is the same line until it hides something else', () => {
    const wider = createWiderFolds()
    const folds = [fold]
    expect(wider(folds, new Map())).toBe(folds)
    const first = wider(folds, at('zen').besides)
    expect([...first[0].hidden]).toEqual(['think', 'ok', 'picture', 'told'])
    expect(wider([fold], at('zen').besides)).toBe(first)
    const more = wider(folds, new Map([['turn:ask', ['picture']]]))
    expect(more).not.toBe(first)
    expect([...more[0].hidden]).toEqual(['think', 'ok', 'picture'])
  })
})

describe('what is one turn for a line is one for the level', () => {
  const end = { stopReason: 'end' } as const
  const at = (messages: Message[], detail: ChatDetail, idle = true) => {
    const rows = flattenTimelineRows(timelineRows(messages))
    const live = new Set(['fc-shell'])
    const factsOf = callFactsReader([])
    const folds = createTurnFolds()(rows, {
      idle,
      keepsInSight: (one) =>
        live.has(one.functionCallId ?? '') || factsOf(one).failed,
    })
    const seen = view(messages, detail, {
      folds,
      turnActive: !idle,
      liveBackgroundCalls: live,
    })
    return { ...seen, folds, shown: seen.messages.map(({ id }) => id) }
  }

  it('leaves a turn that a notice began out of the line above it', () => {
    const messages = [
      ask('ask'),
      call('a'),
      say('reply', end),
      notice('e_idem_cc_wake_1', { kind: 'notice' }),
      call('c', { running: true, output: undefined }),
    ]
    for (const detail of ['hide-all', 'zen'] as const) {
      const { folds, besides, steps, hiddenIds, shown } = at(
        messages,
        detail,
        false,
      )
      expect(folds.map(({ hidden }) => [...hidden])).toEqual([['a']])
      expect(besides.size).toBe(0)
      expect([...hiddenIds]).toEqual(['c'])
      expect([...steps.keys()]).toEqual(['e_idem_cc_wake_1:hidden-steps'])
      expect(shown.slice(-2)).toEqual([
        'e_idem_cc_wake_1',
        'e_idem_cc_wake_1:hidden-steps',
      ])
    }
  })

  it('gives no second line to an event that came into a running turn', () => {
    const messages = [
      ask('ask'),
      call('e_t1_0_assistant:0'),
      ask('event', { notification: true }),
      call('e_t1_1_assistant:0'),
      say('e_t1_2_assistant:0', end),
    ]
    const { folds, steps, besides, shown } = at(messages, 'zen')
    expect(folds).toHaveLength(1)
    expect(steps.size).toBe(0)
    expect(shown).toEqual(messages.map(({ id }) => id))
    expect([...besides]).toEqual([[folds[0].key, ['event']]])
  })

  it('hides a call that runs on behind the line, which stays', () => {
    const messages = [ask('ask'), call('shell'), call('b'), say('reply', end)]
    const { folds, steps, besides, shown } = at(messages, 'hide-all')
    expect(steps.size).toBe(0)
    // The row the line stands above is still there to stand above.
    expect(shown).toContain('shell')
    expect([...besides]).toEqual([[folds[0].key, ['shell']]])
    expect(at(messages, 'hide-successful').besides.size).toBe(0)
  })
})

describe('opening a turn', () => {
  const messages = [
    ask('one'),
    call('a'),
    say('r1'),
    ask('two'),
    call('b'),
    say('r2'),
  ]

  it('shows that turn in full and keeps its marker', () => {
    const opened = view(messages, 'zen', { opened: new Set(['a']) })
    expect(drawn(messages, 'zen', { opened: new Set(['a']) })).toBe(
      'one +1 a r1 two +1 r2',
    )
    expect([...opened.steps.values()].map(({ open }) => open)).toEqual([
      true,
      false,
    ])
    expect([...opened.hiddenIds]).toEqual(['b'])
  })
})

describe('placeholders of a paged transcript', () => {
  const unloaded = { unloaded: true, output: undefined, input: undefined }

  it('are read when the page cannot say how they ended', () => {
    const exec = call('a', { ...unloaded, functionId: 'shell::exec' })
    expect(needsResult(exec, [])).toBe(true)
    expect(needsResult({ ...exec, failed: true }, [])).toBe(false)
    expect(needsResult(command('a', { exit_code: 0 }), [])).toBe(false)
    // Read already, but its call is on an older page: it keeps the mark.
    const read = { ...exec, output: { content: [], details: { exit_code: 1 } } }
    expect(needsResult(read, [])).toBe(false)
    expect(callFailed([], read)).toBe(true)
    const plain = call('b', unloaded)
    expect(needsResult(plain, [])).toBe(false)
    // Words alone would fetch every page of a long chat.
    const words = renderer({ rowSummary: () => null })
    expect(needsResult(plain, [words])).toBe(false)
    const card = renderer({ metadata: { display: true } })
    expect(needsResult(plain, [card])).toBe(true)
    // Unless the worker says that they can tell of a failure.
    const failures = renderer({ metadata: { reportsFailure: true } })
    expect(needsResult(plain, [failures])).toBe(true)
  })

  it('stay hidden until then, and are failed only by their flag', () => {
    const exec = call('a', { ...unloaded, functionId: 'shell::exec' })
    expect(drawn([ask('ask'), exec], 'zen')).toBe('ask +1')
    expect(callFailed([], exec)).toBe(false)
    expect(callFailed([], { ...exec, failed: true })).toBe(true)
  })
})

describe('withWholeBatchKeys', () => {
  it('keeps the name of a batch whose first call hides', () => {
    const keys = (a: Partial<FunctionCallMessage>, known: string[]) => {
      const messages = [
        ask('ask'),
        call('a', a),
        call('b', { pendingApproval: true }),
      ]
      const rows = timelineRows(view(messages, 'hide-successful').messages)
      return withWholeBatchKeys(
        flattenTimelineRows(rows, new Set(known)),
        flattenTimelineRows(timelineRows(messages), new Set(known)),
      )
        .filter((row) => row.kind === 'activity-group')
        .map((row) => row.key)
    }
    const running = keys({ running: true }, [])
    expect(running).toEqual(['fc-a'])
    expect(keys({}, running)).toEqual(running)
  })

  it('names every row once when events follow each other', () => {
    const fired = (id: string) =>
      notice(`e_fired_${id}`, {
        kind: 'observer-fired',
        observer: {
          observer_id: 'o',
          target: 'harness::send',
          once: false,
          retired: false,
          fired_at: 0,
        },
      })
    const event = (id: string) => ask(`e_fire_${id}`, { notification: true })
    const messages = [
      ask('ask'),
      say('reply'),
      fired('o_1'),
      event('o_1'),
      call('a'),
      fired('o_2'),
      event('o_2'),
      call('b'),
      call('c', { output: failed }),
    ]
    expect(drawn(messages, 'hide-all')).toBe(
      'ask reply +1 e_fired_o_1 e_fire_o_1 +1 e_fired_o_2 e_fire_o_2 c',
    )
    const shown = view(messages, 'hide-all').messages
    const keys = withWholeBatchKeys(
      flattenTimelineRows(timelineRows(shown)),
      flattenTimelineRows(timelineRows(messages)),
    ).map((row) => row.key)
    expect(new Set(keys).size).toBe(keys.length)
  })
})
