import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import {
  askCardState,
  type AskEntry,
  mayDismiss,
  readAskEntry,
  readHeldSpawn,
  recommendedSelection,
  structuredAnswers,
  type AskQuestionView,
  type AskView,
  dismissText,
  formatAnswer,
  movedOn,
  parseAsk,
  sendLanded,
  settlementsOf,
  SKIPPED_ANSWER,
  spawnTask,
  splitQuestion,
  detailLines,
  type TurnPosition,
  turnPositionOf,
  watchAskSession,
  watchHeldSpawn,
} from './ask'

/**
 * The row the console hands a renderer: the host contract plus the extra
 * fields ade/web's entry-mapper sets on it (`functionCallId`,
 * `sessionId`, `resultEntryId`, `unloaded`).
 */
type ConsoleRow = FunctionCallMessage & {
  functionCallId?: string
  sessionId?: string
  resultEntryId?: string
  unloaded?: boolean
}

/** The model's arguments (the `payload` inside agent_call). */
const REQUEST = {
  questions: [
    {
      header: 'Approach',
      question: 'When the agent asks, does the turn pause or end?',
      multi_select: false,
      options: [
        { label: 'Pause the turn', description: 'Like AskUserQuestion' },
        { label: 'End the turn', description: 'The answer becomes the next message' },
      ],
    },
    {
      header: 'Channels',
      question: 'Where should the card show up?',
      multi_select: true,
      options: [{ label: 'Console' }, { label: 'Slack' }, { label: 'Telegram' }],
    },
  ],
}

/** `ask::awaiting_result` details: `multi_select` always present,
 *  `description` omitted when absent. */
const DETAILS = {
  status: 'awaiting_answer',
  question_id: 'call_ask_1',
  session_id: 'sess_1',
  turn_id: 'turn_7',
  questions: REQUEST.questions,
}

const AWAITING_TEXT =
  'The questions are now shown to the user as a card of options. ' +
  'Their answer arrives as their next message. ' +
  'Do not repeat the questions in text. End your turn now.'

/** entry-mapper `functionResultOutput`, non-error branch: `{ content, details }`. */
function okOutput(details: unknown): unknown {
  return { content: [{ type: 'text', text: AWAITING_TEXT }], details }
}

/** A settled row for an agent_call-wrapped call: `unwrapFunctionCall`
 *  lifts `function`/`payload`/`description`; the result pairing sets
 *  `output`, `running: false`, `pendingApproval: false`, `resultEntryId`. */
function wrappedRow(output: unknown): ConsoleRow {
  return {
    id: 'e_asst_3:1',
    role: 'function-call',
    functionId: 'harness::ask',
    description: 'Ask which approach to take',
    input: REQUEST,
    output,
    running: false,
    pendingApproval: false,
    functionCallId: 'call_ask_1',
    sessionId: 'sess_1',
    resultEntryId: 'e_res_4',
    createdAt: 1_790_000_000_000,
  }
}

const VIEW: AskView = {
  questionId: 'call_ask_1',
  sessionId: 'sess_1',
  turnId: 'turn_7',
  questions: [
    {
      header: 'Approach',
      question: 'When the agent asks, does the turn pause or end?',
      multiSelect: false,
      options: [
        { label: 'Pause the turn', description: 'Like AskUserQuestion' },
        { label: 'End the turn', description: 'The answer becomes the next message' },
      ],
    },
    {
      header: 'Channels',
      question: 'Where should the card show up?',
      multiSelect: true,
      options: [{ label: 'Console' }, { label: 'Slack' }, { label: 'Telegram' }],
    },
  ],
}

