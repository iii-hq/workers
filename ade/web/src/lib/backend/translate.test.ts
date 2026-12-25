import { describe, expect, it } from 'vitest'
import type {
  PendingApprovalRecord,
  PendingResolvedEvent,
  TurnCompletedEvent,
} from '@/types/iii-agent-event'
import type { HarnessSendResponse } from './harness-send'
import {
  isTerminalSource,
  type TurnSourceEvent,
  translateTurnSource,
} from './translate'

function pendingRecord(
  over: Partial<PendingApprovalRecord> = {},
): PendingApprovalRecord {
  return {
    function_call_id: 'fc-1',
    function_id: 'shell::fs::write',
    session_id: 'sess-a',
    turn_id: 't-1',
    arguments_excerpt: { path: '/tmp/x' },
    pending_at: 0,
    expires_at: 1_000,
    status: 'pending',
    ...over,
  }
}

describe('translateTurnSource — approvals', () => {
  it('maps approval-created to a pending fcall-start carrying the redacted args', () => {
    const event: TurnSourceEvent = {
      kind: 'approval-created',
      record: pendingRecord(),
    }
    expect(translateTurnSource(event)).toEqual([
      {
        kind: 'fcall-start',
        functionId: 'shell::fs::write',
        input: { path: '/tmp/x' },
        pendingApproval: true,
        functionCallId: 'fc-1',
        sessionId: 'sess-a',
        pendingAt: 0,
      },
    ])
  })

  it('carries since when the call waits, which tells two holds of it apart', () => {
    const [start] = translateTurnSource({
      kind: 'approval-created',
      record: pendingRecord({ pending_at: 1_800 }),
    })
    expect(start).toMatchObject({ functionCallId: 'fc-1', pendingAt: 1_800 })
  })

  it('carries the record namespace onto the pending fcall-start', () => {
    const [start] = translateTurnSource({
      kind: 'approval-created',
      record: pendingRecord({ namespace: 'laptop' }),
    })
    expect(start).toMatchObject({
      kind: 'fcall-start',
      functionId: 'shell::fs::write',
      namespace: 'laptop',
    })
  })

  it('says the person is asked about the function every time (D-193)', () => {
    const [start] = translateTurnSource({
      kind: 'approval-created',
      record: pendingRecord({ every_time: true }),
    })
    expect(start).toMatchObject({ asksEveryTime: true })
  })

  it('carries what the call does in the words of the gate', () => {
    const asks = (over: Partial<PendingApprovalRecord>) => {
      const record = pendingRecord(over)
      const [start] = translateTurnSource({ kind: 'approval-created', record })
      return start.kind === 'fcall-start' ? start.asks : null
    }
    const words = 'Read the conversation “Revisor de logs”'
    expect(asks({ words })).toEqual({ words, cut: false })
    expect(asks({ words, words_cut: true })).toEqual({ words, cut: true })
    expect(asks({})).toBeUndefined()
  })

  it('defaults input to {} when the record omits arguments_excerpt', () => {
    const event: TurnSourceEvent = {
      kind: 'approval-created',
      record: pendingRecord({ arguments_excerpt: undefined }),
    }
    expect(translateTurnSource(event)).toEqual([
      {
        kind: 'fcall-start',
        functionId: 'shell::fs::write',
        input: {},
        pendingApproval: true,
        functionCallId: 'fc-1',
        sessionId: 'sess-a',
        pendingAt: 0,
      },
    ])
  })

  it('maps a filesystem_access record to fcall-start carrying filesystemAccess', () => {
    const event: TurnSourceEvent = {
      kind: 'approval-created',
      record: pendingRecord({
        kind: 'filesystem_access',
        function_id: 'shell::fs::read',
        access_request: {
          requested_root: '/abs/existing/dir',
          attempted_path: '/abs/existing/dir/secret.txt',
          error_code: 'S215',
        },
      }),
    }
    expect(translateTurnSource(event)).toEqual([
      {
        kind: 'fcall-start',
        functionId: 'shell::fs::read',
        input: { path: '/tmp/x' },
        pendingApproval: true,
        functionCallId: 'fc-1',
        sessionId: 'sess-a',
        pendingAt: 0,
        filesystemAccess: {
          requestedRoot: '/abs/existing/dir',
          attemptedPath: '/abs/existing/dir/secret.txt',
          errorCode: 'S215',
        },
      },
    ])
  })

  it.each([
    [
      'another namespace',
      { namespace: 'laptop', implicit_namespace: 'main' },
      true,
    ],
    ['no implicit namespace', { namespace: 'laptop' }, true],
    [
      'the implicit namespace',
      { namespace: 'main', implicit_namespace: 'main' },
      false,
    ],
    ['no namespace', {}, false],
  ])('filesystemAccess.onceOnly for %s', (_n, extra, once) => {
    const [t] = translateTurnSource({
      kind: 'approval-created',
      record: pendingRecord({
        kind: 'filesystem_access',
        access_request: {
          requested_root: '/abs/d',
          attempted_path: '/abs/d/f',
          error_code: 'S215',
        },
        ...extra,
      }),
    })
    const fa = (t as { filesystemAccess: { onceOnly?: boolean } })
      .filesystemAccess
    expect(fa.onceOnly).toBe(once ? true : undefined)
  })

  it('omits filesystemAccess for a plain function-call record (kind absent)', () => {
    const event: TurnSourceEvent = {
      kind: 'approval-created',
      record: pendingRecord(),
    }
    const [translated] = translateTurnSource(event)
    expect(translated).not.toHaveProperty('filesystemAccess')
  })

  it('omits filesystemAccess when kind is filesystem_access but access_request.requested_root is missing', () => {
    const event: TurnSourceEvent = {
      kind: 'approval-created',
      record: pendingRecord({ kind: 'filesystem_access' }),
    }
    const [translated] = translateTurnSource(event)
    expect(translated).not.toHaveProperty('filesystemAccess')
  })

  it('maps approval-resolved to fcall-approval-cleared (result arrives via the transcript)', () => {
    const resolved: PendingResolvedEvent = {
      function_call_id: 'fc-1',
      function_id: 'shell::fs::write',
      session_id: 'sess-a',
      turn_id: 't-1',
      outcome: 'allow',
      pending_at: 3,
      resolved_at: 5,
    }
    const event: TurnSourceEvent = {
      kind: 'approval-resolved',
      event: resolved,
    }
    expect(translateTurnSource(event)).toEqual([
      {
        kind: 'fcall-approval-cleared',
        functionCallId: 'fc-1',
        pendingAt: 3,
        resolvedAt: 5,
        running: true,
      },
    ])
  })

  it('does not flip a denied call to running on approval-resolved', () => {
    const resolved: PendingResolvedEvent = {
      function_call_id: 'fc-1',
      function_id: 'shell::fs::write',
      session_id: 'sess-a',
      turn_id: 't-1',
      outcome: 'deny',
      resolved_at: 5,
    }
    const event: TurnSourceEvent = {
      kind: 'approval-resolved',
      event: resolved,
    }
    expect(translateTurnSource(event)).toEqual([
      {
        kind: 'fcall-approval-cleared',
        functionCallId: 'fc-1',
        resolvedAt: 5,
        running: false,
      },
    ])
  })
})

