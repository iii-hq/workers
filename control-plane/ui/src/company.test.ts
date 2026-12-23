import { describe, expect, it } from 'vitest'
import {
  assignInstruction,
  barParts,
  briefingProject,
  canStart,
  cardKindOf,
  channelState,
  channelStatus,
  changeLine,
  connectLine,
  disconnectLine,
  channelTrail,
  contextBlock,
  contextOf,
  countWords,
  actedWords,
  closedWords,
  doneChip,
  fingerprintText,
  rowNote,
  isTerminalWait,
  leavesFor,
  marksOf,
  matchesStartedBy,
  money,
  moreLine,
  originKey,
  projectBadge,
  refusalCodeOf,
  spendFill,
  splitBriefing,
  startRefusal,
  startedByOf,
  stuckTotal,
  terminalStatus,
  terminalWaiting,
  CONTEXT_BODY,
  questionText,
  ticketChoices,
  ticketColumn,
  ticketsLine,
  workRequest,
} from './company'
import type { ActivitySummary, ChannelRow, SummaryCounts } from './types'

function act(over: Partial<ActivitySummary>): ActivitySummary {
  return {
    id: 'a', kind: 'agent.session', label: 'Agent session', name: 'n', provider: 'harness', project_id: 'p', parent_id: null, root_id: null,
    owner: null, management: 'managed', desired_state: 'running', observed_state: 'running', health: 'ok', reason: null, capabilities: [],
    started_at: 1, finished_at: null, cpu_percent: null, rss_bytes: null, ports: null, attention_count: 0, cp_rev: 1, ...over,
  }
}

function counts(over: Partial<SummaryCounts> = {}): SummaryCounts {
  return {
    advanced: { total: 0, by_kind: {} },
    stuck: { failed: 0, unknown: 0, orphan: 0, queued: 0 },
    waiting_on_you: { approval: 0, question: 0, action_required: 0, conflict: 0 },
    running: 0,
    spend: { cost_usd: 0, input_tokens: 0, output_tokens: 0 },
    ...over,
  }
}

describe('started by', () => {
  it('maps started_from to the guide channel', () => {
    expect(originKey('console')).toBe('you')
    expect(originKey('kanban')).toBe('ticket')
    expect(originKey('cron')).toBe('schedule')
    expect(originKey('cloud')).toBe('cloud')
    expect(originKey('nope')).toBeNull()
    expect(originKey(undefined)).toBeNull()
  })

  it('shows the ticket key for work under a ticket, the origin otherwise', () => {
    const ticket = act({ id: 't', kind: 'ticket', name: 'KAN-7 · Fix it' })
    expect(startedByOf(act({ parent_id: 't' }), ticket)).toEqual({ key: 'ticket-key', word: 'KAN-7', narrow: 'by KAN-7' })
    expect(startedByOf(act({ started_from: 'slack' }), null)).toEqual({ key: 'slack', word: 'Slack', narrow: 'by Slack' })
    expect(startedByOf(act({ started_from: 'console' }), null)?.narrow).toBe('by you')
    expect(startedByOf(act({}), null)).toBeNull()
  })

  it('filters on the root: Ticket is a root of kind ticket', () => {
    const t = act({ id: 't', kind: 'ticket', name: 'KAN-1 · x', started_from: 'console' })
    const child = act({ id: 'c', parent_id: 't', root_id: 't' })
    const byId = new Map([t, child].map((a) => [a.id, a]))
    expect(matchesStartedBy(child, byId, 'ticket')).toBe(true)
    expect(matchesStartedBy(child, byId, 'you')).toBe(true)
    expect(matchesStartedBy(child, byId, 'slack')).toBe(false)
    expect(matchesStartedBy(child, byId, 'all')).toBe(true)
  })
})