describe('parseAsk', () => {
  it('builds the view from an accepted ask wrapped in agent_call', () => {
    expect(parseAsk(wrappedRow(okOutput(DETAILS)))).toStrictEqual(VIEW)
  })

  it('builds the view from a native call (input is the raw arguments)', () => {
    const row: ConsoleRow = {
      id: 'e_asst_3:0',
      role: 'function-call',
      functionId: 'harness::ask',
      input: REQUEST,
      output: okOutput(DETAILS),
      running: false,
      pendingApproval: false,
      functionCallId: 'call_ask_1',
      createdAt: 1_790_000_000_000,
    }
    expect(parseAsk(row)).toStrictEqual(VIEW)
  })

  it('reads the questions from the result details, not the request', () => {
    // A paged read can leave the call's arguments out (`unloaded`, input
    // undefined) while its result is already paired in.
    const row: ConsoleRow = { ...wrappedRow(okOutput(DETAILS)), input: undefined, unloaded: true }
    expect(parseAsk(row)).toStrictEqual(VIEW)
  })

  it('accepts the relayed envelope that also carries `terminate`', () => {
    const output = { content: [{ type: 'text', text: AWAITING_TEXT }], details: DETAILS, terminate: false }
    expect(parseAsk(wrappedRow(output))).toStrictEqual(VIEW)
  })

  it('treats a null description as absent and a missing multi_select as false', () => {
    const details = {
      ...DETAILS,
      questions: [
        {
          header: 'Pick',
          question: 'Which one?',
          options: [{ label: 'A', description: null }, { label: 'B' }],
        },
      ],
    }
    expect(parseAsk(wrappedRow(okOutput(details)))?.questions).toStrictEqual([
      { header: 'Pick', question: 'Which one?', multiSelect: false, options: [{ label: 'A' }, { label: 'B' }] },
    ])
  })

  it('reads a worker card\'s free-text question and a choice that takes only its options', () => {
    const details = {
      ...DETAILS,
      questions: [
        { header: 'Replicas', question: 'How many replicas?', options: [] },
        { header: 'TLS', question: 'Use TLS?', free_text: false, options: [{ label: 'Yes' }, { label: 'No' }] },
      ],
    }
    expect(parseAsk(wrappedRow(okOutput(details)))?.questions).toStrictEqual([
      { header: 'Replicas', question: 'How many replicas?', multiSelect: false, options: [] },
      {
        header: 'TLS',
        question: 'Use TLS?',
        multiSelect: false,
        options: [{ label: 'Yes' }, { label: 'No' }],
        freeText: false,
      },
    ])
  })

  it('returns null for an error output (a refused ask)', () => {
    const reason = 'only one harness::ask per step; put all your questions (up to 4) in one call'
    // entry-mapper `functionResultOutput`, is_error branch.
    const output = {
      error: {
        kind: 'function_error',
        message: reason,
        details: null,
        content: [{ type: 'text', text: reason }],
      },
    }
    expect(parseAsk(wrappedRow(output))).toBeNull()
  })

  it('returns null while the call is still running with no output', () => {
    const row: ConsoleRow = { ...wrappedRow(undefined), running: true }
    delete row.output
    delete row.resultEntryId
    expect(parseAsk(row)).toBeNull()
  })

  it('returns null while the arguments are still streaming', () => {
    const row: ConsoleRow = {
      ...wrappedRow(undefined),
      input: { questions: [], _streaming: '{"questions":[{"header":"Appr' },
      running: true,
    }
    delete row.output
    expect(parseAsk(row)).toBeNull()
  })

  const q0 = REQUEST.questions[0]
  const malformed: Array<[string, unknown]> = [
    ['details is null', null],
    ['status is missing', { ...DETAILS, status: undefined }],
    ['status is unknown', { ...DETAILS, status: 'answered' }],
    ['question_id is missing', { ...DETAILS, question_id: undefined }],
    ['session_id is not a string', { ...DETAILS, session_id: 42 }],
    ['turn_id is empty', { ...DETAILS, turn_id: '' }],
    ['questions is not an array', { ...DETAILS, questions: 'nope' }],
    ['questions is empty', { ...DETAILS, questions: [] }],
    ['a question is not an object', { ...DETAILS, questions: ['Approach?'] }],
    ['header is missing', { ...DETAILS, questions: [{ ...q0, header: undefined }] }],
    ['question is empty', { ...DETAILS, questions: [{ ...q0, question: '' }] }],
    ['multi_select is not a boolean', { ...DETAILS, questions: [{ ...q0, multi_select: 'yes' }] }],
    ['options is missing', { ...DETAILS, questions: [{ ...q0, options: undefined }] }],
    ['options is empty and free text is off', { ...DETAILS, questions: [{ ...q0, options: [], free_text: false }] }],
    ['an option has no label', { ...DETAILS, questions: [{ ...q0, options: [{ description: 'x' }, { label: 'B' }] }] }],
    ['a description is a number', { ...DETAILS, questions: [{ ...q0, options: [{ label: 'A', description: 1 }, { label: 'B' }] }] }],
  ]

  it.each(malformed)('returns null when %s', (_case, details) => {
    expect(parseAsk(wrappedRow(okOutput(details)))).toBeNull()
  })
})

const APPROACH: AskQuestionView = {
  header: 'Approach',
  question: 'When the agent asks, does the turn pause or end?',
  multiSelect: false,
  options: [
    { label: 'Pause the turn', description: 'Like AskUserQuestion' },
    { label: 'End the turn', description: 'The answer becomes the next message' },
  ],
}