describe('translateTurnSource — turn-completed', () => {
  function completed(over: Partial<TurnCompletedEvent>): TurnSourceEvent {
    return {
      kind: 'turn-completed',
      event: {
        session_id: 'sess-a',
        turn_id: 't-1',
        status: 'completed',
        timestamp: 0,
        ...over,
      },
    }
  }

  it('maps a clean completion to assistant-end only', () => {
    expect(translateTurnSource(completed({ status: 'completed' }))).toEqual([
      { kind: 'assistant-end' },
    ])
  })

  it('emits an aborted stop-reason before assistant-end on cancellation', () => {
    expect(
      translateTurnSource(
        completed({ status: 'cancelled', reason: 'stopped' }),
      ),
    ).toEqual([
      {
        kind: 'stop-reason',
        reason: 'aborted',
        message: 'stopped',
        entryId: 'e_t-1_stopped',
      },
      { kind: 'assistant-end' },
    ])
  })

  it('surfaces the failure message as an error stop-reason', () => {
    expect(
      translateTurnSource(
        completed({ status: 'failed', result_error: 'provider exploded' }),
      ),
    ).toEqual([
      {
        kind: 'stop-reason',
        reason: 'error',
        message: 'provider exploded',
        entryId: 'e_t-1_error',
        partialResultAvailable: false,
      },
      { kind: 'assistant-end' },
    ])
  })

  it('omits the message when a failed turn carries no reason', () => {
    expect(translateTurnSource(completed({ status: 'failed' }))).toEqual([
      {
        kind: 'stop-reason',
        reason: 'error',
        message: undefined,
        entryId: 'e_t-1_error',
        partialResultAvailable: false,
      },
      { kind: 'assistant-end' },
    ])
  })

  it('treats a legacy completed result_error as a visible failure', () => {
    expect(
      translateTurnSource(
        completed({
          status: 'completed',
          result: 'best effort',
          result_error: 'schema mismatch',
        }),
      ),
    ).toEqual([
      {
        kind: 'stop-reason',
        reason: 'error',
        message: 'schema mismatch',
        entryId: 'e_t-1_error',
        partialResultAvailable: true,
      },
      { kind: 'assistant-end' },
    ])
  })

  it('flags only turn-completed as terminal', () => {
    expect(isTerminalSource(completed({ status: 'completed' }))).toBe(true)
    expect(
      isTerminalSource({ kind: 'approval-created', record: pendingRecord() }),
    ).toBe(false)
  })

  it('keeps streaming past a non-terminal completion (still observing)', () => {
    expect(
      isTerminalSource(completed({ status: 'completed', terminal: false })),
    ).toBe(false)
    // Explicit terminal and legacy flag-less events both end the stream.
    expect(
      isTerminalSource(completed({ status: 'completed', terminal: true })),
    ).toBe(true)
  })
})