describe('tickets and terminal agents', () => {
  it('names the column from the state', () => {
    expect(ticketColumn({ observed_state: 'pending', reason: 'to_do' })).toBe('To do')
    expect(ticketColumn({ observed_state: 'waiting', reason: 'in_review' })).toBe('In review')
    expect(ticketColumn({ observed_state: 'running', reason: null })).toBe('In progress')
  })

  it('reads a terminal wait from the activity kind', () => {
    expect(isTerminalWait({ kind: 'action_required', activity_kind: 'terminal.agent' })).toBe(true)
    expect(isTerminalWait({ kind: 'action_required', activity_kind: 'workflow.run' })).toBe(false)
    expect(terminalStatus({ observed_state: 'running', health: 'ok' }, true)).toEqual({ word: 'Waits for you', detail: 'in the terminal' })
    expect(terminalStatus({ observed_state: 'running', health: 'ok' }, false).detail).toBe('in a terminal')
    expect(terminalStatus({ observed_state: 'unknown', health: 'unknown' }, false).word).toBe("Can't see it")
  })

  it('offers To do tickets, then In progress ones saying which have an agent', () => {
    const todo = act({ id: 't1', kind: 'ticket', observed_state: 'pending' })
    const prog = act({ id: 't2', kind: 'ticket', observed_state: 'running' })
    const agent = act({ id: 'x', parent_id: 't2' })
    const out = ticketChoices('p', [todo, prog, agent])
    expect(out.todo.map((t) => t.id)).toEqual(['t1'])
    expect(out.progress).toEqual([{ ticket: prog, hasAgent: true }])
    expect(assignInstruction({ name: 'KAN-3 · Fix it' })).toBe('Work on KAN-3: Fix it. Its description and comments are in the ticket.')
  })
})

describe('needs you', () => {
  it('says where an item also went and keeps a failed delivery apart', () => {
    const trail = channelTrail([{ channel: 'slack', state: 'sent' }, { channel: 'telegram', state: 'sent' }, { channel: 'email', state: 'failed' }])
    expect(trail.sent).toEqual(['slack', 'telegram'])
    expect(trail.refused).toEqual(['email'])
    expect(trail.label).toBe('Also sent to Slack and Telegram')
    expect(channelTrail(undefined, true).sent).toEqual(['cloud'])
    expect(channelTrail([]).label).toBeNull()
  })

  it('maps resolved_by to the done chip', () => {
    expect(doneChip('Approved', { origin: 'local', actor: { type: 'user' } })).toBe('Approved')
    expect(doneChip('Approved', { origin: 'channel', actor: { id: 'slack' } })).toBe('Approved · Slack')
    expect(doneChip('Answered', { origin: 'channel', actor: { id: 'telegram' } })).toBe('Answered · Telegram')
    expect(doneChip('Approved', { origin: 'cloud' })).toBe('Approved · iii cloud')
  })
})

describe('a row the person acted on', () => {
  it('says what happened, and never that a fix is live when it was only accepted', () => {
    expect(actedWords('approval', 'approve')).toEqual({ text: 'can call it now', chip: 'Approved' })
    expect(actedWords('question', null)).toEqual({ text: 'got your answer', chip: 'Answered' })
    expect(actedWords('action_required', 'deploy')).toEqual({ text: 'is on its way', chip: 'Deploying' })
    expect(actedWords('action_required', 'dismiss')).toEqual({ text: 'was dismissed', chip: 'Dismissed' })
    expect(actedWords('failure', 'other')).toEqual({ text: 'done', chip: 'Done' })
  })
})

