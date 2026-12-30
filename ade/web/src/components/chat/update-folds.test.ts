import { describe, expect, it } from 'vitest'
import {
  groupTimelineActivities,
  observerActivityRows,
} from '@/components/observer-activity/grouping'
import { registrationFromCall } from '@/components/observer-activity/model'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  ObserverFiredData,
  SystemMessage,
  UserMessage,
} from '@/types/chat'
import { functionCallGroups } from './function-call-groups'
import { flattenTimelineRows } from './transcript-window'
import { createTurnFolds, foldRows, foldView } from './turn-folds'
import {
  createUpdateFolds,
  supersededUpdates as supersededWith,
  UPDATE_MAX_CHARS,
} from './update-folds'

const reply = (
  id: string,
  content = 'Waiting on one more review.',
  extra: Partial<AssistantMessage> = {},
): AssistantMessage => ({
  id,
  role: 'assistant',
  content,
  stopReason: 'end',
  createdAt: 0,
  ...extra,
})
const note = (id: string, content = 'Checking the logs now.') =>
  reply(id, content, { stopReason: 'function_call' })
const person = (id = 'person'): UserMessage => ({
  id,
  role: 'user',
  content: 'Go on',
  createdAt: 0,
})
/** An observer's delivery: the message that wakes the agent. */
const wake = (n: number): UserMessage => ({
  id: `e_fire_sub_${n}`,
  role: 'user',
  content: '[notification] CI: {}',
  notification: true,
  createdAt: 0,
})
/** The record of the same delivery, which can land on either side of it. */
const record = (n: number): SystemMessage => ({
  id: `e_obsfired_sub_${n}`,
  role: 'system',
  kind: 'observer-fired',
  content: 'CI',
  observer: {
    observer_id: 'sub',
    target: 'harness::send',
    once: false,
    retired: false,
    fired_at: 0,
  },
  createdAt: 0,
})
/** What another observer delivered. */
const other = (n: number): UserMessage => ({
  ...wake(n),
  id: `e_fire_mail_${n}`,
})
const call = (
  id: string,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId: 'github::checks',
  input: {},
  output: {},
  createdAt: 0,
  ...extra,
})

const keepsInSight = () => false
const supersededUpdates = (
  messages: Message[],
  options: Partial<Parameters<typeof supersededWith>[1]> & { idle: boolean },
) => supersededWith(messages, { keepsInSight, ...options })

const answer = reply('answer', 'Do not deploy.')
const update = reply('update')
const final = reply('final', 'Both reviews approved.')

/** The replies that fold. */
const updatesIn = (messages: Message[], idle = true) => [
  ...supersededUpdates(messages, { idle }).updates,
]

