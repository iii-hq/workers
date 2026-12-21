import { describe, expect, it } from 'vitest'
import { actionButton } from './model'
import {
  blastLens,
  blastTag,
  blastTiles,
  willWord,
  deletesItem,
  DELETES_SCHEDULE,
  bulkNote,
  confirmLabel,
  detailMood,
  doneHeadline,
  finishedHeadline,
  hasChat,
  messageBoxCopy,
  isDestructive,
  lensOf,
  lensSentence,
  managementChip,
  mastNextRun,
  mastWord,
  originAction,
  originLinkWord,
  ownActivityId,
  originChip,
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

describe('the blast', () => {
  const preview = { will_apply: [{ activity_id: 'a', name: 'a' }, { activity_id: 'b', name: 'b' }, { activity_id: 'c', name: 'c' }], kept_shared: [{ activity_id: 'd', name: 'd' }], impacted: [], skipped: [], memory_in_use_bytes: null } as unknown as Preview

  it('has four tiles and carries the count in the button', () => {
    const tiles = blastTiles(preview, 'stop', '1.2 GiB in use')
    expect(tiles.map((t) => `${t.word} ${t.n}`)).toEqual(['Will stop 3', 'Kept 1', 'Lose their target 0', 'Skipped 0'])
    expect(tiles[0].hint).toBe('1.2 GiB in use')
    expect(confirmLabel('stop', 3)).toBe('Stop 3')
    expect(confirmLabel('pause', 2)).toBe('Pause 2')
    expect(isDestructive('stop')).toBe(true)
    expect(isDestructive('pause')).toBe(false)
  })

  it('says the verb of the action in the list, the tile and the row tag, not always stop (D-37)', () => {
    expect(blastTiles(preview, 'run', null)[0]).toMatchObject({ word: 'Will run', hint: 'Starts a run now' })
    expect(blastTiles(preview, 'pause', null)[0]).toMatchObject({ word: 'Will pause', hint: 'Nothing running' })
    expect(blastTiles(preview, 'resume', null)[0].word).toBe('Will resume')
    expect(blastTiles(preview, 'stop', null)[0].word).toBe('Will stop')
    expect(willWord('restart')).toBe('Will restart')
    expect(blastTag('stop', null, 'run').text).toBe('Will run')
  })

  it('says a saved schedule is deleted by Stop, from the machine or by the kind (D-37)', () => {
    expect(deletesItem({ effect: 'deleted' }, 'stop', 'schedule')).toBe(true)
    expect(deletesItem({ effect: null }, 'stop', 'schedule')).toBe(true)
    expect(deletesItem({}, 'stop', 'schedule')).toBe(true)
    expect(deletesItem({}, 'stop', 'shell.job')).toBe(false)
    expect(deletesItem({}, 'pause', 'schedule')).toBe(false)
    expect(deletesItem({ effect: 'other' }, 'stop', 'schedule')).toBe(false)
    expect(DELETES_SCHEDULE).toBe('Deletes the saved schedule: it will not run again.')
    expect(actionButton('run')).toBe('Run now')
    expect(actionButton('stop')).toBe('Stop…')
  })

  it('titles single and bulk previews', () => {
    expect(previewHeadline('stop', {}, 'Agent session')).toBe('Stop Agent session?')
    expect(previewHeadline('pause', { selector: 'background' }, 'x')).toBe('Pause background work?')
    expect(previewHeadline('stop', { selector: 'unused' }, 'x')).toBe('Stop unused work?')
    expect(bulkNote({ selector: 'background' })).toMatch(/not background work/)
    expect(bulkNote({})).toBeNull()
    expect(doneHeadline('stop', 3)).toBe('Stopped 3')
  })

  it('tags rows', () => {
    expect(blastTag('keep').text).toBe('Kept · shared')
    expect(blastTag('aff', 3000).text).toBe('Loses :3000')
    expect(blastTag('uses', 3000).text).toBe('Uses :3000')
    expect(blastTag('stop').text).toBe('Will stop')
  })
})

describe('blast lens', () => {
  it('hangs the touched work under the target and the consumers of what is kept', () => {
    const preview = {
      will_apply: [{ activity_id: 'a', name: 'a' }, { activity_id: 'b', name: 'sub', label: 'Subagent' }],
      kept_shared: [{ activity_id: 'c', name: 'srv', used_by: ['z'] }],
      impacted: [],
      skipped: [],
    } as unknown as Preview
    const lens = blastLens(preview, 'a', 'Agent session', new Map([['z', { label: 'Agent session', kind: 'agent.session' }]]))
    expect(lens.self.name).toBe('Agent session')
    expect(lens.children.map((c) => c.id)).toEqual(['b', 'c'])
    expect(lens.usedBy.map((c) => c.name)).toEqual(['Agent session'])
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
    expect(finishedHeadline('4m')).toBe('It finished 4m ago')
    expect(finishedHeadline('')).toBe('It finished')
    expect(finishedHeadline('just now')).toBe('It finished just now')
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
    expect(mastWord({ kind: 'terminal.agent', provider: 'tmux', observed_state: 'failed', health: 'ok', attention_count: 0, reason: null })).toBe('Failed')
    expect(mastWord({ kind: 'terminal.agent', provider: 'tmux', observed_state: 'running', health: 'ok', attention_count: 0, reason: 'idle' })).toBe('Idle')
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
