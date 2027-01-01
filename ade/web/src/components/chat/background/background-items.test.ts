import { describe, expect, it } from 'vitest'
import {
  appendEvents,
  type BackgroundItem,
  backgroundFunctions,
  backgroundHarness,
  chipLabel,
  collapseCarriageReturns,
  endedLine,
  formatClock,
  itemOutcome,
  itemSource,
  itemStatus,
  itemTitle,
  itemTone,
  liveLine,
  MONITOR_EVENTS_KEPT,
  mergeListed,
  mergeNotice,
  monitorOutcome,
  oldestLiveStart,
  parseBackgroundItem,
  parseBackgroundList,
  parseBackgroundListAnswer,
  parseBackgroundNotice,
  parseMonitorRead,
  parseShellRead,
  type StoppedBy,
  stopReason,
  trayItems,
  traySummary,
} from './background-items'

const T0 = 1_765_357_200_000

/** The wire shape (acp-client 0.1.9's README "Background shells and monitors", H26). */
function wire(extra: Record<string, unknown> = {}) {
  return {
    id: 'bpn6s5zzb',
    kind: 'shell',
    n: 1,
    tool_call_id: 'toolu_01Dev',
    command: 'npm run dev',
    description: 'Start the dev server',
    state: 'running',
    started_at_ms: T0,
    deadline_ms: T0 + 1_800_000,
    last_line: 'POST /webhooks/deliver 202 38 ms',
    bytes: 412,
    ...extra,
  }
}

function item(extra: Partial<BackgroundItem> = {}): BackgroundItem {
  return {
    id: 'b1',
    kind: 'shell',
    n: 1,
    toolCallId: 'toolu_1',
    command: 'npm run dev',
    state: 'running',
    startedAtMs: T0,
    bytes: 0,
    ...extra,
  }
}

describe('parsing the wire', () => {
  it('reads an item, camel-cased, without the fields it lacks', () => {
    expect(parseBackgroundItem(wire())).toEqual({
      id: 'bpn6s5zzb',
      kind: 'shell',
      n: 1,
      toolCallId: 'toolu_01Dev',
      command: 'npm run dev',
      description: 'Start the dev server',
      state: 'running',
      startedAtMs: T0,
      deadlineMs: T0 + 1_800_000,
      lastLine: 'POST /webhooks/deliver 202 38 ms',
      bytes: 412,
    })
  })

  it('keeps exit_code for exited only, null when Claude Code wrote unknown', () => {
    expect(
      parseBackgroundItem(wire({ state: 'exited', exit_code: 1 }))?.exitCode,
    ).toBe(1)
    expect(
      parseBackgroundItem(wire({ state: 'exited', exit_code: null }))?.exitCode,
    ).toBeNull()
    expect(
      parseBackgroundItem(wire({ state: 'stopped', exit_code: 0 })),
    ).not.toHaveProperty('exitCode')
  })

  it('gives a monitor its event count, zero when absent', () => {
    expect(
      parseBackgroundItem(wire({ kind: 'monitor', event_count: 34 }))
        ?.eventCount,
    ).toBe(34)
    expect(parseBackgroundItem(wire({ kind: 'monitor' }))?.eventCount).toBe(0)
  })

  it('skips an item without its identity, kind, state or start', () => {
    for (const broken of [
      wire({ id: '' }),
      wire({ tool_call_id: 7 }),
      wire({ kind: 'daemon' }),
      wire({ state: 'paused' }),
      wire({ started_at_ms: 'yesterday' }),
      null,
      [],
      'item',
    ]) {
      expect(parseBackgroundItem(broken)).toBeNull()
    }
    expect(
      parseBackgroundList({ items: [wire(), wire({ kind: 'x' })] }),
    ).toHaveLength(1)
    expect(parseBackgroundList({})).toEqual([])
  })

  it('reads a notice: the item, its change, a monitor events and stop_error', () => {
    const notice = parseBackgroundNotice({
      ...wire({ kind: 'monitor', event_count: 2 }),
      session_id: 's_1',
      change: 'events',
      events: [
        { seq: 1, at_ms: T0, line: 'event 1' },
        { seq: 2, at_ms: T0 + 1, line: 'oops', stderr: true },
        { seq: 'x', at_ms: T0, line: 'bad' },
      ],
      next: 2,
      stop_error: 'the agent refused',
    })
    expect(notice?.sessionId).toBe('s_1')
    expect(notice?.change).toBe('events')
    expect(notice?.events).toEqual([
      { seq: 1, atMs: T0, line: 'event 1' },
      { seq: 2, atMs: T0 + 1, line: 'oops', stderr: true },
    ])
    expect(notice?.next).toBe(2)
    expect(notice?.stopError).toBe('the agent refused')
    expect(parseBackgroundNotice(wire())).toBeNull()
  })

  it('reads a shell read and a monitor read', () => {
    expect(
      parseShellRead({
        id: 'b',
        kind: 'shell',
        state: 'exited',
        exit_code: 0,
        from: 0,
        next: 6,
        text: 'slept\n',
        more: false,
        truncated: false,
      }),
    ).toEqual({
      from: 0,
      next: 6,
      text: 'slept\n',
      more: false,
      truncated: false,
    })
    expect(parseShellRead({ next: 1 })).toBeNull()
    expect(
      parseMonitorRead({
        events: [{ seq: 3, at_ms: T0, line: 'event 3' }],
        next: 3,
        more: true,
        truncated: true,
      }),
    ).toEqual({
      events: [{ seq: 3, atMs: T0, line: 'event 3' }],
      next: 3,
      more: true,
      truncated: true,
    })
  })
})

