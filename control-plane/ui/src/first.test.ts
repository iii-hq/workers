import { describe, expect, it } from 'vitest'
import { afterName, asks, asOf, attentionLine, briefingLine, chipsThatFit, countLine, countsOf, failedStep, failureWords, moreChips, nameOfWork, needRows, newBrowsers, opens, othersChip, phoneButtons, projectChip, projectChips, ringSegments, rowButtons, startedAsks, type StateCounts } from './first'
import { answersOf } from './approval'
import { type QueueEntry, sortQueue } from './model'
import type { MessageRowModel } from './model-messages'
import type { ActivitySummary, AttentionItem, SummaryCounts, SummaryResponse } from './types'

const state = (o: Partial<StateCounts> = {}): StateCounts => ({ wait: 0, stuck: 0, run: 0, idle: 0, ...o })

function counts(over: Partial<SummaryCounts> = {}): SummaryCounts {
  return {
    advanced: { total: 0, by_kind: {} },
    stuck: { failed: 0, unknown: 0, orphan: 0, queued: 0 },
    waiting_on_you: { approval: 0, question: 0, action_required: 0, conflict: 0 },
    running: 0,
    idle: 0,
    spend: { cost_usd: 0, input_tokens: 0, output_tokens: 0 },
    ...over,
  }
}

const activity = (o: Partial<ActivitySummary> = {}) => ({ id: 'a', kind: 'agent.session', label: 'Agent session', name: 'n', parent_id: null, ports: null, ...o }) as ActivitySummary

const wait = (n: number) => ({ approval: n, question: 0, action_required: 0, conflict: 0 })
const failed = (n: number) => ({ failed: n, unknown: 0, orphan: 0, queued: 0 })

const summary = (projects: Record<string, Partial<SummaryCounts>>, other: Partial<SummaryCounts> = {}): SummaryResponse => ({
  at: 10,
  window: { from: 5, to: 10 },
  projects: Object.entries(projects).map(([id, c]) => ({ project_id: id, name: `Project ${id}`, ...counts(c) })),
  other_work: counts(other),
  machine: { running: 0, waiting_on_you: 0, cost_today_usd: null },
})

describe('the state ring', () => {
  it('goes waits, stuck, running, idle, clockwise from the top', () => {
    const s = ringSegments(state({ idle: 1, run: 1, stuck: 1, wait: 1 }))
    expect(s.map((x) => x.kind)).toEqual(['wait', 'stuck', 'run', 'idle'])
    expect(s.map((x) => x.from)).toEqual([0, 25, 50, 75])
  })
  it('gives each state its share', () => {
    const [w, r] = ringSegments(state({ wait: 1, run: 3 }))
    expect(w?.length).toBeCloseTo(22.5)
    expect(r?.length).toBeCloseTo(72.5)
  })
  it('one item among many still shows, and the ring stays whole', () => {
    const s = ringSegments(state({ wait: 1, run: 400 }))
    expect(s[0]?.length).toBeCloseTo(7.5)
    expect(s.reduce((n, x) => n + x.length + 2.5, 0)).toBeCloseTo(100)
  })
  it('one state alone, or nothing, is a whole ring', () => {
    expect(ringSegments(state({ run: 2 }))).toEqual([{ kind: 'run', from: 0, length: 100 }])
    expect(ringSegments(state())).toEqual([{ kind: 'idle', from: 0, length: 100 }])
  })
})

