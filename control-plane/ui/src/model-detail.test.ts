import { describe, expect, it } from 'vitest'
import { actionButton } from './model'
import {
  bulkNote,
  confirmLabel,
  detailMood,
  finishedHeadline,
  hasChat,
  hasMessageBox,
  messageBoxCopy,
  isDestructive,
  lensOf,
  lensSentence,
  managementChip,
  mastNextRun,
  mastTime,
  mastWord,
  originAction,
  originLinkWord,
  ownActivityId,
  originChip,
  outsideDetailPanel,
  outsideFacts,
  previewHeadline,
  progressive,
  refusalCopy,
  takesMessages,
} from './model-detail'
import type { ActivityDetail, Explain, GraphResponse, Preview } from './types'

function detail(over: Partial<ActivityDetail> = {}): ActivityDetail {
  return {
    id: 'a', kind: 'agent.session', label: 'Agent session', name: 'sess', provider: 'harness', project_id: 'p', parent_id: null, root_id: null,
    owner: null, management: 'managed', desired_state: 'running', observed_state: 'running', health: 'healthy', reason: null, capabilities: [],
    started_at: 1, finished_at: null, cpu_percent: null, rss_bytes: null, ports: null, attention_count: 0, cp_rev: 1, ...over,
  }
}

function explain(over: Partial<Explain> = {}): Explain {
  return {
    activity: { id: 'a', name: 'sess', label: 'Agent session', kind: 'agent.session', project: { id: 'p', name: 'Project A' }, observed_state: 'running', health: 'healthy', started_at: 1, running_for_ms: 5 },
    initiated_by: { activity_id: null, name: 'You', owner_type: 'user' },
    reason: { code: 'started_by', activity_id: null, text: '' },
    chain: [], resources: { cpu_percent: null, rss_bytes: null, ports: null },
    depends_on: [], dependents: [], safe_to_stop: true, stop_impact: [], capabilities: [], ...over,
  }
}

const graph = (n: number): GraphResponse => ({
  nodes: Array.from({ length: n }, (_, i) => ({ ...detail({ id: `c${i}`, kind: 'shell.job', label: 'Shell job', name: 'cmd' }) })) as GraphResponse['nodes'],
  edges: Array.from({ length: n }, (_, i) => ({ source_id: `c${i}`, target_id: 'a', relation: 'spawned_by', origin: 'x' })),
})

describe('the lens', () => {
  it('puts You first and counts what runs inside', () => {
    const lens = lensOf(detail({ started_from: 'console' }), explain(), graph(3))
    expect(lens.origin).toEqual({ key: 'you', label: 'You' })
    expect(lens.children).toHaveLength(3)
    expect(lensSentence(detail(), lens, null, null)).toBe('You started it. Three things run inside it.')
  })

  it('says the ticket put it in your hands', () => {
    const ticket = { activity_id: 't', name: 'KAN-7 · Fix it', kind: 'ticket' }
    const ex = explain({ chain: [{ activity_id: 't', name: 'KAN-7 · Fix it', kind: 'ticket' }] })
    const lens = lensOf(detail({ started_from: 'console', parent_id: 't' }), ex, graph(3))
    expect(lens.steps.map((s) => s.id)).toEqual(['t'])
    expect(lensSentence(detail(), lens, { kind: ticket.kind, name: ticket.name }, null)).toBe('You put KAN-7 in its hands. Three things run inside it.')
  })

  it('tells where a Slack answer goes, and marks the observed and the orphan', () => {
    const slack = lensOf(detail({ started_from: 'slack' }), explain(), null)
    expect(lensSentence(detail({ started_from: 'slack' }), slack, null, null)).toBe('You asked for it from Slack. Its answers go back to the same thread.')
    const seen = detail({ management: 'observed', started_from: null })
    expect(lensOf(seen, explain(), null).origin.label).toBe('Outside iii')
    expect(lensSentence(seen, lensOf(seen, explain(), null), null, null)).toBe('It was running before iii saw it. iii does not know who started it.')
    const orphan = detail({ parent_id: 'p1', parent_ended: true, kind: 'shell.job' })
    const o = lensOf(orphan, explain({ chain: [{ activity_id: 'p1', name: 'sess', kind: 'agent.session' }] }), null)
    expect(o.cut).toBe(true)
    expect(o.steps[0].ended).toBe(true)
    expect(lensSentence(orphan, o, { kind: 'agent.session', name: 'sess' }, null)).toBe('Its agent session ended and nothing uses it. Stopping it breaks nothing.')
  })

  it('tells a dev server and its consumers', () => {
    const d = detail({ kind: 'shell.job', parent_id: 'p1' })
    const ex = explain({ chain: [{ activity_id: 'p1', name: 's', kind: 'agent.session' }], dependents: [{ activity_id: 'x', name: 'x', relation: 'uses' }, { activity_id: 'y', name: 'y', relation: 'uses' }] })
    const lens = lensOf(d, ex, null)
    expect(lensSentence(d, lens, { kind: 'agent.session', name: 's' }, 3000)).toBe('Your Agent session started it. It listens on :3000, and two others use it.')
  })
})