describe('a row that closed by itself', () => {
  const approval = { kind: 'approval', activity_kind: 'agent.session' }
  const by = (type: string, over: object = {}) => ({ origin: 'local', actor: { type }, ...over })
  it('says the answer the machine recorded, and where it was given', () => {
    expect(closedWords(approval, { state: 'resolved', resolved_by: by('user', { origin: 'channel', actor: { type: 'user', id: 'slack' } }) })).toEqual({ text: 'can call it now', chip: 'Approved · Slack' })
    expect(closedWords(approval, { state: 'dismissed', resolved_by: by('cloud_user', { origin: 'cloud' }) })).toEqual({ text: 'was denied', chip: 'Denied · iii cloud' })
    expect(closedWords({ kind: 'question' }, { state: 'resolved', resolved_by: by('user') })).toEqual({ text: 'got your answer', chip: 'Answered' })
    expect(closedWords({ kind: 'failure' }, { state: 'dismissed', resolved_by: by('user') })?.text).toBe('was dismissed')
  })
  it('a fix deployed from iii cloud is on its way', () => {
    const fix = { id: 'control-plane:fix:a:1', kind: 'action_required', activity_kind: 'agent.session' }
    expect(closedWords(fix, { state: 'resolved', resolved_by: by('cloud_user', { origin: 'cloud' }) })).toEqual({ text: 'is on its way', chip: 'Deploying · iii cloud' })
    expect(closedWords(fix, { state: 'dismissed', resolved_by: by('user') })).toEqual({ text: 'was dismissed', chip: 'Dismissed' })
    expect(closedWords(fix, { state: 'resolved', resolved_by: { type: 'system', reason: 'no_longer_waits' } })).toBeNull()
    expect(closedWords(fix, { state: 'open', resolved_by: by('user') })).toBeNull()
    expect(closedWords(fix, { state: 'resolved', resolved_by: { type: 'system', reason: 'live_again', deployment: 45 } })).toEqual({ text: 'is live again since #45', chip: 'Live' })
    // Asked to check it again: nothing went live.
    expect(closedWords(fix, { state: 'resolved', resolved_by: by('user', { reason: 'check_again' }) })).toEqual({ text: 'is being checked again', chip: 'Asked' })
    expect(actedWords('action_required', 'check_again').chip).toBe('Asked')
  })
  it('a fix, and who a channel now sends to, have their sentence under the row', () => {
    expect(rowNote({ id: 'control-plane:destination:whatsapp:1', description: 'The message that connected it: “Hi”' })).toBe('The message that connected it: “Hi”')
    expect(rowNote({ id: 'control-plane:fix:a', description: 'Checked on this machine.' })).toBe('Checked on this machine.')
    expect(rowNote({ id: 'control-plane:fix:a', description: null })).toBeNull()
    expect(rowNote({ id: 'other', description: 'Text' })).toBeNull()
  })
  it('never says an answer nobody gave: a row that left the filter, work that ended, no record', () => {
    expect(closedWords(approval, undefined)).toBeNull()
    expect(closedWords(approval, { state: 'resolved', resolved_by: null })).toBeNull()
    expect(closedWords(approval, { state: 'resolved', resolved_by: { type: 'system', reason: 'provider_no_longer_lists_it' } })).toBeNull()
  })
  it('a terminal went on by itself, unless the person answered it from iii cloud', () => {
    const wait = { kind: 'action_required', activity_kind: 'terminal.agent' }
    expect(closedWords(wait, { state: 'resolved', resolved_by: null })).toEqual({ text: 'went on', chip: 'Answered · Terminal' })
    expect(closedWords(wait, { state: 'resolved', resolved_by: { type: 'system', reason: 'activity_ended' } })).toBeNull()
    expect(closedWords(wait, undefined)).toBeNull()
    expect(closedWords(wait, { state: 'resolved', resolved_by: by('cloud_user', { origin: 'cloud' }) })).toEqual({ text: 'got your answer', chip: 'Answered · iii cloud' })
  })
})