describe('the projects strip', () => {
  it('orders waits, stuck, running, idle, and keeps the machine order inside each', () => {
    const chips = projectChips(summary({ V: {}, W: { running: 1 }, Z: { stuck: failed(1) }, X: { waiting_on_you: wait(1) }, Y: { waiting_on_you: wait(3) } }), [])
    expect(chips.map((c) => c.id)).toEqual(['X', 'Y', 'Z', 'W', 'V'])
  })
  it('badges what waits, and what is stuck only when nothing waits', () => {
    expect(projectChip('x', 'X', counts({ waiting_on_you: wait(2), stuck: failed(4) })).badge).toEqual({ tone: 'warn', n: 2 })
    expect(projectChip('x', 'X', counts({ stuck: failed(4) })).badge).toEqual({ tone: 'alert', n: 4 })
    expect(projectChip('x', 'X', counts({ running: 4 })).badge).toBeNull()
  })
  it('says everything in its accessible name', () => {
    expect(projectChip('x', 'Project X', counts({ waiting_on_you: wait(2), stuck: failed(1), running: 3, spend: { cost_usd: 1.2, input_tokens: 0, output_tokens: 0 } })).label).toBe('Project X: 2 wait for you, 1 stuck, 3 running, $1.20 today')
    expect(projectChip('x', 'Project X', counts({ waiting_on_you: wait(1) })).label).toBe('Project X: 1 waits for you, $0.00 today')
    expect(projectChip('v', 'Project V', counts({ idle: 2 })).label).toBe('Project V: idle, $0.00 today')
  })
  it('no spend is $0.00 today, never a dash', () => {
    expect(projectChip('v', 'V', counts()).spend).toBe('$0.00 today')
  })
  it('what was spent says it is of today: at midnight it starts again', () => {
    expect(projectChip('u', 'Project U', counts({ spend: { cost_usd: 5.45, input_tokens: 0, output_tokens: 0 } })).spend).toBe('$5.45 today')
  })
  it('a cost nobody said is "not measured", never $0.00', () => {
    const chip = projectChip('v', 'Project V', counts({ spend: { cost_usd: null, input_tokens: 900, output_tokens: 20 } }))
    expect(chip.spend).toBe('not measured')
    expect(chip.label).toBe('Project V: idle, spend not measured')
  })
  it('keeps room for "+n" when they do not all fit', () => {
    expect(chipsThatFit([100, 100, 100], 316, 8, 60)).toBe(3)
    expect(chipsThatFit([100, 100, 100], 315, 8, 60)).toBe(2)
    expect(chipsThatFit([100, 100, 100], 100, 8, 60)).toBe(0)
    expect(chipsThatFit([], 100, 8, 60)).toBe(0)
  })
  it('says idle only when all that is hidden is idle', () => {
    const [run, idle] = projectChips(summary({ W: { running: 1 }, V: {} }), [])
    expect(moreChips([idle!])).toEqual({ text: '+1 idle', label: 'Show 1 more project, all idle' })
    expect(moreChips([run!, idle!])).toEqual({ text: '+2 more', label: 'Show 2 more projects' })
  })
  it('the other machines are counts, and say when some are offline', () => {
    expect(othersChip(null)).toBeNull()
    expect(othersChip({ machines: 0, needing_you: 0 })).toBeNull()
    expect(othersChip({ machines: 2, needing_you: 1 })).toEqual({ name: '2 machines', sub: 'iii cloud', waiting: 1, offline: false, label: 'Your 2 other machines: 1 waits for you. Open in iii cloud' })
    expect(othersChip({ machines: 2, needing_you: 1, waiting: 4 })).toMatchObject({ waiting: 4, label: 'Your 2 other machines: 4 wait for you. Open in iii cloud' })
    expect(othersChip({ machines: 1, needing_you: 0, offline: 1 })).toMatchObject({ name: '1 machine', sub: '1 offline', offline: true, label: 'Your other machine: 1 offline. Open in iii cloud' })
  })
})

describe('the counts', () => {
  const s = summary({ X: { running: 2, idle: 1, waiting_on_you: wait(1) }, Y: { running: 1, stuck: failed(2) } }, { running: 4 })
  it('add every project and the work outside them, or are one project', () => {
    expect(countsOf(s, null)).toEqual({ wait: 1, stuck: 2, run: 7, idle: 1 })
    expect(countsOf(s, 'X')).toEqual({ wait: 1, stuck: 0, run: 2, idle: 1 })
  })
  it('say running always, the rest when there is any, and heavy first', () => {
    expect(countLine(countsOf(s, null), { heavy: 0, outside: 3 }).map((w) => `${w.n} ${w.word}`)).toEqual(['7 running', '2 stuck', '1 idle', '3 outside iii'])
    expect(countLine(state(), { heavy: 1, outside: 0 }).map((w) => `${w.n} ${w.word}`)).toEqual(['1 heavy', '0 running'])
  })
})

describe('the briefing in one line', () => {
  it('counts what ended and the browsers of its window', () => {
    const s = summary({ X: { advanced: { total: 3, by_kind: {} }, stuck: failed(1) } }, { advanced: { total: 1, by_kind: {} } })
    expect(briefingLine(s, 1).map((w) => w.text)).toEqual(['4 done', '1 failed', '1 new browser'])
    expect(briefingLine(summary({}), 0)).toEqual([])
  })
  it('a browser from before the window, or blocked, is not new', () => {
    const key = (created_at: number | null, blocked_at: number | null = null) => ({ id: 'k', label: 'Browser', created_at, blocked_at })
    expect(newBrowsers([key(6), key(4), key(7, 8), key(null)], 5)).toBe(1)
    expect(newBrowsers(undefined, 5)).toBe(0)
  })
})