describe("T3 Code's cases", () => {
  it('folds a brief update only once a newer reply replaces it', () => {
    expect(updatesIn([answer, wake(1), update, wake(2), final])).toEqual([
      'update',
    ])
    expect(updatesIn([answer, wake(1), update])).toEqual([])
  })

  it('keeps findings and pictures, even when a call ends their run', () => {
    const report = reply('report', 'x'.repeat(400))
    const shot = reply('shot', '![After](/tmp/after.png)')
    expect(
      updatesIn([
        answer,
        wake(1),
        report,
        call('c'),
        wake(2),
        shot,
        wake(3),
        final,
      ]),
    ).toEqual([])
  })

  it('keeps an update when the next wake never replied', () => {
    expect(updatesIn([answer, wake(1), update, wake(2)])).toEqual([])
    expect(updatesIn([answer, wake(1), update, wake(2), call('c')])).toEqual([])
  })

  it('keeps the update a message was written after, while a run went on', () => {
    expect(
      updatesIn([
        answer,
        wake(1),
        update,
        wake(2),
        note('progress'),
        call('c'),
        person(),
        final,
      ]),
    ).toEqual([])
  })

  it('takes a wake run for an answer once the person wrote into it', () => {
    expect(
      updatesIn([
        answer,
        wake(1),
        person(),
        wake(2),
        reply('steered'),
        wake(3),
        final,
      ]),
    ).toEqual([])
  })

  it('keeps what stands around a question to the person', () => {
    expect(
      updatesIn([
        answer,
        wake(1),
        update,
        wake(2),
        call('ask', { functionId: 'harness::ask' }),
        reply('decided'),
        wake(3),
        final,
      ]),
    ).toEqual([])
  })

  it('takes no progress note for the answer', () => {
    expect(
      updatesIn([person(), note('note'), wake(1), update, wake(2), final]),
    ).toEqual([])
  })

  it('takes the first update for the answer when the run before said nothing', () => {
    expect(
      updatesIn([
        person(),
        call('c'),
        wake(1),
        update,
        wake(2),
        reply('second'),
        wake(3),
        final,
      ]),
    ).toEqual(['second'])
  })

  it.each([
    ['before', [call('child'), reply('summary', 'x'.repeat(200))]],
    ['after', [reply('summary', 'x'.repeat(200)), call('child')]],
  ])('keeps the answer above a wake, a call landing %s it', (_, run) => {
    const { folded } = supersededUpdates(
      [person(), ...run, wake(1), call('c'), update, wake(2), final],
      { idle: true },
    )
    expect(folded.has('summary')).toBe(false)
    expect(folded.has('update')).toBe(true)
  })
})