describe('the tray', () => {
  it('lists what runs and what ended in the last minute, oldest first', () => {
    const now = T0 + 600_000
    const items = [
      item({ id: 'late', startedAtMs: T0 + 5 }),
      item({ id: 'early', startedAtMs: T0 }),
      item({
        id: 'recent',
        state: 'exited',
        exitCode: 0,
        endedAtMs: now - 59_000,
      }),
      item({
        id: 'old',
        state: 'stopped',
        endedAtMs: now - 61_000,
      }),
      item({ id: 'stopping', state: 'stopping', startedAtMs: T0 + 9 }),
    ]
    expect(trayItems(items, now).map((i) => i.id)).toEqual([
      'early',
      'recent',
      'late',
      'stopping',
    ])
  })

  it('counts what runs: "2 shells · 1 monitor", and the oldest clock', () => {
    const items = [
      item({ id: 'a', startedAtMs: T0 + 10 }),
      item({ id: 'b', state: 'stopping', startedAtMs: T0 + 5 }),
      item({ id: 'c', kind: 'monitor', startedAtMs: T0 + 20 }),
      item({ id: 'd', state: 'exited', exitCode: 0, startedAtMs: T0 }),
    ]
    expect(traySummary(items)).toBe('2 shells · 1 monitor')
    expect(traySummary([item()])).toBe('1 shell')
    expect(traySummary([item({ kind: 'monitor', state: 'lost' })])).toBe('')
    expect(oldestLiveStart(items)).toBe(T0 + 5)
    expect(oldestLiveStart([])).toBeUndefined()
  })

  it('formats how long something has run', () => {
    expect(formatClock(4_000)).toBe('4s')
    expect(formatClock(252_000)).toBe('4m 12s')
    expect(formatClock(125_000)).toBe('2m 05s')
    expect(formatClock(3_723_000)).toBe('1h 02m')
    expect(formatClock(-5)).toBe('0s')
  })

  it('says how it ended', () => {
    const ended = { startedAtMs: T0, endedAtMs: T0 + 240_000 }
    expect(itemOutcome(item())).toBeNull()
    expect(itemOutcome(item({ ...ended, state: 'exited', exitCode: 0 }))).toBe(
      'Exited 0 · 4m 00s',
    )
    expect(itemOutcome(item({ ...ended, state: 'exited', exitCode: 1 }))).toBe(
      'Exited 1 · 4m 00s',
    )
    expect(
      itemOutcome(item({ ...ended, state: 'exited', exitCode: null })),
    ).toBe('Exited · 4m 00s')
    expect(itemOutcome(item({ ...ended, state: 'stopped' }))).toBe(
      'Stopped · 4m 00s',
    )
    expect(itemOutcome(item({ state: 'lost' }))).toBe('Lost')
    expect(
      monitorOutcome(
        item({
          kind: 'monitor',
          state: 'exited',
          exitCode: 0,
          eventCount: 34,
          startedAtMs: T0,
          endedAtMs: T0 + 720_000,
        }),
      ),
    ).toBe('Ended · 34 events · 12m 00s')
  })

  it('tones (W2-P22): green only while it runs, red for a nonzero exit or lost, the rest neutral', () => {
    expect(itemTone(item())).toBe('live')
    expect(itemTone(item({ state: 'stopping' }))).toBe('stopping')
    expect(itemTone(item({ state: 'exited', exitCode: 0 }))).toBe('ended')
    expect(itemTone(item({ state: 'exited', exitCode: 2 }))).toBe('alert')
    expect(itemTone(item({ state: 'exited', exitCode: null }))).toBe('ended')
    expect(itemTone(item({ state: 'stopped' }))).toBe('ended')
    expect(itemTone(item({ state: 'lost' }))).toBe('alert')
  })

  it('words the line under the call (§3.4)', () => {
    expect(chipLabel(item({ n: 2 }))).toBe('Running in background · shell 2')
    expect(chipLabel(item({ state: 'stopping' }))).toBe('Stopping · shell 1')
    expect(chipLabel(item({ kind: 'monitor', eventCount: 34 }))).toBe(
      'Monitoring · 34 events',
    )
    expect(
      chipLabel(
        item({
          state: 'exited',
          exitCode: 0,
          startedAtMs: T0,
          endedAtMs: T0 + 240_000,
        }),
      ),
    ).toBe('Exited 0 · 4m 00s')
  })

  it('titles a row by its description, else its command', () => {
    expect(itemTitle(item({ description: 'Start the dev server' }))).toBe(
      'Start the dev server',
    )
    expect(itemTitle(item())).toBe('npm run dev')
    expect(itemTitle(item({ command: undefined, wsUrl: 'wss://x' }))).toBe(
      'wss://x',
    )
    expect(itemTitle(item({ command: undefined, n: 3 }))).toBe('shell 3')
  })

  it('says what runs and for how long, or the last line a monitor saw', () => {
    const now = T0 + 252_000
    expect(liveLine(item(), now)).toBe('npm run dev · 4m 12s')
    // The row's button turns into a spinner; the words say it, the clock runs on.
    expect(liveLine(item({ state: 'stopping' }), now)).toBe('Stopping · 4m 12s')
    const monitor = item({ kind: 'monitor', eventCount: 1 })
    expect(liveLine(monitor, T0 + 5_000)).toBe('1 event · 5s')
    expect(liveLine({ ...monitor, lastLine: 'rollout 2/3' }, now)).toBe(
      'rollout 2/3 · 4m 12s',
    )
  })

  it('says how long ago what just ended did', () => {
    const ended = { endedAtMs: T0 + 60_000, startedAtMs: T0 }
    const now = T0 + 80_000
    expect(
      endedLine(item({ ...ended, state: 'exited', exitCode: 1 }), now),
    ).toBe('Exited 1 · 20s ago')
    expect(endedLine(item({ state: 'lost' }), now)).toBe('Lost')
  })

  it('says how an opened item stands, then which one it is', () => {
    const now = T0 + 252_000
    expect(itemStatus(item(), now)).toEqual({
      state: 'Running',
      facts: 'shell 1 · 4m 12s',
    })
    expect(itemStatus(item({ state: 'stopping' }), now).state).toBe('Stopping')
    expect(itemStatus(item({ kind: 'monitor', eventCount: 7 }), now)).toEqual({
      state: 'Monitoring',
      facts: 'monitor 1 · 7 events · 4m 12s',
    })
    expect(
      itemStatus(
        item({ state: 'exited', exitCode: 1, endedAtMs: T0 + 60_000 }),
        now,
      ),
    ).toEqual({ state: 'Exited 1', facts: 'shell 1 · 1m 00s' })
  })

  it('leaves the credentials of a command out of both lines of its row', () => {
    const command = 'API_KEY=hunter2 make'
    // The command stands under a description too.
    const described = item({ command, description: 'Build it' })
    expect(liveLine(described, T0 + 5_000)).toBe('API_KEY=••• make · 5s')
    expect(itemTitle(item({ command }))).toBe('API_KEY=••• make')
    const socket = { command: undefined, wsUrl: 'wss://x.dev/?token=hunter2' }
    expect(itemTitle(item(socket))).toBe('wss://x.dev/?token=•••')
    // What the opened item shows and copies.
    expect(itemSource(described)).toBe(command)
  })
})