const CHANNELS: AskQuestionView = {
  header: 'Channels',
  question: 'Where should the card show up?',
  multiSelect: true,
  options: [{ label: 'Console' }, { label: 'Slack' }, { label: 'Telegram' }],
}

function viewOf(...questions: AskQuestionView[]): AskView {
  return { questionId: 'call_ask_1', sessionId: 'sess_1', turnId: 'turn_7', questions }
}

describe('formatAnswer', () => {
  it('answers a single-select with the picked label', () => {
    expect(formatAnswer(viewOf(APPROACH), [{ picked: ['End the turn'] }])).toBe(
      'Approach: End the turn',
    )
  })

  it('joins multi-select picks in option order, not click order', () => {
    expect(formatAnswer(viewOf(CHANNELS), [{ picked: ['Telegram', 'Console'] }])).toBe(
      'Channels: Console, Telegram',
    )
  })

  it('answers a single-select with the trimmed Other text', () => {
    expect(formatAnswer(viewOf(APPROACH), [{ picked: [], other: '  Ask me later  ' }])).toBe(
      'Approach: Ask me later',
    )
  })

  it('on a single-select, typed Other text replaces the pick', () => {
    expect(
      formatAnswer(viewOf(APPROACH), [{ picked: ['Pause the turn'], other: 'Neither' }]),
    ).toBe('Approach: Neither')
  })

  it('appends the Other text after the picks on a multi-select', () => {
    expect(
      formatAnswer(viewOf(CHANNELS), [{ picked: ['Slack', 'Console'], other: ' Email ' }]),
    ).toBe('Channels: Console, Slack, Email')
  })

  it('gives one line per question, in question order', () => {
    expect(
      formatAnswer(viewOf(APPROACH, CHANNELS), [
        { picked: ['End the turn'] },
        { picked: ['Slack'] },
      ]),
    ).toBe('Approach: End the turn\nChannels: Slack')
  })

  it('answers a free-text question with what was typed', () => {
    const replicas: AskQuestionView = { header: 'Replicas', question: 'How many?', multiSelect: false, options: [] }
    expect(formatAnswer(viewOf(replicas), [{ picked: [], other: ' 3 ' }])).toBe('Replicas: 3')
    expect(formatAnswer(viewOf(replicas), [{ picked: [], other: '  ' }])).toBeNull()
  })

  it('leaves text out of the answer to a question that takes only its options', () => {
    const tls: AskQuestionView = {
      header: 'TLS',
      question: 'Use TLS?',
      multiSelect: false,
      options: [{ label: 'Yes' }, { label: 'No' }],
      freeText: false,
    }
    expect(formatAnswer(viewOf(tls), [{ picked: ['Yes'], other: 'maybe' }])).toBe('TLS: Yes')
    expect(formatAnswer(viewOf(tls), [{ picked: [], other: 'maybe' }])).toBeNull()
  })

  it('returns null when any question is unanswered', () => {
    expect(
      formatAnswer(viewOf(APPROACH, CHANNELS), [{ picked: ['End the turn'] }, { picked: [] }]),
    ).toBeNull()
  })

  it('returns null when a question has no selection entry at all', () => {
    expect(formatAnswer(viewOf(APPROACH, CHANNELS), [{ picked: ['End the turn'] }])).toBeNull()
  })

  it('counts a whitespace-only Other as unanswered', () => {
    expect(formatAnswer(viewOf(APPROACH), [{ picked: [], other: '   ' }])).toBeNull()
  })

  it('ignores a picked label that is not one of the options', () => {
    expect(formatAnswer(viewOf(CHANNELS), [{ picked: ['Fax'] }])).toBeNull()
    expect(formatAnswer(viewOf(CHANNELS), [{ picked: ['Fax', 'Slack'] }])).toBe('Channels: Slack')
  })

  it('sends a skipped question as its header with the skipped marker', () => {
    expect(formatAnswer(viewOf(APPROACH), [{ picked: [], skipped: true }])).toBe(
      `Approach: ${SKIPPED_ANSWER}`,
    )
  })

  it('a skip wins over whatever the question still holds', () => {
    expect(
      formatAnswer(viewOf(CHANNELS), [{ picked: ['Slack'], other: 'Email', skipped: true }]),
    ).toBe('Channels: (skipped)')
  })

  it('a card with every question skipped still sends', () => {
    expect(
      formatAnswer(viewOf(APPROACH, CHANNELS), [
        { picked: [], skipped: true },
        { picked: [], skipped: true },
      ]),
    ).toBe('Approach: (skipped)\nChannels: (skipped)')
  })

  it('an unskipped question still blocks the send', () => {
    expect(
      formatAnswer(viewOf(APPROACH, CHANNELS), [{ picked: [], skipped: true }, { picked: [] }]),
    ).toBeNull()
  })
})