describe('the briefing', () => {
  it('counts waits, stuck, running, done and scheduled in that order', () => {
    const p = briefingProject('p', 'Project A', counts({
      waiting_on_you: { approval: 1, question: 1, action_required: 0, conflict: 0 },
      stuck: { failed: 1, unknown: 0, orphan: 1, queued: 0 },
      running: 2,
      advanced: { total: 1, by_kind: {} },
      scheduled: 1,
    }))
    expect(p.counts).toEqual({ wait: 2, stuck: 2, run: 2, done: 1, sched: 1 })
    expect(p.marks).toEqual(['wait', 'wait', 'stuck', 'stuck', 'run', 'run', 'done', 'sched'])
    expect(p.letter).toBe('P')
    expect(countWords(p).map((w) => `${w.n} ${w.text}`)).toEqual(['2 wait for you', '2 stuck', '2 running', '1 done'])
    expect(marksOf({ wait: 0, stuck: 0, run: 0, done: 0, sched: 0 })).toEqual([])
  })

  it('says "waits" for one and badges stuck only when nothing waits', () => {
    const one = briefingProject('p', 'A', counts({ waiting_on_you: { approval: 1, question: 0, action_required: 0, conflict: 0 }, stuck: { failed: 3, unknown: 0, orphan: 0, queued: 0 } }))
    expect(countWords(one)[0]?.text).toBe('waits for you')
    expect(projectBadge(one)).toEqual({ tone: 'warn', text: '1' })
    const stuck = briefingProject('p', 'A', counts({ stuck: { failed: 3, unknown: 0, orphan: 0, queued: 0 } }))
    expect(projectBadge(stuck)).toEqual({ tone: 'alert', text: '3 stuck' })
    expect(projectBadge(briefingProject('p', 'A', counts()))).toBeNull()
  })

  it('counts everything stopped as stuck, what no worker takes included', () => {
    expect(stuckTotal(counts({ stuck: { failed: 1, unknown: 2, orphan: 3, queued: 4 } }))).toBe(10)
  })

  it('tells nothing spent from a cost nobody measured', () => {
    expect([money(0), money(undefined), money(null)]).toEqual(['$0.00', '$0.00', 'not measured'])
  })

  it('phrases tickets, spend and long strips', () => {
    expect(ticketsLine({ in_progress: 2, no_agent: 0 })).toBe('2 tickets in progress')
    expect(ticketsLine({ in_progress: 0, no_agent: 1 })).toBe('1 ticket has no agent')
    expect(ticketsLine(null)).toBeNull()
    expect(spendFill({ cost: 4, budget: 10 })).toEqual({ fill: 0.4, warn: false })
    expect(spendFill({ cost: 9, budget: 10 })?.warn).toBe(true)
    expect(spendFill({ cost: 9, budget: null })).toBeNull()
    const parts = barParts(['wait', 'run', 'run', 'done'])
    expect(parts.map((x) => x.kind)).toEqual(['wait', 'run', 'done'])
    expect(parts[1].share).toBeCloseTo(0.5)
  })

  it('folds a large company to two rows and one line', () => {
    const many = Array.from({ length: 12 }, (_, i) => briefingProject(`p${i}`, `P${i}`, counts({ running: 1, waiting_on_you: { approval: i === 10 ? 1 : 0, question: 0, action_required: 0, conflict: 0 } })))
    const { shown, more } = splitBriefing(many, 4)
    expect(shown).toHaveLength(8)
    expect(more).toEqual({ count: 4, needYou: 1 })
    expect(moreLine(more!)).toBe('4 more projects · 1 need you')
    expect(moreLine({ count: 3, needYou: 0 })).toBe('3 more projects, nothing waits')
  })
})

describe('the chat', () => {
  it('writes ids only into the context block', () => {
    expect(contextBlock(contextOf({}))).toBeNull()
    expect(contextBlock(contextOf({ project: { id: 'prj_1', name: 'Project A' } }))).toBe(`<iii-context scope="project" project="prj_1">\n${CONTEXT_BODY}\n</iii-context>`)
    const agent = contextOf({ activity: act({ id: 'act_1', project_id: 'prj_1' }) })
    expect(agent.kind).toBe('agent')
    expect(contextBlock(agent)).toBe(`<iii-context scope="activity" project="prj_1" activity="act_1">\n${CONTEXT_BODY}\n</iii-context>`)
    expect(contextOf({ activity: act({ kind: 'ticket', name: 'KAN-4 · x' }) }).label).toBe('KAN-4')
    expect(contextOf({ activity: act({ label: 'Agent session', name: 'Fix the release step' }) }).label).toBe('Fix the release step')
    expect(contextOf({ activity: act({ kind: 'schedule', provider: 'cron', name: 'Daily report' }) })).toMatchObject({ kind: 'schedule', label: 'Daily report' })
    expect(contextOf({ activity: act({ kind: 'terminal.agent', name: 'Claude Code · pane' }) }).label).toBe('Claude Code')
  })

  it('turns a call into the card the table names', () => {
    expect(cardKindOf('control-plane::summary::get', {})).toBe('briefing')
    expect(cardKindOf('control-plane::attention::list', {})).toBe('needs_you')
    expect(cardKindOf('control-plane::commands::execute', {})).toBe('executed')
    expect(cardKindOf('control-plane::attention::respond', {})).toBe('responded')
    expect(cardKindOf('control-plane::work::start', {})).toBe('started')
    expect(cardKindOf('control-plane::commands::preview', { action: 'stop' })).toBeNull()
  })
})

