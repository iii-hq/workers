import { describe, expect, it } from 'vitest'
import ids from '../../../../harness/tests/golden/transcript-ids.json'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  assistantHeaderIds,
  formatReplyClock,
  formatTurnDuration,
  harnessTurnOf,
  isSentNotice,
  turnTimes,
} from './turn-summary'

function call(
  functionId: string,
  input: unknown,
  id = functionId,
): FunctionCallMessage {
  return { id, role: 'function-call', functionId, input, createdAt: 0 }
}

describe('formatting', () => {
  it('formats durations on a human scale', () => {
    expect(formatTurnDuration(850)).toBe('0.9s')
    expect(formatTurnDuration(48_000)).toBe('48s')
    expect(formatTurnDuration(23 * 60_000 + 37_000)).toBe('23m 37s')
    expect(formatTurnDuration(65 * 60_000)).toBe('1h 05m')
  })
  it('shows only the time for today and adds the day otherwise', () => {
    const now = new Date(2026, 9, 28, 18, 45).getTime()
    expect(formatReplyClock(now, now)).toBe('6:45 PM')
    expect(formatReplyClock(now - 2 * 86_400_000, now)).toBe('Oct 26, 6:45 PM')
  })
  it('always says AM or PM, whatever language the browser writes times in', () => {
    const fiveAm = new Date(2026, 11, 4, 5, 0).getTime()
    expect(formatReplyClock(fiveAm, fiveAm)).toBe('5:00 AM')
    expect(formatReplyClock(fiveAm + 12 * 3_600_000, fiveAm)).toBe('5:00 PM')
  })
})

describe('assistantHeaderIds', () => {
  const reply = (
    id: string,
    model = 'claude-sonnet-5-5',
    agent?: string,
  ): Message => ({
    id,
    role: 'assistant',
    content: id,
    model,
    agent,
    createdAt: 0,
  })

  it('names the author only where it changes, never on the first reply', () => {
    const ids = assistantHeaderIds([
      { id: 'u1', role: 'user', content: 'go', createdAt: 0 },
      reply('a1'),
      call('browser::click', {}),
      reply('a2'),
      reply('a3', 'claude-opus-5-5'),
      reply('a4', 'claude-opus-5-5'),
      { id: 'u2', role: 'user', content: 'again', createdAt: 0 },
      reply('a5', 'claude-opus-5-5'),
      reply('a6', 'claude-opus-5-5', 'pi'),
    ])
    expect([...ids]).toEqual(['a3', 'a6'])
  })

  it('takes a reply without a model for no change', () => {
    const ids = assistantHeaderIds([
      reply('a1', ''),
      reply('a2'),
      reply('a3', ''),
      reply('a4'),
      reply('a5', 'claude-opus-5-5'),
    ])
    expect([...ids]).toEqual(['a5'])
  })
})

describe('a reply of an ACP agent that reported no model', () => {
  const codex = (id: string, model: string): Message => ({
    id,
    role: 'assistant',
    content: id,
    agent: 'acp-codex',
    model,
    createdAt: 0,
  })

  it('is no change of model, before or after one that names it', () => {
    expect([
      ...assistantHeaderIds([
        codex('a1', 'acp-codex'),
        codex('a2', 'gpt-6-astra'),
        codex('a3', 'acp-codex'),
        codex('a4', 'gpt-6-astra'),
        codex('a5', 'gpt-6-luna'),
      ]),
    ]).toEqual(['a5'])
  })
})