describe('terminal agents and messages', () => {
  it('has no message box once it finished: the conversation goes on in the chat', () => {
    expect(hasMessageBox(detail({ capabilities: ['message'] }))).toBe(true)
    expect(hasMessageBox(detail({ capabilities: ['message'], observed_state: 'completed' }))).toBe(false)
  })
  it('is controlled by its capabilities and has no chat of its own', () => {
    const t = detail({ kind: 'terminal.agent', management: 'observed', capabilities: [] })
    expect(managementChip(t)).toBe('In a terminal')
    expect(detailMood(t)).toBe('live')
    expect(takesMessages(t)).toBe(false)
    expect(takesMessages(detail({ kind: 'terminal.agent', management: 'observed', capabilities: ['message'] }))).toBe(true)
    expect(managementChip(detail({ management: 'adopted' }))).toBe('Adopted')
  })

  it('offers Message to agents with the capability', () => {
    expect(takesMessages(detail({ capabilities: ['stop', 'message'] }))).toBe(true)
    expect(takesMessages(detail({ kind: 'shell.job', capabilities: ['message'] }))).toBe(false)
    expect(hasChat(detail())).toBe(true)
  })

  it('moods', () => {
    expect(detailMood(detail({ observed_state: 'unknown' }))).toBe('disconnected')
    expect(detailMood(detail({ observed_state: 'completed' }))).toBe('finished')
    expect(detailMood(detail({ management: 'observed' }))).toBe('observed')
    expect(detailMood(detail())).toBe('live')
  })
})

describe('origin link', () => {
  it('words each origin', () => {
    expect(originChip('console')).toBeNull()
    expect(originChip('slack')).toBe('From Slack')
    expect(originAction({ started_from: 'chat', link: { page_id: 'x' } })?.word).toBe('Open chat')
    expect(originAction({ started_from: 'kanban', link: { page_id: 'kanban' } }, 'KAN-2')?.word).toBe('Open KAN-2')
    expect(originAction({ started_from: 'cloud', link: { url: 'u' } })?.word).toBe('Open in iii cloud')
    expect(originAction({ started_from: 'terminal', link: { page_id: 'tmux' } })?.word).toBe('Open pane')
    expect(originAction({ started_from: 'slack' })).toBeNull()
    expect(originAction(null)).toBeNull()
  })
})

describe('the panel before an action', () => {
  it('carries the count in the button', () => {
    expect(confirmLabel('stop', 3)).toBe('Stop 3')
    expect(confirmLabel('pause', 2)).toBe('Pause 2')
    expect(isDestructive('stop')).toBe(true)
    expect(isDestructive('pause')).toBe(false)
    expect(actionButton('run')).toBe('Run now')
    expect(actionButton('stop')).toBe('Stop…')
  })

  it('titles one thing and many', () => {
    expect(previewHeadline('stop', {}, 'Fix the release step')).toBe('Stop Fix the release step?')
    expect(previewHeadline('pause', { selector: 'background' }, 'x')).toBe('Pause background work?')
    expect(previewHeadline('stop', { selector: 'unused' }, 'x')).toBe('Stop unused work?')
    expect(bulkNote({ selector: 'background' })).toMatch(/not background work/)
    expect(bulkNote({})).toBeNull()
  })
})

describe('refusals and progress', () => {
  it('says what was not done', () => {
    expect(refusalCopy('preview_expired', '', 'stop', 'Agent session')).toEqual({ headline: 'This preview expired', detail: 'Work changed since it was made. Nothing was stopped.', next: 'again' })
    expect(refusalCopy('not_found', '', 'stop', 'Agent session').detail).toBe('The Agent session ended before you confirmed. Nothing else was stopped.')
    expect(refusalCopy('forbidden', 'No.', 'pause', 'x').next).toBe('policies')
    expect(progressive('stop', 3)).toBe('Stopping 3…')
  })
})

describe('terminal agent texts (D-7)', () => {
  it('says it finished without a dangling "ago"', () => {
    expect(finishedHeadline('4m')).toBe('It ended 4m ago')
    expect(finishedHeadline('')).toBe('It ended')
    expect(finishedHeadline('just now')).toBe('It ended just now')
  })

  it('points a terminal agent at its pane, not at Chat', () => {
    expect(messageBoxCopy({ kind: 'terminal.agent' })).toMatchObject({ open: 'pane', openLabel: 'Open pane' })
    expect(messageBoxCopy({ kind: 'terminal.agent' }).note).not.toContain('Chat')
    expect(messageBoxCopy({ kind: 'agent.session' })).toMatchObject({ open: 'chat', openLabel: 'Open chat' })
  })
})

describe('an ended terminal agent reads like any ended activity (D-27)', () => {
  it('says Finished, not Idle', () => {
    expect(mastWord({ kind: 'terminal.agent', provider: 'tmux', observed_state: 'completed', health: 'ok', attention_count: 0, reason: null })).toBe('Finished')
    // The turn of its agent ended, and its ticket says the work was left undone (D-145).
    expect(mastWord({ kind: 'agent.session', provider: 'harness', observed_state: 'completed', health: 'ok', attention_count: 0, reason: null, unfinished: true })).toBe('Unfinished')
    expect(mastWord({ kind: 'terminal.agent', provider: 'tmux', observed_state: 'failed', health: 'ok', attention_count: 0, reason: null })).toBe('Failed')
    expect(mastWord({ kind: 'terminal.agent', provider: 'tmux', observed_state: 'running', health: 'ok', attention_count: 0, reason: 'idle' })).toBe('Idle')
  })
})