describe("the harness's background functions (H26)", () => {
  const row = (id: string, background: boolean) => ({
    id,
    capabilities: { background },
  })

  it("names the four functions after the harness's id", () => {
    expect(backgroundFunctions('claude-code')).toEqual({
      list: 'claude-code::background::list',
      read: 'claude-code::background::read',
      stop: 'claude-code::background::stop',
      onChanged: 'claude-code::background::on-changed',
    })
  })

  it('shows a harness whose row declares background and whose functions the engine has', () => {
    expect(
      backgroundHarness(row('claude-code', true), ['claude-code', 'other']),
    ).toBe('claude-code')
  })

  it('shows nothing without the capability, without the functions, or without a row', () => {
    // The functions alone are not enough: the row must declare it.
    expect(backgroundHarness(row('claude-code', false), ['claude-code'])).toBe(
      null,
    )
    // The row alone is not enough: an engine without the four functions.
    expect(backgroundHarness(row('claude-code', true), [])).toBe(null)
    expect(backgroundHarness(row('claude-code', true), ['codex'])).toBe(null)
    expect(backgroundHarness(null, ['claude-code'])).toBe(null)
  })
})

describe("the wire's additions (W1: transcript_session_id, stopped_by, now_ms, stop_error)", () => {
  it('reads the transcript that holds the call, and who stopped it', () => {
    const stopped = {
      transcript_session_id: 's_child',
      subagent_session_id: 's_child',
      state: 'stopped',
      stopped_by: 'user',
      ended_at_ms: T0 + 240_000,
    }
    const parsed = parseBackgroundItem(wire(stopped))
    expect(parseBackgroundItem(wire({ rev: 7 }))?.rev).toBe(7)
    expect(parseBackgroundItem(wire({ rev: -1 }))?.rev).toBeUndefined()
    expect(parsed).toMatchObject({
      transcriptSessionId: 's_child',
      subagentSessionId: 's_child',
      stoppedBy: 'user',
    })
    // null, an unknown value, or a state other than stopped: nothing.
    for (const extra of [
      { stopped_by: null },
      { stopped_by: 'output_limit' },
      { state: 'running', stopped_by: 'user' },
    ]) {
      expect(
        parseBackgroundItem(wire({ ...stopped, ...extra }))?.stoppedBy,
      ).toBeUndefined()
    }
  })

  it('says who stopped it: you, Claude, the deadline, or just stopped', () => {
    const stopped = (stoppedBy?: StoppedBy) =>
      item({ state: 'stopped', endedAtMs: T0 + 240_000, stoppedBy })
    expect(itemOutcome(stopped('user'))).toBe('Stopped by you · 4m 00s')
    expect(itemOutcome(stopped('agent'))).toBe('Stopped by Claude · 4m 00s')
    expect(itemOutcome(stopped('timeout'))).toBe('Timed out · 4m 00s')
    expect(itemOutcome(stopped())).toBe('Stopped · 4m 00s')
    expect(chipLabel(stopped('user'))).toBe('Stopped by you · 4m 00s')
    expect(
      monitorOutcome({ ...stopped('timeout'), kind: 'monitor', eventCount: 3 }),
    ).toBe('Timed out · 3 events · 4m 00s')
  })

  it("reads list's now_ms and each item's stop_error", () => {
    const answer = parseBackgroundListAnswer({
      items: [
        wire({ id: 'b1', stop_error: 'TaskStop failed' }),
        wire({ id: 'b2', tool_call_id: 'toolu_2' }),
      ],
      now_ms: 1_765_357_206_000,
    })
    expect(answer.nowMs).toBe(1_765_357_206_000)
    expect(answer.items.map((i) => i.id)).toEqual(['b1', 'b2'])
    expect(answer.stopErrors).toEqual({ b1: 'TaskStop failed' })
    expect(
      parseBackgroundNotice({
        ...wire(),
        session_id: 's_1',
        change: 'output',
        now_ms: 5,
      })?.nowMs,
    ).toBe(5)
  })
})