describe('splitQuestion', () => {
  it('ends the heading at the first question mark that more text follows', () => {
    expect(splitQuestion('Build this? You get: all 22 items. Left out: tests?')).toEqual({
      lead: 'Build this?',
      detail: 'You get: all 22 items. Left out: tests?',
    })
  })

  it('keeps a lone question whole', () => {
    expect(splitQuestion('  How should builds run?  ')).toEqual({ lead: 'How should builds run?', detail: '' })
  })

  it('keeps a short statement whole', () => {
    expect(splitQuestion('Pick a runner. Both work.')).toEqual({ lead: 'Pick a runner. Both work.', detail: '' })
  })

  it('splits a long statement at its first sentence end', () => {
    const rest =
      'The second sentence carries the context: which files change, which tickets run first, and what is left out of the plan for the time being.'
    expect(splitQuestion(`Choose how the work lands. ${rest}`)).toEqual({ lead: 'Choose how the work lands.', detail: rest })
  })
})

describe('dismissText', () => {
  // The same cases as ask_store/tests.rs `a_dismissal_names_the_cards_questions`:
  // the harness and the card must build the same text.
  it('names each question of the card, by header and its lead', () => {
    const q = (header: string, question: string) => ({ header, question, multiSelect: false, options: [] })
    expect(
      dismissText({
        questions: [
          q('Colour', 'Which colour?  It sets the theme.\nPick one.'),
          q(' Days ', 'Pick days'),
          q('Long', 'x'.repeat(130)),
        ],
      }),
    ).toBe(
      'I dismissed your question card without answering it:\n' +
        '- Colour: "Which colour?"\n' +
        '- Days: "Pick days"\n' +
        `- Long: "${'x'.repeat(119)}…"\n` +
        'Go on with your best judgement on these; ask again later only if you really must.',
    )
  })
})

describe('settlementsOf', () => {
  it('maps each settled question to its outcome', () => {
    const reply = {
      settlements: [
        { question_id: 'call_ask_1', outcome: 'answered', settled_at: 10 },
        { question_id: 'call_ask_2', outcome: 'dismissed', settled_at: 11 },
      ],
    }
    const settled = settlementsOf(reply)
    expect(settled?.get('call_ask_1')).toBe('answered')
    expect(settled?.get('call_ask_2')).toBe('dismissed')
    expect(settled?.get('call_ask_3')).toBeUndefined()
  })

  it('an empty list is known: nothing settled', () => {
    expect(settlementsOf({ settlements: [] })?.size).toBe(0)
  })

  it('skips rows it cannot read and keeps the rest', () => {
    const reply = {
      settlements: [
        { question_id: 'call_ask_1', outcome: 'replied', settled_at: 10 },
        { outcome: 'answered', settled_at: 11 },
        'call_ask_3',
        { question_id: 'call_ask_4', outcome: 'answered', settled_at: 12 },
      ],
    }
    const settled = settlementsOf(reply)
    expect(settled?.size).toBe(1)
    expect(settled?.get('call_ask_4')).toBe('answered')
  })

  it('an unreadable reply is unknown, not "nothing settled"', () => {
    expect(settlementsOf(null)).toBeUndefined()
    expect(settlementsOf(undefined)).toBeUndefined()
    expect(settlementsOf({})).toBeUndefined()
    expect(settlementsOf({ settlements: 'none' })).toBeUndefined()
    expect(settlementsOf([])).toBeUndefined()
  })
})