describe('a schedule that was removed (D-85)', () => {
  it('says since when it is gone, not how long it existed as if it had run', () => {
    const at = { started_at: Date.now() - 4 * 60_000 - 7_000, finished_at: Date.now() }
    expect(mastWord({ kind: 'schedule', provider: 'cron', observed_state: 'stopped', health: 'ok', attention_count: 0, reason: null })).toBe('Removed')
    expect(mastTime({ kind: 'schedule', provider: 'cron', ...at })).not.toContain('ran')
    expect(mastTime({ kind: 'shell.job', provider: 'shell', ...at })).toMatch(/^ran /)
    expect(mastTime({ kind: 'shell.job', provider: 'shell', started_at: null, finished_at: null })).toBeNull()
  })
})

describe('a saved schedule in the detail (D-31, D-32, D-33)', () => {
  const sched = (over: Partial<ActivityDetail> = {}) => detail({ kind: 'schedule', provider: 'cron', label: 'Scheduled task', observed_state: 'waiting', next_run_at: 5 * 60000, ...over })

  it('says who saved it (D-31)', () => {
    const mine = sched({ started_from: 'console' })
    expect(lensSentence(mine, lensOf(mine, explain(), null), null, null)).toBe('You saved this schedule.')
    const agents = sched({ started_from: 'chat', parent_id: 'p1' })
    expect(lensSentence(agents, lensOf(agents, explain(), null), { kind: 'agent.session', name: 's' }, null)).toBe('Your Agent session saved it.')
  })

  it('reads Scheduled with the next run in the mast (D-32)', () => {
    expect(mastWord(sched())).toBe('Scheduled')
    expect(mastNextRun(sched(), 0)).toBe('next run in 5 min')
    expect(mastNextRun(sched({ observed_state: 'paused' }), 0)).toBeNull()
    expect(mastNextRun(detail(), 0)).toBeNull()
  })

  it('reads "Scheduled · next run in" from the next_run_at that activities::get carries (D-32)', () => {
    const got = sched({ created_at: -7 * 60000, next_run_at: 20 * 3600000 } as Partial<ActivityDetail>)
    expect(mastWord(got)).toBe('Scheduled')
    expect(mastNextRun(got, 0)).toBe('next run in 20 h')
  })

  it('opens the schedule an agent came from in this Console (D-33)', () => {
    expect(originLinkWord('schedule')).toBe('Open schedule')
    const link = { page_id: 'control-plane', context: { activity_id: 's1' } }
    expect(ownActivityId(link, 'control-plane')).toBe('s1')
    expect(ownActivityId({ page_id: 'kanban', context: { activity_id: 's1' } }, 'control-plane')).toBeNull()
    expect(originAction({ started_from: 'cron', link }, undefined)).toEqual({ word: 'Open schedule', link })
  })
})

it('says "Did not stop" while it holds, before any other word, and not of one that ended', () => {
  const did_not = { action: 'stop', since: 1, item_id: 'i' }
  expect(mastWord({ kind: 'agent.session', provider: 'harness', observed_state: 'running', health: 'degraded', attention_count: 1, did_not })).toBe('Did not stop')
  expect(mastWord({ kind: 'agent.session', provider: 'harness', observed_state: 'running', health: 'degraded', attention_count: 1, did_not: { ...did_not, action: 'close' } })).toBe('Did not close')
  expect(mastWord({ kind: 'agent.session', provider: 'harness', observed_state: 'stopped', health: 'unknown', attention_count: 0, did_not })).not.toBe('Did not stop')
})

describe('a program outside iii (D-140)', () => {
  const program = (attributes: Record<string, unknown>) => detail({ kind: 'process.outside', management: 'observed', attributes })
  it('says whose it is and what it runs, or that iii does not know', () => {
    expect(outsideFacts(program({ user: 'ana', command: 'sh backup.sh', cwd: '/srv' })).map((r) => r.value)).toEqual(['ana', 'sh backup.sh', '/srv'])
    expect(outsideFacts(program({}))).toEqual([{ label: 'User', value: "iii doesn't know whose it is" }])
    expect(outsideFacts(detail({ kind: 'container', management: 'observed' }))).toEqual([])
  })
  it("says iii cannot stop another user's, and can stop the person's own (D-336)", () => {
    const of = (capabilities: string[], attributes: Record<string, unknown> = {}) => outsideDetailPanel({ ...program(attributes), observed_state: 'running', capabilities }).detail
    expect(of([], { user: 'ana' })).toBe("It belongs to ana on this computer. iii can't stop it.")
    expect(of([])).toBe("It belongs to another user on this computer. iii can't stop it.")
    expect(of(['stop'], { user: 'me' })).toContain('iii can stop it')
  })
})