describe('the rows of Needs you', () => {
  const message = (who: string, at: number): MessageRowModel => ({ itemId: `${who}${at}`, threadId: 't', who, channel: 'slack', where: '#general', firstLine: 'x', project: { id: 'p', name: 'P' }, at, count: 1, risk: null })
  const entry = (id: string, item: Partial<AttentionItem> = { waits: true }) => ({ item: { id, ...item }, pin: 1, tone: 'warn', activity: null }) as unknown as QueueEntry
  const entries = ['a', 'b', 'c', 'd'].map((id) => entry(id))
  it('shows five at most: three people, then what agents ask', () => {
    const r = needRows(['A', 'B', 'C', 'D'].map((w, i) => message(w, 10 - i)), entries, 8)
    expect(r.people.map((p) => p.who)).toEqual(['A', 'B', 'C'])
    expect(r.entries.map((e) => e.item.id)).toEqual(['a', 'b'])
    expect(r.more).toBe(3)
  })
  it('people take the room agents leave', () => {
    const r = needRows(['A', 'B', 'C', 'D', 'E', 'F'].map((w, i) => message(w, 10 - i)), [], 6)
    expect(r.people).toHaveLength(5)
    expect(r.more).toBe(1)
  })
  it("a person's row stands for all their messages", () => {
    const r = needRows([message('A', 3), message('A', 2), message('B', 1)], entries.slice(0, 1), 4)
    expect(r.people.map((p) => p.who)).toEqual(['A', 'B'])
    expect(r.more).toBe(0)
  })
  it('what failed comes after what waits, and is not in the number; a job with no owner is not here', () => {
    const failure = (id: string) => entry(id, { kind: 'failure', waits: false })
    const r = needRows([], [failure('f1'), ...entries, failure('f2'), failure('f3')], 4)
    expect(r.entries.map((e) => e.item.id)).toEqual(['a', 'b', 'c', 'd', 'f1'])
    expect(r.more).toBe(2)
    expect(needRows([], [failure('f1')], 0)).toMatchObject({ more: 0, entries: [{ item: { id: 'f1' } }] })
    expect([{ kind: 'approval', waits: true }, { kind: 'failure', waits: false }, { kind: 'orphan', waits: false }, { kind: 'resource_warning', waits: false }].map(asks)).toEqual([true, true, false, false])
  })
})

describe('words', () => {
  it('names the step a run failed at', () => {
    const step = { id: 's', parent_id: 'r', observed_state: 'failed', name: 'Publish', label: 'Step' } as ActivitySummary
    expect(failedStep({ id: 'r' }, [step])).toBe('Publish')
    expect(failedStep({ id: 'x' }, [step])).toBeNull()
  })
  it('dates old data, with the day when it is not today', () => {
    const at = new Date(2026, 0, 5, 9, 4).getTime()
    expect(asOf(at, new Date(2026, 0, 5, 18).getTime())).toBe('As of 09:04')
    expect(asOf(at, new Date(2026, 0, 6, 18).getTime())).toBe('As of Jan 5, 09:04')
  })
})