describe('turnPositionOf', () => {
  it('reads the turn, step and queued texts of a verbose harness::status report', () => {
    const report = {
      session_id: 'sess_1',
      turn_id: 'turn_7',
      status: 'running',
      step: 3,
      turn_count: 1,
      queued: [
        {
          id: 'q_1',
          entry_id: 'e_q_1',
          message: {
            role: 'user',
            content: [
              { type: 'text', text: 'Approach: End the turn' },
              { type: 'image', data: '...' },
            ],
          },
          queued_at: 1,
        },
        { id: 'q_2', entry_id: 'e_q_2', message: { role: 'user', content: [] }, queued_at: 2 },
      ],
    }
    expect(turnPositionOf(report)).toStrictEqual({
      turnId: 'turn_7',
      step: 3,
      queuedTexts: ['Approach: End the turn', ''],
    })
  })

  it('a lean report without a queue reads as an empty queue', () => {
    const report = { session_id: 'sess_1', turn_id: 'turn_7', status: 'completed', step: 2, turn_count: 1 }
    expect(turnPositionOf(report)).toStrictEqual({ turnId: 'turn_7', step: 2, queuedTexts: [] })
  })

  it('a null report means the session has no turn record', () => {
    // status.rs `handle`: `Ok(None)` when `get_turn` finds no record.
    expect(turnPositionOf(null)).toBeNull()
  })

  it('a report without a usable turn_id is unknown, not "no record"', () => {
    expect(turnPositionOf({ session_id: 'sess_1' })).toBeUndefined()
    expect(turnPositionOf({ session_id: 'sess_1', turn_id: null })).toBeUndefined()
    expect(turnPositionOf({ session_id: 'sess_1', turn_id: '  ' })).toBeUndefined()
  })

  it('any other value is unknown', () => {
    expect(turnPositionOf(undefined)).toBeUndefined()
    expect(turnPositionOf('turn_7')).toBeUndefined()
    expect(turnPositionOf(['turn_7'])).toBeUndefined()
    expect(turnPositionOf(42)).toBeUndefined()
  })
})

describe('movedOn', () => {
  // viewOf() asks in turn_7.
  const view = viewOf(APPROACH)
  const at = (turnId: string): TurnPosition => ({ turnId, step: 1, queuedTexts: [] })

  it('is false while the asking turn is current or the read is unknown', () => {
    expect(movedOn(view, at('turn_7'))).toBe(false)
    expect(movedOn(view, undefined)).toBe(false)
  })

  it('is true once the session is on another turn or has no record', () => {
    expect(movedOn(view, at('turn_8'))).toBe(true)
    expect(movedOn(view, null)).toBe(true)
  })
})

describe('sendLanded', () => {
  const TEXT = 'Approach: End the turn'
  const at = (turnId: string, step: number, queuedTexts: string[] = []): TurnPosition => ({
    turnId,
    step,
    queuedTexts,
  })

  it('landed when the text is parked in the queue (sent mid-stream)', () => {
    expect(sendLanded(at('turn_7', 2), at('turn_7', 2, ['other', TEXT]), TEXT)).toBe(true)
    // Even without a position before the send.
    expect(sendLanded(undefined, at('turn_7', 2, [TEXT]), TEXT)).toBe(true)
  })

  it('landed when the session moved to another turn', () => {
    expect(sendLanded(at('turn_7', 2), at('turn_8', 0), TEXT)).toBe(true)
  })

  it('landed when the same turn stepped on (the queue drained into it)', () => {
    expect(sendLanded(at('turn_7', 2), at('turn_7', 3), TEXT)).toBe(true)
  })

  it('landed when a session without a record now has one', () => {
    expect(sendLanded(null, at('turn_1', 0), TEXT)).toBe(true)
  })

  it('did not land while nothing changed', () => {
    expect(sendLanded(at('turn_7', 2), at('turn_7', 2), TEXT)).toBe(false)
    expect(sendLanded(at('turn_7', 2), at('turn_7', 2, ['something else']), TEXT)).toBe(false)
  })

  it('proves nothing on an unknown read after, or no position before and no queue match', () => {
    expect(sendLanded(at('turn_7', 2), undefined, TEXT)).toBe(false)
    expect(sendLanded(at('turn_7', 2), null, TEXT)).toBe(false)
    expect(sendLanded(undefined, at('turn_8', 0), TEXT)).toBe(false)
  })
})

describe('askCardState', () => {
  it('is open before any send while nothing is settled', () => {
    expect(askCardState(undefined, 'idle')).toBe('open')
  })

  it('is sending after Send until the send lands', () => {
    expect(askCardState(undefined, 'sending')).toBe('sending')
  })

  it('is answered or dismissed once settled, whatever the send phase', () => {
    for (const phase of ['idle', 'sending', 'unconfirmed', 'failed'] as const) {
      expect(askCardState('answered', phase)).toBe('answered')
      expect(askCardState('dismissed', phase)).toBe('dismissed')
    }
  })

  it('is not sent when the reads ran out with nothing landed', () => {
    expect(askCardState(undefined, 'unconfirmed')).toBe('not-sent')
  })

  it('is failed when compose threw', () => {
    expect(askCardState(undefined, 'failed')).toBe('failed')
  })
})