describe('turnTimes', () => {
  const user = (createdAt: number, more: Partial<Message> = {}): Message =>
    ({
      id: `e_idem_${createdAt}`,
      role: 'user',
      content: 'go',
      createdAt,
      ...more,
    }) as Message
  const reply = (turn: string, step: number, createdAt: number): Message => ({
    id: `e_${turn}_${step}_assistant:0`,
    role: 'assistant',
    content: 'text',
    createdAt,
  })
  const calls = (turn: string, step: number, createdAt: number): Message => ({
    ...call('shell::exec', {}, `e_${turn}_${step}_assistant:1`),
    createdAt,
  })
  const failure = (turn: string, createdAt: number): Message => ({
    id: `e_${turn}_error`,
    role: 'system',
    kind: 'turn-failure',
    content: 'Usage limit reached.',
    createdAt,
  })
  const none = () => undefined
  const worked = (
    messages: Message[],
    idle = true,
    ended?: ReadonlySet<string>,
    startedAt: (turn: string) => number | undefined = none,
    partial = false,
  ) =>
    Object.fromEntries(
      turnTimes(messages, { idle, ended, startedAt, partial }).worked,
    )
  const first = (turn: string, step = 0) => `e_${turn}_${step}_assistant:1`

  const turn = [
    user(1_000),
    calls('t_1', 0, 2_000),
    reply('t_1', 1, 3_000),
    calls('t_1', 1, 3_000),
    reply('t_1', 2, 49_000),
  ]

  it('is the whole turn, said once, by its first call', () => {
    expect(worked(turn)).toEqual({ [first('t_1')]: 48_000 })
  })

  it('waits for the turn to be over, and a new message does not reopen it', () => {
    expect(worked(turn, false)).toEqual({ [first('t_1')]: null })
    const sent = [...turn, user(60_000)]
    expect(worked(sent, false)).toEqual({ [first('t_1')]: null })
    expect(worked(sent, false, new Set(['t_1']))).toEqual({
      [first('t_1')]: 48_000,
    })
    expect(worked([...sent, reply('t_2', 0, 61_000)], false)).toEqual({
      [first('t_1')]: 48_000,
    })
  })

  it('is not split by a message sent while the turn runs', () => {
    const steered = [
      user(1_000),
      calls('t_1', 0, 2_000),
      reply('t_1', 1, 5_000),
      user(6_000),
      calls('t_1', 2, 7_000),
    ]
    expect(worked(steered, false)).toEqual({ [first('t_1')]: null })
    expect(worked([...steered, reply('t_1', 3, 61_000)])).toEqual({
      [first('t_1')]: 60_000,
    })
  })

  it('does not count a /compact sent while the turn ran as its start', () => {
    // The command row carries no time of its own: a re-read gives it the time
    // it was read, after the reply.
    const compacted = [
      turn[0],
      user(99_000, { content: '/compact', command: true }),
      ...turn.slice(1),
    ]
    expect(worked(compacted)).toEqual({ [first('t_1')]: 48_000 })
  })

  it('has no time for a turn stopped in its calls: its end is not known', () => {
    expect(worked(turn.slice(0, 4))).toEqual({ [first('t_1')]: null })
  })

  it('has no time when the start is not loaded, the clock ran backwards or none passed', () => {
    expect(worked(turn.slice(1))).toEqual({ [first('t_1')]: null })
    for (const at of [500, 1_000]) {
      expect(
        worked([user(1_000), calls('t_1', 0, 900), reply('t_1', 1, at)]),
      ).toEqual({ [first('t_1')]: null })
    }
  })

  // The live acceptance: the turn failed on its account's limit, Continue
  // re-ran it 27 s later, and the reply came in under a second.
  it('measures a re-run turn from its own start, never the failed turn’s message', () => {
    const rerun = [
      user(1_000),
      failure('t_1', 1_500),
      calls('t_2', 0, 28_000),
      reply('t_2', 1, 28_400),
    ]
    expect(
      worked(rerun, true, undefined, (t) => (t === 't_2' ? 27_700 : undefined)),
    ).toEqual({ [first('t_2')]: 700 })
    // A re-run this tab didn't time (another client, a reload), or one after
    // a reply of the turn before it.
    expect(worked(rerun)).toEqual({ [first('t_2')]: null })
    expect(
      worked([rerun[0], reply('t_1', 0, 1_400), ...rerun.slice(2)]),
    ).toEqual({ [first('t_2')]: null })
  })

  it('has no time for the first turn of a page that starts inside it', () => {
    const page = [
      user(40_000),
      calls('t_1', 3, 41_000),
      reply('t_1', 4, 61_000),
      ...[user(70_000), calls('t_2', 0, 71_000), reply('t_2', 1, 75_000)],
    ]
    expect(worked(page, true, undefined, none, true)).toEqual({
      [first('t_1', 3)]: null,
      [first('t_2')]: 5_000,
    })
  })

  it('does not count the time a message waited for the turn before it', () => {
    expect(
      worked([
        ...turn.slice(0, 4),
        user(5_000),
        reply('t_1', 2, 95_000),
        calls('t_2', 0, 96_000),
        reply('t_2', 1, 100_000),
      ]),
    ).toEqual({ [first('t_1')]: 94_000, [first('t_2')]: null })
    expect(
      worked([
        ...turn.slice(0, 4),
        reply('t_1', 2, 95_000),
        user(5_000),
        calls('t_2', 0, 96_000),
        reply('t_2', 1, 100_000),
      ]),
    ).toEqual({ [first('t_1')]: 94_000, [first('t_2')]: 5_000 })
  })

  it('is not split by a row this tab made, such as a sub-agent’s approval', () => {
    const local = (createdAt: number): Message => ({
      ...call('shell::exec', {}, `local-${createdAt}`),
      createdAt,
    })
    const open = [
      user(1_000),
      calls('t_1', 0, 2_000),
      reply('t_1', 1, 9_000),
      local(10_000),
    ]
    expect(worked(open, false)).toEqual({ [first('t_1')]: null })
    expect(worked(open)).toEqual({ [first('t_1')]: null })
    expect(worked([...open, reply('t_1', 2, 20_000)])).toEqual({
      [first('t_1')]: 19_000,
    })
    expect(
      worked([
        ...open.slice(0, 3),
        user(9_500),
        local(10_000),
        reply('t_1', 2, 20_000),
      ]),
    ).toEqual({ [first('t_1')]: 19_000 })
  })

  it('times what a notice woke the agent for from that notice', () => {
    const wake = (createdAt: number, id = `e_idem_cc_wake_${createdAt}`) =>
      ({
        id,
        role: 'system',
        kind: 'notice',
        content: 'Background work finished',
        createdAt,
      }) as Message
    const named = [
      user(1_000),
      calls('t_1', 1, 2_000),
      reply('t_1', 2, 10_000),
      wake(200_000),
      calls('t_2', 1, 201_000),
      reply('t_2', 2, 205_000),
    ]
    const first = named[1]?.id ?? ''
    const second = named[4]?.id ?? ''
    expect(worked(named)).toEqual({ [first]: 9_000, [second]: 5_000 })
    // In the middle of a turn it begins nothing new.
    const mid = [...named.slice(0, 2), wake(5_000), ...named.slice(2, 3)]
    expect(worked(mid)).toEqual({ [first]: 9_000 })
    // Nor while a message still waits for its answer.
    const waiting = [user(1_000), wake(1_500), ...named.slice(1, 3)]
    expect(worked(waiting)).toEqual({ [first]: 9_000 })
    // A line that was only written down wakes nobody.
    const noted = named.map((m) =>
      m.role === 'system' ? { ...m, id: 'e_t_1_note' } : m,
    )
    expect(worked(noted)).toEqual({ [first]: 9_000, [second]: null })
    // Without the harness's names the wake isn't counted to the turn before.
    const cc = named.map((m, at) =>
      m.role === 'system' ? m : { ...m, id: `cc-${at}:1` },
    )
    expect(worked(cc)).toEqual({ 'cc-1:1': 9_000, 'cc-4:1': 5_000 })
  })

  // A sub-agent the `claude-code` worker runs: its entries are `cc-<uuid>`.
  it('times a Claude Code sub-agent’s turns from their messages', () => {
    const cc = (m: Message, uuid: string): Message => ({
      ...m,
      id: `cc-${uuid}`,
    })
    const run = [
      cc(user(1_000), 'u1'),
      cc(calls('', 0, 2_000), 'a1:1'),
      cc(reply('', 1, 31_000), 'a2:0'),
    ]
    expect(worked(run)).toEqual({ 'cc-a1:1': 30_000 })
    expect(worked(run, false)).toEqual({ 'cc-a1:1': null })
    expect(worked(run.slice(0, 2))).toEqual({ 'cc-a1:1': null })
    const again = [
      ...run,
      cc(user(60_000), 'u2'),
      cc(calls('', 0, 61_000), 'a3:1'),
    ]
    expect(worked(again, false)).toEqual({ 'cc-a1:1': 30_000, 'cc-a3:1': null })
    expect(worked([...again, cc(reply('', 1, 65_000), 'a4:0')])).toEqual({
      'cc-a1:1': 30_000,
      'cc-a3:1': 5_000,
    })
    // Older messages not loaded: the prompt still opens its turn, and a page
    // that starts after the prompt has no start.
    expect(worked(run, true, undefined, none, true)).toEqual({
      'cc-a1:1': 30_000,
    })
    expect(worked(run.slice(1), true, undefined, none, true)).toEqual({})
  })

  it('has no time for copies that name no turn', () => {
    const fork = turn.map((m, n) => ({ ...m, id: `e_${n}f3a:0` }))
    expect(worked(fork)).toEqual({})
  })

  it('reads the turn off an entry id', () => {
    expect(harnessTurnOf('e_t_1_1_assistant:0')).toBe('t_1')
    expect(harnessTurnOf('e_t_1_1_assistant')).toBe('t_1')
    expect(harnessTurnOf('local-uid')).toBeNull()
  })

  // The harness and claude-code write these; their tests read the same file.
  it('reads the ids the workers have written down', () => {
    expect(harnessTurnOf(ids.reply.entry_id)).toBe(ids.reply.turn_id)
    const notice = (id: string): Message => ({
      id,
      role: 'system',
      kind: 'notice',
      content: 'A background task ended',
      createdAt: 0,
    })
    for (const { entry_id } of ids.sent) {
      expect(harnessTurnOf(entry_id)).toBeNull()
      expect(isSentNotice(notice(entry_id))).toBe(true)
    }
    const child = `${ids.claude_code_child.prefix}0b1c`
    const at = (createdAt: number) => createdAt * 1000
    const times = turnTimes(
      [
        { id: 'p', role: 'user', content: 'Look', createdAt: at(1) },
        { ...call('claude-code::Bash', {}, `${child}:0`), createdAt: at(2) },
        { id: child, role: 'assistant', content: 'Done', createdAt: at(5) },
      ],
      { idle: true },
    )
    expect([...times.worked.values()]).toEqual([4000])
  })
})