describe('supersededUpdates', () => {
  it('folds the wake and the calls with the update they led to', () => {
    const { folded } = supersededUpdates(
      [
        person(),
        answer,
        // The record can come first: it still belongs to the wake after it.
        record(1),
        wake(1),
        note('note'),
        call('c'),
        update,
        wake(2),
        record(2),
        final,
      ],
      { idle: true },
    )
    expect([...folded].sort()).toEqual(
      ['c', 'e_fire_sub_1', 'e_obsfired_sub_1', 'note', 'update'].sort(),
    )
  })

  it('folds the checks that said "not yet" with the wake they led up to', () => {
    const skip = { ...record(9), id: 'e_obsskip_sub_condition_9' }
    const { folded } = supersededUpdates(
      [answer, skip, wake(1), update, wake(2), final],
      { idle: true },
    )
    expect(folded.has(skip.id)).toBe(true)
    // Nothing replaced it yet: it says what the chat waits for now.
    const last = [answer, wake(1), update, skip]
    expect(supersededUpdates(last, { idle: true }).folded.size).toBe(0)
  })

  it('stops at 120 characters', () => {
    const run = (length: number) =>
      updatesIn([
        answer,
        wake(1),
        reply('u', ` ${'x'.repeat(length)}\n`),
        wake(2),
        final,
      ])
    expect(run(UPDATE_MAX_CHARS - 1)).toEqual(['u'])
    expect(run(UPDATE_MAX_CHARS)).toEqual([])
    expect(run(120)).toEqual([])
  })

  it('never folds above the next message of the person what was newest there', () => {
    const chat = [
      answer,
      wake(1),
      reply('first'),
      wake(2),
      reply('second'),
      person(),
      reply('reaction'),
      wake(3),
      update,
      wake(4),
      final,
    ]
    expect(updatesIn(chat)).toEqual(['first', 'update'])
  })

  it.each<[string, Message]>([
    ['a waiting approval', call('x', { pendingApproval: true })],
    ['a running call', call('x', { running: true })],
    [
      'a folder to choose',
      call('x', { functionId: 'ade::working-directory::propose' }),
    ],
    ['a link to a file', reply('x', 'Wrote [the plan](docs/plan.md).')],
    ['a question', reply('x', 'CI is green. Should I merge it now?')],
    ['a question in its middle', reply('x', 'Is v2 right? I go on.')],
    ['a question in Chinese', reply('x', '可以合并吗？')],
    ['a question in Arabic', reply('x', 'هل أدمجه الآن؟')],
    [
      'a reply that hit the length limit',
      reply('x', 'Half a', { stopReason: 'length' }),
    ],
    ['a change to a file', call('x', { functionId: 'coder::update-file' })],
    ['a file written', call('x', { functionId: 'shell::fs::write' })],
    ['a file edited', call('x', { functionId: 'shell::fs::sed' })],
    ['a file deleted', call('x', { functionId: 'shell::fs::rm' })],
    ['a file renamed', call('x', { functionId: 'shell::fs::mv' })],
    ['a file moved', call('x', { functionId: 'coder::move' })],
    ['a new worker', call('x', { functionId: 'coder::scaffold-worker' })],
    ["an agent's own edit", call('x', { functionId: 'claude-code::Edit' })],
    [
      'a failure',
      {
        id: 'x',
        role: 'system',
        kind: 'turn-failure',
        content: 'failed',
        createdAt: 0,
      },
    ],
    [
      'a stop',
      {
        id: 'x',
        role: 'system',
        kind: 'notice',
        content: 'stopped by user.',
        createdAt: 0,
      },
    ],
    ['a reply that was cut off', reply('x', 'Half a', { stopReason: 'error' })],
    [
      'a picture',
      reply('x', '', {
        pictures: [{ id: 'p', name: 'a.png' } as never],
      }),
    ],
  ])('keeps a run in sight with %s in it', (_, kept) => {
    expect(updatesIn([answer, wake(1), kept, update, wake(2), final])).toEqual(
      [],
    )
  })

  it.each([
    [
      'e_claimfail_sub',
      'binding sub (observing `github::on-checks`) is DROPPING fires: the delivery claim failed with `x`.',
    ],
    [
      'e_condfail_sub',
      'binding sub observing `github::on-checks` fired but was NOT delivered: the condition failed.',
    ],
    [
      'e_expire_sub',
      'observer expired without firing: `github::on-checks` (binding sub) passed its deadline.',
    ],
  ])('keeps what the harness says about an observer: %s', (id, text) => {
    const told = { ...wake(1), id, content: `[notification] ${text}` }
    const chat = [answer, wake(1), update, told, reply('told')]
    // It is no news of what is observed, so it replaces nothing either.
    expect(updatesIn(chat)).toEqual([])
    expect(updatesIn([...chat, wake(2), final])).toEqual(['update'])
    const shared = [answer, told, wake(1), reply('to both'), wake(2), final]
    expect(updatesIn(shared)).toEqual([])
  })

  it("keeps a run whose call's card stays in sight", () => {
    const messages = [
      answer,
      wake(1),
      call('card', { functionId: 'harness::spawn' }),
      update,
      wake(2),
      final,
    ]
    const { updates } = supersededUpdates(messages, {
      idle: true,
      keepsInSight: ({ functionId }) => functionId === 'harness::spawn',
    })
    expect(updates.size).toBe(0)
  })

  it('folds only what the same observer has news about', () => {
    const live = reply('live', 'Deploy is live.')
    const mail = reply('mail', 'No new mail.')
    expect(updatesIn([answer, wake(1), live, other(1), mail])).toEqual([])
    expect(
      updatesIn([answer, wake(1), live, other(1), mail, wake(2), final]),
    ).toEqual(['live'])
    // An entry that names its observer needs no telling id.
    const named = (id: string, observerId: string) => ({
      ...wake(1),
      id,
      observerId,
    })
    expect(
      updatesIn([answer, named('a', 'one'), live, named('b', 'two'), mail]),
    ).toEqual([])
    expect(
      updatesIn([answer, named('a', 'one'), live, named('b', 'one'), mail]),
    ).toEqual(['live'])
  })

  /** A new one-time observer fires: its wake, and the record of it. */
  const once = (id: string, fired: Partial<ObserverFiredData>): Message[] => [
    { ...wake(1), id: `e_fire_${id}_1` },
    {
      ...record(1),
      id: `e_obsfired_${id}_1`,
      observer: {
        observer_id: id,
        target: 'harness::send',
        once: true,
        retired: true,
        fired_at: 0,
        ...fired,
      },
    },
  ]
  /** The updates that fold when two observers wake the agent in turn. */
  const between = (
    first: Partial<ObserverFiredData>,
    second: Partial<ObserverFiredData>,
  ) =>
    updatesIn([
      answer,
      ...once('a', first),
      update,
      ...once('b', second),
      final,
    ])
  const checks = (pull: number) => ({
    function_id: 'github::on-checks',
    args: { repo: 'iii', pull },
  })
  const timer = (at: number, action?: string) => ({
    function_id: 'harness::on-timer',
    args: { at },
    ...(action ? { action } : {}),
  })
  const plain = (action?: string) => ({
    function_id: 'deploy::on-done',
    ...(action ? { action } : {}),
  })

  it.each([
    ['the same pull request', checks(1), checks(1)],
    [
      'the same fields in another order',
      checks(1),
      { ...checks(1), args: { pull: 1, repo: 'iii' } },
    ],
    [
      'the same pull request in other words',
      { ...checks(1), action: 'CI' },
      { ...checks(1), action: 'Checks are done' },
    ],
    ['the same function, and nothing more to ask for', plain(), plain()],
    [
      'a timer for the same thing',
      timer(1, 'Look at the CI'),
      timer(2, 'Look at the CI'),
    ],
  ])('folds for a new observer of %s', (_, first, second) => {
    expect(between(first, second)).toEqual(['update'])
  })

  it.each([
    ['two pull requests', checks(1), checks(2)],
    [
      'two filters',
      { ...plain(), filters: { 'input.app': { $eq: 'web' } } },
      { ...plain(), filters: { 'input.app': { $eq: 'api' } } },
    ],
    ['two functions', checks(1), { ...checks(1), function_id: 'mail::on-new' }],
    ['one function in other words', plain('Web is live'), plain('Api is live')],
    ['two timers', timer(1, 'Look at the CI'), timer(1, 'Look at the mail')],
    ['two timers that say nothing', timer(1), timer(1)],
    ['observers nobody knows more about', {}, {}],
    [
      'the reports of a sub-agent',
      { function_id: 'harness::child-report', args: { session_id: 's' } },
      { function_id: 'harness::child-report', args: { session_id: 's' } },
    ],
  ])('keeps %s apart', (_, first, second) => {
    expect(between(first, second)).toEqual([])
  })

  it('never folds the report of a sub-agent, not for its own next one', () => {
    const report = { function_id: 'harness::child-report' }
    const [first, firstRecord] = once('cr_t_c', report)
    const [, secondRecord] = once('cr_t_c', report)
    expect(
      updatesIn([
        answer,
        first,
        firstRecord,
        update,
        { ...first, id: 'e_fire_cr_t_c_2' },
        { ...secondRecord, id: 'e_obsfired_cr_t_c_2' },
        final,
      ]),
    ).toEqual([])
  })

  it('reads the observe call where there is no record', () => {
    const [first] = once('a', {})
    const [second] = once('b', {})
    const chat = [answer, first, update, second, final]
    const updates = (...conditions: unknown[]) => {
      const observed = (id: string, own: unknown) =>
        registrationFromCall({
          id,
          input: {
            ...checks(1),
            ...(own ? { conditions: [own] } : {}),
          },
        })
      return supersededUpdates(chat, {
        idle: true,
        registrations: new Map([
          [first.id, observed('c1', conditions[0])],
          [second.id, observed('c2', conditions[1])],
        ]),
      }).updates
    }
    expect([...updates()]).toEqual(['update'])
    expect(updates({ value: 'red' }, { value: 'green' }).size).toBe(0)
  })

  it('takes a reply after two wakes for the news of both', () => {
    const both = reply('both', 'CI is green, and no new mail.')
    // It stays, and neither does it say enough to replace the ones above.
    expect(
      updatesIn([
        answer,
        other(1),
        reply('mail'),
        wake(1),
        other(2),
        both,
        other(3),
        final,
      ]),
    ).toEqual(['mail'])
    expect(
      updatesIn([answer, other(1), reply('mail'), wake(1), other(2), both]),
    ).toEqual([])
  })

  it.each(['delivery_failed', 'expired', 'invalidated'] as const)(
    'never folds the record of an observer: %s',
    (outcome) => {
      const lost = record(9)
      if (lost.observer) lost.observer.outcome = outcome
      const { folded } = supersededUpdates(
        [answer, wake(1), lost, update, wake(2), final],
        { idle: true },
      )
      expect(folded.has('update')).toBe(true)
      expect(folded.has(lost.id)).toBe(false)
    },
  )

  it.each(['error', 'aborted', 'length'] as const)(
    'lets a reply that ended on "%s" replace nothing',
    (stopReason) => {
      const half = reply('half', 'Half', { stopReason })
      expect(updatesIn([answer, wake(1), update, wake(2), half])).toEqual([])
    },
  )

  it('lets a silent run replace nothing', () => {
    const silent = reply('silent', '  ')
    expect(updatesIn([answer, wake(1), update, wake(2), silent])).toEqual([])
  })

  it('waits for the running turn to end on its reply', () => {
    const chat = (last: AssistantMessage) => [
      answer,
      wake(1),
      update,
      wake(2),
      last,
    ]
    expect(
      updatesIn(chat(reply('n', 'Both', { streaming: true })), false),
    ).toEqual([])
    expect(updatesIn(chat(note('n')), false)).toEqual([])
    // Written to its end, and nothing says yet that no call follows.
    const open = reply('n', 'Both', { stopReason: undefined })
    expect(updatesIn(chat(open), false)).toEqual([])
    expect(updatesIn(chat(open))).toEqual(['update'])
    // Over, though the chat already works on what comes next.
    expect(updatesIn(chat(final), false)).toEqual(['update'])
  })

  it('reads an older transcript, which has no stop reason', () => {
    const old = (id: string) => reply(id, id, { stopReason: undefined })
    expect(
      updatesIn([old('a'), wake(1), old('b'), call('c'), wake(2), old('d')]),
    ).toEqual([])
    expect(updatesIn([old('a'), wake(1), old('b'), wake(2), old('d')])).toEqual(
      ['b'],
    )
  })

  it('asks no answer of `/compact`', () => {
    const compact = { ...person('compact'), command: true }
    expect(
      updatesIn([answer, wake(1), update, compact, wake(2), final]),
    ).toEqual(['update'])
  })
})