/** A stand-in for `host.iii`: handlers by full id, observers as registered. */
function fakeIii() {
  const handlers = new Map<string, (payload: unknown) => void>()
  const observers: { source: { function_id: string; filters?: Record<string, unknown> }; target: string }[] = []
  const iii = {
    browserId: 'console-tab',
    on(functionId: string, handler: (payload: unknown) => void) {
      handlers.set(`${functionId}::console-tab`, handler)
      return () => handlers.delete(`${functionId}::console-tab`)
    },
    observe(source: { function_id: string; filters?: Record<string, unknown> }, target: string) {
      const row = { source, target }
      observers.push(row)
      return () => observers.splice(observers.indexOf(row), 1)
    },
  }
  /** What the engine does when `function_id` runs: fire every observer of it. */
  const fire = (function_id: string, event: unknown) => {
    for (const { source, target } of observers) {
      if (source.function_id === function_id) handlers.get(target)?.(event)
    }
  }
  return { iii, handlers, observers, fire }
}

describe('watchAskSession', () => {
  it('hears a settlement written for its session from anywhere (another tab answered)', () => {
    const { iii, observers, fire } = fakeIii()
    const onChange = vi.fn()
    watchAskSession(iii, 's1', 'q1-a', onChange)

    expect(observers.some((o) => o.source.function_id === 'state::on-changed')).toBe(false)
    const settlement = observers.find((o) => o.source.function_id === 'harness::ask::settle')
    expect(settlement?.source.filters).toEqual({
      'input.session_id': { $eq: 's1' },
    })
    fire('harness::ask::settle', { session_id: 's1', question_id: 'q1', outcome: 'answered' })
    expect(onChange).toHaveBeenCalledWith('settlements')
  })

  it('hears its session\'s turns start and end (the chat moved on)', () => {
    const { iii, observers, fire } = fakeIii()
    const onChange = vi.fn()
    watchAskSession(iii, 's1', 'q1-a', onChange)

    for (const fn of ['harness::on-turn-started', 'harness::on-turn-completed']) {
      expect(observers.find((o) => o.source.function_id === fn)?.source.filters).toEqual({
        'input.session_id': { $eq: 's1' },
      })
    }
    fire('harness::on-turn-started', { session_id: 's1', turn_id: 't2' })
    fire('harness::on-turn-completed', { session_id: 's1', turn_id: 't2' })
    expect(onChange.mock.calls).toEqual([['turn'], ['turn']])
  })

  it('ignores another session\'s events', () => {
    const { iii, fire } = fakeIii()
    const onChange = vi.fn()
    watchAskSession(iii, 's1', 'q1-a', onChange)
    fire('harness::ask::settle', { session_id: 's2', question_id: 'q2', outcome: 'answered' })
    fire('harness::on-turn-started', { session_id: 's2', turn_id: 't9' })
    expect(onChange).not.toHaveBeenCalled()
  })

  it('two mounts of one card keep separate handlers, and each disposes only its own', () => {
    const { iii, handlers, observers, fire } = fakeIii()
    const first = vi.fn()
    const second = vi.fn()
    const offFirst = watchAskSession(iii, 's1', 'q1-a', first)
    watchAskSession(iii, 's1', 'q1-b', second)
    offFirst()

    fire('harness::on-turn-started', { session_id: 's1', turn_id: 't2' })
    expect(first).not.toHaveBeenCalled()
    expect(second).toHaveBeenCalledWith('turn')
    // The observers address the handlers by their per-tab id.
    for (const { target } of observers) expect(handlers.has(target)).toBe(true)
  })
})