describe('New work', () => {
  it('gives each refusal its own sentence, with where to resolve it', () => {
    for (const code of ['no_default_model', 'provider_unavailable', 'has_agent', 'no_folder', 'invalid_input']) {
      const r = startRefusal(code, '')
      expect(r.detail).toMatch(/Nothing started\./)
    }
    expect(startRefusal('no_default_model', '').action).toBe('models')
    expect(startRefusal('has_agent', '').headline).toBe('That ticket already has an agent')
    expect(startRefusal(null, 'Boom').detail).toBe('Boom Nothing started.')
    expect(refusalCodeOf(null, 'no_folder: x')).toBe('no_folder')
    expect(refusalCodeOf('has_agent', '')).toBe('has_agent')
  })

  it('says a schedule was refused in the words of the cron worker', () => {
    expect(startRefusal('invalid_input', 'invalid_input: hour 25 is out of range', true)).toEqual({ headline: "It wasn't scheduled", detail: 'hour 25 is out of range' })
    expect(startRefusal('provider_unavailable', '', true).action).toBe('workers')
    expect(startRefusal('no_folder', '', true).action).toBe('folder')
  })

  it('asks for work now, under a ticket, or on a schedule without one', () => {
    const work = { project: 'p', message: 'do it', agent: null, ticket: 't', when: null }
    expect(workRequest(work)).toEqual({ project_id: 'p', kind: 'agent.session', input: { message: 'do it' }, ticket_id: 't' })
    const when = { expression: '0 0 9 * * MON-FRI', timezone: 'Europe/Lisbon' }
    expect(workRequest({ ...work, agent: 'reviewer', when })).toEqual({ project_id: 'p', kind: 'agent.session', input: { message: 'do it', agent: 'reviewer' }, when })
  })

  it('needs an instruction, and a ticket to assign', () => {
    const d = { project: 'p', folder: '', agent: null, ticket: null, instruction: 'do it' }
    expect(canStart(d, 'new')).toBe(true)
    expect(canStart({ ...d, instruction: ' ' }, 'new')).toBe(false)
    expect(canStart(d, 'assign')).toBe(false)
    expect(canStart({ ...d, ticket: 't' }, 'assign')).toBe(true)
    expect(canStart({ ...d, project: null }, 'new')).toBe(false)
    expect(canStart({ ...d, project: null, folder: '/x' }, 'new')).toBe(true)
  })
})