describe('translateTurnSource — pre-content turn status', () => {
  function sendResolved(
    over: Partial<HarnessSendResponse> = {},
  ): TurnSourceEvent {
    return {
      kind: 'send-resolved',
      response: {
        session_id: 'sess-a',
        turn_id: 't-1',
        accepted: true,
        ...over,
      },
    }
  }

  it('maps a plain accepted send to phase accepted', () => {
    expect(translateTurnSource(sendResolved())).toEqual([
      { kind: 'turn-status', phase: 'accepted' },
    ])
  })

  it('carries the effort the harness chose for a lowest request', () => {
    expect(
      translateTurnSource(
        sendResolved({
          reasoning: { thinking_level: 'low', reasoning_effort: 'low' },
        }),
      ),
    ).toEqual([
      { kind: 'turn-status', phase: 'accepted', reasoningEffort: 'low' },
    ])
    // A model with no effort choices: the provider decides, the slider reads Default.
    expect(translateTurnSource(sendResolved({ reasoning: {} }))).toEqual([
      { kind: 'turn-status', phase: 'accepted', reasoningEffort: 'default' },
    ])
  })

  it('maps a merged send to phase merged', () => {
    expect(translateTurnSource(sendResolved({ merged: true }))).toEqual([
      { kind: 'turn-status', phase: 'merged' },
    ])
  })

  it('maps a queued send to phase queued, even when also flagged merged', () => {
    expect(
      translateTurnSource(sendResolved({ queued: true, merged: true })),
    ).toEqual([{ kind: 'turn-status', phase: 'queued' }])
  })

  it('maps turn-started to phase started', () => {
    const event: TurnSourceEvent = {
      kind: 'turn-started',
      event: { session_id: 'sess-a', turn_id: 't-1', timestamp: 0 },
    }
    expect(translateTurnSource(event)).toEqual([
      { kind: 'turn-status', phase: 'started' },
    ])
  })

  it('is not terminal for send-resolved or turn-started', () => {
    expect(isTerminalSource(sendResolved())).toBe(false)
    expect(
      isTerminalSource({
        kind: 'turn-started',
        event: { session_id: 'sess-a', turn_id: 't-1', timestamp: 0 },
      }),
    ).toBe(false)
  })
})