describe('durable asks', () => {
  const entry: AskEntry = { session_id: 'sess_1', question_id: 'call_ask_1', state: 'open' }

  it('reads recommended and about from accepted output, and preselects only recommendations', () => {
    const about = { class: 'security', why: 'Protect credentials', ticket: 'KAN-1', blocks: ['KAN-2'] }
    const parsed = parseAsk(
      wrappedRow(
        okOutput({
          ...DETAILS,
          about,
          questions: [
            {
              ...REQUEST.questions[0],
              options: [{ label: 'Isolate', recommended: true }, { label: 'Share' }],
            },
          ],
        }),
      ),
    )!
    expect(parsed.about).toEqual(about)
    expect(recommendedSelection(parsed.questions[0])).toEqual({ picked: ['Isolate'] })
    expect(recommendedSelection(APPROACH)).toEqual({ picked: [] })
  })

  it('preserves structured choices, free text and skips in question order', () => {
    expect(
      structuredAnswers(viewOf(APPROACH, CHANNELS), [
        { picked: ['Pause the turn'], other: ' Later ' },
        { picked: ['Slack', 'Console'], other: ' Email ' },
      ]),
    ).toEqual([
      { header: 'Approach', other: 'Later' },
      { header: 'Channels', choices: ['Console', 'Slack'], other: 'Email' },
    ])
    expect(structuredAnswers(viewOf(APPROACH), [{ picked: [], skipped: true }])).toEqual([
      { header: 'Approach', skipped: true },
    ])
    expect(structuredAnswers(viewOf(APPROACH), [{ picked: [] }])).toBeNull()
  })

  it('offers dismissal only for scope, routine and run health', () => {
    expect(mayDismiss(VIEW)).toBe(true)
    for (const kind of ['scope', 'routine', 'run_health', 'security', 'publish', 'external_cost', 'data']) {
      expect(mayDismiss({ ...VIEW, about: { class: kind } })).toBe(['scope', 'routine', 'run_health'].includes(kind))
    }
  })

  it('uses durable outcomes instead of a legacy settlement or local failure', () => {
    expect(askCardState('answered', 'idle', entry)).toBe('open')
    expect(askCardState('answered', 'idle', { ...entry, state: 'expired' })).toBe('open')
    expect(askCardState(undefined, 'failed', { ...entry, state: 'answering' })).toBe('sending')
    expect(askCardState(undefined, 'failed', { ...entry, state: 'withdrawn' })).toBe('withdrawn')
    expect(askCardState(undefined, 'sending', { ...entry, state: 'answered' })).toBe('answered')
  })

  it('looks beyond the first page before deciding an ask is absent', async () => {
    const call = vi
      .fn()
      .mockResolvedValueOnce({ entries: [], cursor: 'next' })
      .mockResolvedValueOnce({ entries: [entry] })
    expect(await readAskEntry({ call }, 'sess_1', 'call_ask_1')).toEqual(entry)
    expect(call.mock.calls[1][1]).toEqual({ session_id: 'sess_1', limit: 200, cursor: 'next' })
  })

  it('allows the legacy path only after a successful complete empty read', async () => {
    expect(await readAskEntry({ call: vi.fn().mockResolvedValue({ entries: [] }) }, 's', 'q')).toBeNull()
    await expect(readAskEntry({ call: vi.fn().mockRejectedValue(new Error('offline')) }, 's', 'q')).rejects.toThrow(
      'offline',
    )
    await expect(readAskEntry({ call: vi.fn().mockResolvedValue({}) }, 's', 'q')).rejects.toThrow('Could not read')
  })

  // Prevents: a spawn held at the day's limit with no card in its chat, or
  // with another call's.
  it('finds the card a held spawn waits on by its call', async () => {
    const held = (callId: string, deliverTo = 'harness::spawn', sessionId = 's1') => ({
      session_id: sessionId,
      question_id: `sp_t1_${callId}`,
      turn_id: 't1',
      deliver_to: deliverTo,
      permission: { tool_use_id: callId },
      about: { class: 'external_cost' },
      questions: [
        {
          header: 'Sub-agents',
          question: 'Start more?',
          options: [{ label: 'Only this one' }, { label: "Don't start it" }],
          free_text: false,
        },
      ],
    })
    const call = vi
      .fn()
      .mockResolvedValueOnce({ entries: [held('c1'), held('c2', 'claude-code')], cursor: 'next' })
      .mockResolvedValueOnce({ entries: [held('c2', undefined, 'another chat'), held('c2')] })
    const view = await readHeldSpawn({ call }, { callId: 'c2', sessionId: 's1' })
    expect(view).toMatchObject({ questionId: 'sp_t1_c2', sessionId: 's1', turnId: 't1' })
    expect(view?.questions[0]).toMatchObject({ freeText: false, options: [{ label: 'Only this one' }, {}] })
    expect(mayDismiss(view!)).toBe(false)
    expect(await readHeldSpawn({ call: vi.fn().mockResolvedValue({ entries: [] }) }, { callId: 'c2' })).toBeNull()
  })

  // Prevents: a chat that waits with no card because one look for it failed.
  it('finds the card on the next look after one that failed, and looks no more', async () => {
    const card = {
      session_id: 's1',
      question_id: 'sp_t1_c1',
      turn_id: 't1',
      deliver_to: 'harness::spawn',
      permission: { tool_use_id: 'c1' },
      questions: [{ header: 'Sub-agents', question: 'Start more?', options: [{ label: 'Only this one' }] }],
    }
    const { iii, fire } = fakeIii()
    const call = vi
      .fn()
      .mockRejectedValueOnce(new Error('timeout'))
      .mockResolvedValueOnce({ entries: [card] })
    const onFound = vi.fn()
    const watch = watchHeldSpawn({ ...iii, call }, { callId: 'c1', sessionId: 's1' }, 'x', onFound)
    await vi.waitFor(() => expect(onFound).toHaveBeenLastCalledWith('failed'))
    watch.read()
    await vi.waitFor(() => expect(onFound).toHaveBeenLastCalledWith(expect.objectContaining({ questionId: 'sp_t1_c1' })))
    fire('harness::on-ask', {})
    expect(call).toHaveBeenCalledTimes(2)
    // Another card's answer is not this one's; its own puts the task back.
    fire('harness::on-ask-settled', { session_id: 's1', question_id: 'sp_t1_c2' })
    expect(onFound).toHaveBeenCalledTimes(2)
    fire('harness::on-ask-settled', { session_id: 's1', question_id: 'sp_t1_c1' })
    expect(onFound).toHaveBeenLastCalledWith('settled')
    watch.stop()
  })

  // Prevents: an answered card that stays, when the answer from another tab
  // comes between the harness reading its list and the reply.
  it('shows no card that was answered while it was looked up', async () => {
    const card = (callId: string) => ({
      session_id: 's1',
      question_id: `sp_t1_${callId}`,
      turn_id: 't1',
      deliver_to: 'harness::spawn',
      permission: { tool_use_id: callId },
      questions: [{ header: 'Sub-agents', question: 'Start more?', options: [{ label: 'Only this one' }] }],
    })
    for (const [settled, shown] of [
      ['sp_t1_c1', 'settled'],
      ['sp_t1_c2', expect.objectContaining({ questionId: 'sp_t1_c1' })],
    ]) {
      const { iii, fire } = fakeIii()
      let reply = (_: unknown) => {}
      const call = vi.fn().mockImplementation(() => new Promise((resolve) => (reply = resolve)))
      const onFound = vi.fn()
      const watch = watchHeldSpawn({ ...iii, call }, { callId: 'c1', sessionId: 's1' }, 'x', onFound)
      fire('harness::on-ask-settled', { session_id: 's1', question_id: settled })
      reply({ entries: [card('c1')] })
      await vi.waitFor(() => expect(onFound.mock.calls).toEqual([[shown]]))
      watch.stop()
    }
  })

  it("reads a spawn's task as text", () => {
    expect(spawnTask({ task: 'Fix the test' })).toBe('Fix the test')
    const blocks = [{ type: 'text', text: 'Fix' }, { type: 'image' }, { type: 'text', text: 'this' }]
    expect(spawnTask({ task: { role: 'custom', content: blocks } })).toBe('Fix\nthis')
    expect(spawnTask({})).toBeNull()
  })

  it('hears durable settles in another tab and ignores other sessions', () => {
    const { iii, fire } = fakeIii()
    const onChange = vi.fn()
    watchAskSession(iii, 'sess_1', 'durable', onChange)
    fire('harness::on-ask-settled', { ...entry, state: 'withdrawn' })
    fire('harness::on-ask-settled', { ...entry, session_id: 'other' })
    expect(onChange.mock.calls).toEqual([['ask']])
  })
})