describe('what a shell and a stop say (parity with the apps)', () => {
  it("collapses a progress bar's carriage returns to the last frame", () => {
    expect(collapseCarriageReturns('plain\nlines')).toBe('plain\nlines')
    expect(
      collapseCarriageReturns(
        'npm ci\n\r[==   ] 20%\r[==== ] 80%\r[=====] 100%\ndone\n',
      ),
    ).toBe('npm ci\n[=====] 100%\ndone\n')
    // CRLF ends a line as LF does; a frame not yet overwritten stays.
    expect(collapseCarriageReturns('one\r\ntwo\r\n')).toBe('one\ntwo\n')
    expect(collapseCarriageReturns('\x1b[32m40%\x1b[0m\r')).toBe(
      '\x1b[32m40%\x1b[0m',
    )
  })

  it('drops the transport\'s "handler error: " from a stop\'s reason', () => {
    expect(stopReason('handler error: TaskStop failed')).toBe('TaskStop failed')
    expect(
      stopReason(
        'invocation_failed: handler error: The agent could not be asked to stop it: x',
      ),
    ).toBe('The agent could not be asked to stop it: x')
    expect(stopReason('Nothing ended it within 120 s of the stop.')).toBe(
      'Nothing ended it within 120 s of the stop.',
    )
  })
})