describe('the folds of the updates', () => {
  const rowsOf = (messages: Message[]) =>
    flattenTimelineRows(
      groupTimelineActivities(
        observerActivityRows(functionCallGroups(messages)),
      ),
    )
  type Ask = ReturnType<typeof createUpdateFolds>
  const ask = (
    updateFolds: Ask,
    messages: Message[],
    isInUse: (key: string) => boolean = () => false,
  ) =>
    updateFolds(rowsOf(messages), {
      messages,
      idle: true,
      keepsInSight,
      isInUse,
    })
  const keysOf = (
    messages: Message[],
    ...rest: [((key: string) => boolean)?]
  ) =>
    foldRows(
      rowsOf(messages),
      foldView(ask(createUpdateFolds(), messages, ...rest), () => false),
    ).map((row) => row.key)
  const waiting = [
    answer,
    wake(1),
    reply('u1'),
    wake(2),
    call('c2'),
    reply('u2'),
    wake(3),
    call('silent'),
    wake(4),
    reply('u4'),
    wake(5),
    final,
  ]

  it('is one line where the updates were, and counts the replies', () => {
    expect(ask(createUpdateFolds(), waiting)).toMatchObject([
      { key: 'updates:e_fire_sub_1', label: '3 earlier updates' },
    ])
    expect(keysOf(waiting)).toEqual([
      'answer',
      'updates:e_fire_sub_1',
      'e_fire_sub_5',
      'final',
    ])
  })

  it('has no line for the way to an update inside it', () => {
    const rows = rowsOf(waiting)
    const turns = createTurnFolds()(rows, { idle: true, keepsInSight })
    expect(turns.some(({ hidden }) => hidden.has('c2'))).toBe(true)
    const folds = [...ask(createUpdateFolds(), waiting), ...turns]
    const lines = (open: boolean) =>
      foldRows(
        rows,
        foldView(folds, (key) => open && key.startsWith('updates:')),
      ).flatMap((row) => (row.kind === 'fold' ? [row.label] : []))
    expect(lines(false)).toEqual(['3 earlier updates'])
    // The second is of a wake that the next one cut off.
    expect(lines(true)).toEqual([
      '3 earlier updates',
      'Worked',
      'Worked so far',
    ])
  })

  it('leaves one line where a turn hides the same', () => {
    const rows = rowsOf(waiting)
    const [turn] = createTurnFolds()(rows, { idle: true, keepsInSight })
    const folds = [
      { ...turn, key: 'updates:x', label: '1 earlier update' },
      turn,
    ]
    const lines = foldRows(
      rows,
      foldView(folds, () => false),
    ).flatMap((row) => (row.kind === 'fold' ? [row.key] : []))
    expect(lines).toEqual([turn.key])
  })

  it('folds an update whose trouble is over', () => {
    const trouble = (state: 'over' | 'holding') =>
      ({
        id: 'trouble',
        role: 'system',
        kind: 'model-trouble',
        content: '',
        trouble: { state, events: [] },
        createdAt: 1,
      }) as unknown as Message
    const withTrouble = (state: 'over' | 'holding') => [
      ...waiting.slice(0, 2),
      trouble(state),
      ...waiting.slice(2),
    ]
    expect(keysOf(withTrouble('over'))).not.toContain('u1')
    expect(keysOf(withTrouble('holding'))).toContain('u1')
  })

  it('keeps its key when it grows at either end', () => {
    const updateFolds = createUpdateFolds()
    const [{ key }] = ask(updateFolds, [answer, ...waiting.slice(3)])
    expect(key).toBe('updates:e_fire_sub_2')
    const longer = [...waiting, wake(6), reply('newest')]
    expect(ask(updateFolds, longer)).toMatchObject([
      { key, label: '4 earlier updates', anchor: 'e_fire_sub_1' },
    ])
  })

  it('leaves a row that somebody reads, and folds around it', () => {
    expect(keysOf(waiting, (key) => key === 'u2')).toEqual([
      'answer',
      'updates:e_fire_sub_1',
      'u2',
      'updates:e_fire_sub_3',
      'e_fire_sub_5',
      'final',
    ])
  })

  it('takes nothing out again that is read under its open line', () => {
    const updateFolds = createUpdateFolds()
    const before = ask(updateFolds, waiting)
    expect(ask(updateFolds, waiting, () => true)).toBe(before)
  })

  it('makes no line of wakes that said nothing', () => {
    const silent = [answer, wake(1), call('c'), wake(2), final]
    expect(ask(createUpdateFolds(), silent)).toEqual([])
  })

  it('reads the chat once while a reply is written', () => {
    let asked = 0
    const counts = () => {
      asked++
      return false
    }
    const updateFolds = createUpdateFolds()
    const last = wake(6)
    const words = (content: string) => {
      const live = [
        ...waiting,
        last,
        reply('live', content, { streaming: true }),
      ]
      return updateFolds(rowsOf(live), {
        messages: live,
        idle: false,
        keepsInSight: counts,
        isInUse: () => false,
      })
    }
    const before = words('Wa')
    const once = asked
    expect(once).toBeGreaterThan(0)
    expect(words('Water')).toBe(before)
    expect(asked).toBe(once)
  })
})