describe('detailLines', () => {
  it('breaks a semicolon inventory into a label and one item a line', () => {
    expect(
      detailLines('You get: INDEX.md (kept by me); map/<area>.md x14; world.md; VISION.md, all in /Users/me/x'),
    ).toEqual({
      label: 'You get:',
      items: ['INDEX.md (kept by me)', 'map/<area>.md x14', 'world.md', 'VISION.md, all in /Users/me/x'],
    })
  })

  it('lists parts without a label as they are', () => {
    expect(detailLines('a.md; b.md; c.md;')).toEqual({ label: '', items: ['a.md', 'b.md', 'c.md'] })
  })

  it('leaves prose with fewer than three parts alone', () => {
    expect(detailLines('Both work; pick one.')).toBeNull()
  })

  it('leaves text the agent already broke into lines alone', () => {
    expect(detailLines('a; b; c\nd; e')).toBeNull()
  })

  it('leaves code alone: semicolons in code are not a list', () => {
    for (const code of [
      'Change the loop to for (i = 0; i < n; i++) and rebuild.',
      'Set a = 1; b = 2; c = 3 before the run.',
      'It runs init(); load(); start() in order.',
      'Guard it: if (ok) { a(); b(); c(); }',
      'Run `npm ci; npm test; npm run build` first.',
      'Use x && y; then a || b; then z++ last.',
      'const f = (a) => a; f(1); f(2)',
    ]) {
      expect(detailLines(code), code).toBeNull()
    }
  })

  it('still lists an inventory with parentheses and placeholders', () => {
    expect(detailLines('Files: src/a.ts (new); src/<name>.ts x3; README.md (updated)')).toEqual({
      label: 'Files:',
      items: ['src/a.ts (new)', 'src/<name>.ts x3', 'README.md (updated)'],
    })
  })
})