describe('merging', () => {
  it('lets a notice newer than the list win, and keeps what left the list', () => {
    const current = [
      item({ id: 'a', state: 'stopping' }),
      item({ id: 'gone', startedAtMs: T0 - 1, state: 'exited', exitCode: 0 }),
    ]
    const listed = [item({ id: 'a' }), item({ id: 'new', startedAtMs: T0 + 1 })]
    const merged = mergeListed(current, listed, new Set(['a']))
    expect(merged.map((i) => [i.id, i.state])).toEqual([
      ['gone', 'exited'],
      ['a', 'stopping'],
      ['new', 'running'],
    ])
    expect(
      mergeListed(current, listed, new Set()).find((i) => i.id === 'a')?.state,
    ).toBe('running')
  })

  it("takes a newer output_gen's bytes and last line, fewer too, and leaves an older one's", () => {
    expect(parseBackgroundItem(wire({ output_gen: 2 }))?.outputGen).toBe(2)
    expect(
      parseShellRead({ from: 0, next: 3, text: 'ok\n', output_gen: 2 })
        ?.outputGen,
    ).toBe(2)
    const current = item({ bytes: 9000, lastLine: 'step 40', outputGen: 0 })
    const fresh = item({ bytes: 8, lastLine: 'new run', outputGen: 1 })
    const reset = mergeNotice(current, { change: 'output', item: fresh })
    expect(reset).toMatchObject({ bytes: 8, lastLine: 'new run', outputGen: 1 })
    // A late notice of the old output changes none of it, nor does a stale one.
    const old = item({ bytes: 9100, lastLine: 'step 41', outputGen: 0 })
    expect(mergeNotice(reset, { change: 'output', item: old })).toMatchObject({
      bytes: 8,
      lastLine: 'new run',
      outputGen: 1,
    })
    expect(
      mergeNotice(reset, { change: 'output', item: old }, true),
    ).toMatchObject({ bytes: 8, lastLine: 'new run', outputGen: 1 })
    // Within one generation, the most output seen still wins.
    const more = item({ bytes: 20, lastLine: 'done', outputGen: 1 })
    expect(
      mergeNotice(more, { change: 'output', item: fresh }, true),
    ).toMatchObject({ bytes: 20, lastLine: 'done' })
  })

  it("merges a monitor's events by seq, a gap's read landing late", () => {
    const ev = (seq: number) => ({ seq, atMs: T0 + seq, line: `event ${seq}` })
    const later = appendEvents([ev(1), ev(2)], [ev(5), ev(6)])
    const filled = appendEvents(later, [ev(3), ev(4), ev(5)])
    expect(filled.map((e) => e.seq)).toEqual([1, 2, 3, 4, 5, 6])
    const same = appendEvents(filled, [ev(6)])
    expect(same).toBe(filled)
    const many = appendEvents(
      [],
      Array.from({ length: MONITOR_EVENTS_KEPT + 3 }, (_, i) => ev(i + 1)),
    )
    expect(many).toHaveLength(MONITOR_EVENTS_KEPT)
    expect(many[0].seq).toBe(4)
  })
})