describe('channels', () => {
  const row = (over: Partial<ChannelRow>): ChannelRow => ({ channel: 'slack', label: 'Slack', found: true, enabled: true, kinds: ['approval', 'question', 'failure'], sends_to: { label: 'me' }, ...over })

  it('derives the state and its line', () => {
    expect(channelState(undefined)).toBe('not_installed')
    expect(channelState(row({ found: false }))).toBe('disconnected')
    expect(channelState(row({ sends_to: null }))).toBe('not_linked')
    expect(channelState(row({ enabled: false }))).toBe('off')
    expect(channelState(row({ state: 'error' }))).toBe('error')
    // Who receives may be somebody else (D-81): the line never says "you" of them.
    expect(channelStatus(row({ sends_to: { label: 'Bob (@bob)', since: 1 } }), 'Telegram')).toBe('On · approvals, questions, failures · to Bob (@bob)')
    expect(channelStatus(row({ sends_to: { since: 1 } }), 'Slack')).toBe('On · approvals, questions, failures · to you')
    expect(channelStatus(undefined, 'Slack')).toBe("Slack's worker isn't installed on this machine.")
    expect(channelStatus(row({ channel: 'whatsapp', kinds: ['approval'], window: { open: false } }), 'WhatsApp')).toBe('On · approvals · the 24-hour window is closed')
    expect(channelStatus(row({ channel: 'email', enabled: false }), 'Email')).toBe('Off · answers by reply')
  })

  it('tells each channel how to connect and always sends the question', () => {
    expect(leavesFor('Slack').question.on).toBe(true)
    expect(connectLine('telegram')).toBe('Send /start to the bot from the chat that should receive.')
    expect(connectLine('whatsapp')).toBe('Send any message to the number from the phone that should receive.')
    // D-82: only Telegram changes on a new message; each says what it does.
    expect(changeLine('telegram')).toBe('To change where it goes, send /start to the bot from the other chat.')
    expect(changeLine('whatsapp')).toBe('To change where it goes, disconnect it, then write to the number from the other phone.')
    expect(disconnectLine('whatsapp')).toBe('Needs you stops going there now. The next person who writes to the number connects it again, to their chat.')
    expect(disconnectLine('email')).toBe('Needs you stops going there now. Connect brings it back.')
    expect(channelStatus(row({ sends_to: null, channel: 'slack' }), 'Slack')).toBe('It posts to the channel in its settings or, with none, to your direct message with the bot.')
  })
})

describe('chat keys', () => {
  it('shows the fingerprint as four groups of four', () => {
    expect(fingerprintText('0123456789abcdef')).toBe('0123 4567 89ab cdef')
    expect(fingerprintText('0123 4567 89ab cdef')).toBe('0123 4567 89ab cdef')
    expect(fingerprintText(null)).toBe('')
  })
})

describe('the context block (D-11)', () => {
  it('has an opening line, one body line and a closing line, so the console can cut it from the message', () => {
    const block = contextBlock(contextOf({ project: { id: 'prj_1', name: 'Project A' } })) as string
    expect(block.split('\n')).toEqual(['<iii-context scope="project" project="prj_1">', CONTEXT_BODY, '</iii-context>'])
    expect(CONTEXT_BODY).toBe(
      "This conversation is about the person's work on this machine. Read it with control-plane::summary::get and control-plane::attention::list, and act on it with control-plane::attention::respond and control-plane::commands::preview then control-plane::commands::execute (the control-plane skill says how).",
    )
    expect(block).not.toContain('/>')
  })
})

describe('a terminal agent in words (D-5)', () => {
  it('reads an idle prompt as Idle, a wait as Waits for you before the item arrives, otherwise Running', () => {
    expect(terminalStatus({ observed_state: 'running', health: 'ok', reason: 'idle' }, false)).toEqual({ word: 'Idle', detail: 'in a terminal' })
    expect(terminalStatus({ observed_state: 'running', health: 'ok', reason: null }, false).word).toBe('Running')
    expect(terminalStatus({ observed_state: 'waiting', health: 'ok', reason: null }, false)).toEqual({ word: 'Waits for you', detail: 'in the terminal' })
    expect(terminalStatus({ observed_state: 'running', health: 'ok', reason: 'waiting_in_terminal' }, false).word).toBe('Waits for you')
    expect(terminalWaiting({ observed_state: 'running', reason: 'idle' }, false)).toBe(false)
    expect(terminalWaiting({ observed_state: 'running', reason: 'idle' }, true)).toBe(true)
  })
})

describe('a question in Needs you (D-2)', () => {
  it('shows the question, and the session title only when there is no text', () => {
    expect(questionText({ title: 'KAN-5 · Corrigir o frete', description: 'Qual prioridade dar a este ticket?' })).toBe('Qual prioridade dar a este ticket?')
    expect(questionText({ title: 'KAN-5 · Corrigir o frete', description: '' })).toBe('KAN-5 · Corrigir o frete')
    expect(questionText({ title: null, description: null })).toBe('A question')
  })
})