describe('a row of Needs you', () => {
  const ask = (over: Partial<AttentionItem>): AttentionItem => ({ id: 'i', activity_id: 'a', project_id: 'p', source: 's', kind: 'approval', severity: 'warning', title: null, description: null, actions: [], state: 'open', created_at: 1, activity_kind: 'agent.session', activity_label: 'Agent session', ...over })
  const labels = (item: AttentionItem) => rowButtons(item).map((b) => b.label)

  it('is called what the work is called, never its kind', () => {
    expect(nameOfWork(ask({}), activity({ name: 'New checkout' }))).toBe('New checkout')
    expect(nameOfWork(ask({ activity_kind: 'ticket' }), activity({ kind: 'ticket', name: 'KAN-9 · New checkout' }))).toBe('New checkout')
    expect(nameOfWork(ask({ activity_kind: null, activity_label: null }), null)).toBe('This work')
    // An item about the machine, or a channel, is no work: it says which one.
    expect(nameOfWork(ask({ activity_kind: null, activity_label: null, subject: { type: 'machine', value: 'Work laptop' } }), null)).toBe('Work laptop')
    // Its title is a whole sentence, for where nothing else says the name: the row says the name once.
    expect(afterName('Work laptop was off from 15:16 to 15:21.', 'Work laptop')).toBe('was off from 15:16 to 15:21.')
  })

  // The chat that checked the commits was of a fix that is live already: "Fix #5" is not what goes.
  it('commits that wait to go live are called by what goes, not by the chat that checked them (D-94)', () => {
    const chat = activity({ name: 'Fix #5 · production' })
    const item = (title: string) => ask({ id: 'control-plane:fix:1', kind: 'action_required', title })
    expect(nameOfWork(item('Ready to deploy · Ignore .venv/ and 2 more'), chat)).toBe('Ignore .venv/ and 2 more')
    // A fix keeps its chat's name, and so do commits the machine has no name for.
    for (const title of ['Fix ready · 3 files', 'Ready to deploy · 1 file', 'Ready to deploy']) expect(nameOfWork(item(title), chat)).toBe('Fix #5 · production')
  })

  it('a fix that is ready goes by its own name, not by the one of the fix its chat is at now (D-200)', () => {
    const chat = activity({ name: 'Fix #10 · production' })
    const ready = ask({ id: 'control-plane:fix:1', kind: 'action_required', title: 'Fix ready · 7 files', name: 'Fix #8 · production' })
    expect([nameOfWork(ready, chat), nameOfWork(ask({}), chat)]).toEqual(['Fix #8 · production', 'Fix #10 · production'])
  })

  it('offers the first two choices of a question and the way to write one', () => {
    const question = ask({ kind: 'question', actions: [{ id: 'answer', label: 'Answer', input: { type: 'choice', options: ['A', 'B', 'C'] } }] })
    expect(labels(question)).toEqual(['A', 'B', 'Answer…'])
    expect(rowButtons(question)[0]).toMatchObject({ input: 'A' })
    expect(rowButtons(question).map(opens)).toEqual([false, false, false])
    expect(phoneButtons(question).map((b) => b.label)).toEqual(['Answer'])
  })

  it('gives an approval two squares on a phone, Approve first', () => {
    const approval = ask({ actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }] })
    expect(labels(approval)).toEqual(['Approve', 'Deny'])
    expect(phoneButtons(approval).map((b) => b.label)).toEqual(['Approve', 'Deny'])
  })

  it('restarts or opens what failed, and dismisses it when it cannot restart', () => {
    const failed = (ids: string[]) => ask({ kind: 'failure', actions: ids.map((id) => ({ id, label: id === 'inspect' ? 'Inspect' : id === 'restart' ? 'Restart' : 'Dismiss' })) })
    expect(labels(failed(['inspect', 'restart', 'dismiss']))).toEqual(['Restart', 'Open'])
    expect(labels(failed(['inspect', 'dismiss']))).toEqual(['Open', 'Dismiss'])
  })

  it('only opens the pane of an agent that waits in a terminal: nothing says what a yes would approve (D-107)', () => {
    const pane = { id: 'open_pane', label: 'Open pane', open: { page_id: 'tmux', context: { pane: '%5' } } }
    const actions = [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }, { id: 'answer', label: 'Answer', input: { type: 'text' } }, pane]
    const wait = ask({ kind: 'action_required', activity_kind: 'terminal.agent', actions } as never)
    expect(answersOf(wait)).toEqual([pane])
    for (const buttons of [rowButtons(wait), phoneButtons(wait)]) expect(buttons.map((b) => [b.label, b.action, opens(b)])).toEqual([['Open pane', pane, true]])
    expect(labels(ask({ kind: 'action_required', activity_kind: 'terminal.agent' }))).toEqual(['Open pane'])
  })

  it('says what is next to a name without the name twice, also before it has one', () => {
    expect(afterName('Image optimization wants a port', 'Image optimization')).toBe('wants a port')
    expect(afterName('Agent session wants a port', 'Read the README')).toBe('wants a port')
    expect(afterName('Wants port 3000', 'Dev')).toBe('Wants port 3000')
  })
  it('asks in the row of what just started what it is stopped at, and never a notice', () => {
    const items = [ask({ id: 'told', kind: 'resource_warning', waits: true }), ask({ id: 'read', waits: true }), ask({ id: 'other', activity_id: 'b', waits: true })]
    const asks = startedAsks([{ activity_id: 'a' }], items, [activity({ id: 'a', name: 'Read the README' })])
    expect([...asks].map(([id, e]) => [id, e.item.id, e.activity?.name])).toEqual([['a', 'read', 'Read the README']])
  })
  it('puts who asks to receive on a channel after what is asked', () => {
    const items = [ask({ id: 'ok', created_at: 1 }), ask({ id: 'low', severity: 'info' })]
    // D-81: anybody who finds the bot can ask to receive, so the newest of them comes after what the work asks.
    const stranger = { ...items[0], id: 'control-plane:channel-request:r1', kind: 'action_required', severity: 'warning', title: 'Bob (@bob) wants to receive what needs you on Telegram.', created_at: 9_999_999_999_999 } as (typeof items)[number]
    expect(sortQueue([stranger, ...items]).map((i) => i.id)).toEqual(['ok', stranger.id, 'low'])
  })
  it('counts over the list what the tab counts, and apart what only tells', () => {
    const entries = [ask({ waits: true }), ask({ kind: 'orphan', waits: false }), ask({ kind: 'failure', waits: false, severity: 'critical' })].map((item) => ({ item })) as unknown as QueueEntry[]
    expect(attentionLine(3, entries)).toBe('3 need you · 2 to know about · 1 critical')
    expect(attentionLine(1, [])).toBe('1 needs you')
  })
  it('says where a run failed, without its name twice', () => {
    expect(failureWords('Release failed', 'Release', 'Step name')).toBe('failed at Step name')
    expect(failureWords('Release did not stop', 'Release', null)).toBe('did not stop')
    expect(failureWords(null, 'Release', null)).toBe('failed')
  })
})
