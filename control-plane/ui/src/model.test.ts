import { describe, expect, it } from 'vitest'
import {
  activityWord,
  kindWord,
  nothingToDoText,
  previewOf,
  buildTree,
  fromCloud,
  groupWork,
  isActive,
  outcomeOf,
  previewDelta,
  previewReducer,
  type PreviewState,
  previewView,
  queueEntries,
  refusalText,
  rowActions,
  sharedWorkWarning,
  sortQueue,
  spentToday,
  stripView,
  summaryLine,
  toneOf,
  workViewState,
} from './model'
import { FEDERATION_EVENTS, LIVE_EVENTS } from './api'
import type { ActivitySummary, AttentionItem, Preview, PreviewItem, ProjectRow } from './types'

function activity(id: string, over: Partial<ActivitySummary> = {}): ActivitySummary {
  return {
    id,
    kind: 'shell.job',
    label: 'Shell job',
    name: id,
    provider: 'shell',
    project_id: 'p1',
    parent_id: null,
    root_id: null,
    owner: null,
    management: 'managed',
    desired_state: 'running',
    observed_state: 'running',
    health: 'healthy',
    reason: null,
    capabilities: ['stop'],
    started_at: 1,
    finished_at: null,
    cpu_percent: null,
    rss_bytes: null,
    ports: null,
    attention_count: 0,
    cp_rev: 1,
    ...over,
  }
}

function item(id: string, over: Partial<AttentionItem> = {}): AttentionItem {
  return {
    id,
    activity_id: null,
    project_id: null,
    source: 'harness',
    kind: 'approval',
    severity: 'warning',
    title: null,
    description: null,
    actions: [],
    state: 'open',
    created_at: 1,
    ...over,
  }
}

function preview(over: Partial<Preview> = {}): Preview {
  return {
    preview_id: 'pv',
    plan_hash: 'h',
    expires_at: 0,
    action: 'stop',
    target: {},
    counts: { will_apply: 0, kept_shared: 0, impacted: 0, skipped: 0 },
    will_apply: [],
    kept_shared: [],
    impacted: [],
    skipped: [],
    memory_in_use_bytes: null,
    requires_approval: false,
    ...over,
  }
}

const projects: ProjectRow[] = [{ id: 'p1', name: 'Project A', active_count: 2, attention_count: 1 }]

describe('the state of an activity', () => {
  it('maps every observed state to one tone', () => {
    const tones = Object.fromEntries(
      ['running', 'waiting', 'failed', 'pending', 'starting', 'paused', 'stopping', 'completed', 'stopped', 'unknown', 'weird'].map(
        (s) => [s, toneOf({ observed_state: s })],
      ),
    )
    expect(tones).toEqual({
      running: 'run',
      waiting: 'wait',
      failed: 'fail',
      pending: 'queued',
      starting: 'queued',
      paused: 'paused',
      stopping: 'paused',
      completed: 'done',
      stopped: 'paused',
      unknown: 'unknown',
      weird: 'unknown',
    })
  })

  it('counts a disconnected activity as active and a finished one as not', () => {
    expect(isActive({ observed_state: 'unknown' })).toBe(true)
    expect(isActive({ observed_state: 'completed' })).toBe(false)
  })

  it('offers buttons only for managed activities and only the capabilities they have', () => {
    expect(rowActions(activity('a', { capabilities: ['inspect', 'stop', 'pause'] }))).toEqual(['pause', 'stop'])
    expect(rowActions(activity('a', { management: 'observed', capabilities: ['stop'] }))).toEqual([])
  })

  it('reads the chip "From iii cloud" from from_cloud', () => {
    expect(fromCloud({ from_cloud: true })).toBe(true)
    expect(fromCloud({ from_cloud: false })).toBe(false)
    expect(fromCloud({})).toBe(false)
  })
})

describe('grouping the work', () => {
  it('puts projects first, then other work, infrastructure, scheduled and recently completed', () => {
    const groups = groupWork(
      [
        activity('w', { kind: 'worker.instance', project_id: null }),
        activity('s', { kind: 'schedule.run', project_id: null }),
        activity('o', { project_id: null }),
        activity('a', { project_id: 'p1' }),
      ],
      [activity('done', { observed_state: 'completed' })],
      projects,
    )
    expect(groups.map((g) => g.title)).toEqual(['Project A', 'Other work', 'Infrastructure', 'Scheduled', 'Recently completed'])
    expect(groups[0].attention).toBe(1)
  })

  it('builds the tree by parent and treats a parent outside the group as a root', () => {
    const roots = buildTree([
      activity('child', { parent_id: 'root', started_at: 3 }),
      activity('root', { started_at: 1 }),
      activity('orphan', { parent_id: 'elsewhere', started_at: 2 }),
    ])
    expect(roots.map((r) => r.activity.id)).toEqual(['root', 'orphan'])
    expect(roots[0].children.map((c) => c.activity.id)).toEqual(['child'])
  })

  it('totals what is measured and says nothing about what is not', () => {
    const [group] = groupWork([activity('a', { cpu_percent: 10, rss_bytes: 100 }), activity('b')], [], projects)
    expect(group.totals).toMatchObject({ count: 2, cpu: 10, rss: 100, hasCpu: true, hasRss: true })
  })

  it('writes the status line', () => {
    expect(summaryLine([activity('a'), activity('w', { kind: 'worker.instance', project_id: null })])).toBe(
      '2 active in 1 project · 1 worker',
    )
  })
})

describe('what needs you', () => {
  it('orders by severity, then newest', () => {
    const sorted = sortQueue([
      item('old-warning', { created_at: 1 }),
      item('new-warning', { created_at: 5 }),
      item('critical', { severity: 'critical', created_at: 0 }),
      item('info', { severity: 'info', created_at: 9 }),
    ])
    expect(sorted.map((i) => i.id)).toEqual(['critical', 'new-warning', 'old-warning', 'info'])
  })

  it('numbers the cards, ties each to its activity and counts the rest', () => {
    const { shown, more } = queueEntries(
      [item('a', { activity_id: 'x', severity: 'critical', kind: 'failure' }), item('b'), item('c')],
      [activity('x')],
      2,
    )
    expect(shown.map((e) => [e.pin, e.tone, e.activity?.id ?? null])).toEqual([
      [1, 'fail', 'x'],
      [2, 'warn', null],
    ])
    expect(more).toBe(1)
  })
})

describe('which state the Work view shows', () => {
  const base = { loaded: false, error: null, activeCount: 0, completedCount: 0 } as const
  it('loads until the first answer', () => expect(workViewState(base)).toBe('loading'))
  it('shows the error only when there is nothing to show', () => {
    expect(workViewState({ ...base, error: 'x' })).toBe('error')
    expect(workViewState({ ...base, loaded: true, error: 'x', activeCount: 2 })).toBe('ready')
  })
  it('is empty only when nothing runs and nothing finished', () => {
    expect(workViewState({ ...base, loaded: true })).toBe('empty')
    expect(workViewState({ ...base, loaded: true, completedCount: 1 })).toBe('ready')
  })
})

describe('the machine strip', () => {
  const machine = { cpu_percent: 40, memory_used: 50, memory_total: 100, pressure: 'normal', sampled_at: 1 }
  it('says Healthy, Under pressure or Unknown', () => {
    const summary = (pressure: string | null, present = true) => ({
      machine: present ? { ...machine, pressure } : null,
      cost_today: null,
      system_worker: 'present',
    })
    expect(stripView(summary('normal'), []).label).toBe('Healthy')
    expect(stripView(summary('critical'), []).label).toBe('Under pressure')
    expect(stripView(summary(null, false), []).label).toBe('Unknown')
  })
  it('asks for the system worker only when it says it is missing', () => {
    expect(stripView({ machine: null, cost_today: null, system_worker: 'missing' }, []).needsSystemWorker).toBe(true)
    expect(stripView(null, []).needsSystemWorker).toBe(false)
  })
  it('counts the root agent sessions as agents and shows the cost when known', () => {
    const view = stripView(
      { machine, cost_today: { usd: 1.5 }, system_worker: 'present' },
      [activity('s', { kind: 'agent.session' }), activity('sub', { kind: 'agent.session', parent_id: 's' })],
    )
    expect(view.agents).toBe(1)
    expect(view.agentsWorking).toBe(1)
    expect(view.cost).toBe('$1.50')
    expect(view.memoryFraction).toBe(0.5)
  })
  it('says CPU in cores of the machine', () => {
    const view = stripView({ machine: { ...machine, cpu_count: 8 }, cost_today: null, system_worker: 'present' }, [])
    expect(view.cores).toBeCloseTo(3.2)
    expect(view.cpuCount).toBe(8)
  })
})

describe('the command preview', () => {
  const full = preview({
    will_apply: [{ activity_id: 'a', name: 'A' }, { activity_id: 'b', name: 'B' }],
    kept_shared: [{ activity_id: 'k', name: 'K', used_by: ['z'] }],
    impacted: [{ activity_id: 'i', name: 'I', effect: 'loses_target' }],
    skipped: [{ activity_id: 's', name: 'S', why: 'terminal' }],
    memory_in_use_bytes: 1024,
  })

  it('classifies every activity once: red stops, ink is kept, amber is affected, grey is skipped', () => {
    const view = previewView(full)
    expect(view.counts).toEqual({ stop: 2, keep: 1, aff: 1, skip: 1 })
    expect([...view.classes]).toEqual(
      expect.arrayContaining([['a', 'stop'], ['b', 'stop'], ['k', 'keep'], ['i', 'aff'], ['s', 'skip']]),
    )
    expect(view.hasShared).toBe(true)
    expect(view.nothingToDo).toBe(false)
  })

  it('lets the work that will stop win when an activity is listed twice', () => {
    const view = previewView(preview({ will_apply: [{ activity_id: 'a', name: 'A' }], impacted: [{ activity_id: 'a', name: 'A' }] }))
    expect(view.classes.get('a')).toBe('stop')
  })

  it('has nothing to do when nothing will stop', () => {
    expect(previewView(preview()).nothingToDo).toBe(true)
  })

  it('walks loading → ready → running → done', () => {
    let state: PreviewState = { phase: 'loading' }
    state = previewReducer(state, { type: 'previewed', preview: full })
    expect(state).toMatchObject({ phase: 'ready', changed: null })
    state = previewReducer(state, { type: 'confirm' })
    expect(state.phase).toBe('running')
    state = previewReducer(state, { type: 'executed', command: { command_id: 'c', status: 'partial', results: [] } })
    expect(state).toMatchObject({ phase: 'done', outcome: 'partial' })
  })

  it('replaces a stale preview and says how the counts moved', () => {
    let state: PreviewState = previewReducer({ phase: 'loading' }, { type: 'previewed', preview: full })
    const bigger = preview({ ...full, will_apply: [...full.will_apply, { activity_id: 'c', name: 'C' }] })
    state = previewReducer(state, { type: 'confirm' })
    state = previewReducer(state, { type: 'stale', preview: bigger })
    expect(state).toMatchObject({ phase: 'ready', changed: { stop: 1, keep: 0, aff: 0, skip: 0 } })
    expect(previewDelta(full, bigger).stop).toBe(1)
  })

  it('does not confirm twice', () => {
    const running = previewReducer(previewReducer({ phase: 'loading' }, { type: 'previewed', preview: full }), { type: 'confirm' })
    expect(previewReducer(running, { type: 'confirm' })).toBe(running)
  })

  it('names what a refusal means and what to do next', () => {
    expect(refusalText('forbidden', 'A policy keeps it running.').next).toBe('policies')
    expect(refusalText('preview_expired', '').next).toBe('again')
    expect(refusalText('not_found', '').next).toBe('close')
  })

  it('reads the outcome of a command', () => {
    expect(outcomeOf({ status: 'completed' })).toBe('completed')
    expect(outcomeOf({ status: 'refused' })).toBe('failed')
    expect(outcomeOf({ status: 'awaiting_approval' })).toBe('awaiting_approval')
    expect(outcomeOf({ status: 'pending' })).toBe('working')
  })
})

describe('attention actions that need a preview', () => {
  const item = (kind: string, activity_id: string | null = 'a1') => ({ kind, activity_id }) as never
  const act = (id: string) => ({ id, label: id }) as never
  it('opens a preview for stop, restart and pause, and applies the rest at once', () => {
    expect(previewOf(item('orphan'), act('stop'))).toEqual({ action: 'stop', target: { activity_id: 'a1' } })
    expect(previewOf(item('failure'), act('restart'))).toEqual({ action: 'restart', target: { activity_id: 'a1' } })
    expect(previewOf(item('resource_warning', null), act('pause_background'))).toEqual({ action: 'pause', target: { selector: 'background' } })
    expect(previewOf(item('orphan'), act('keep'))).toBeNull()
    expect(previewOf(item('failure'), act('dismiss'))).toBeNull()
  })
})

describe('the stop preview', () => {
  it('says shared work is what is left, not that there is nothing to stop', () => {
    const shared = previewView(preview({ kept_shared: [{ activity_id: 'k', name: 'K', used_by: ['z'] }] }))
    expect(nothingToDoText('stop', shared)).toEqual({
      headline: 'Only shared work is left',
      detail: '1 item is kept because other work uses it. Tick Include shared work to stop it too.',
    })
    const two = previewView(preview({ kept_shared: [{ activity_id: 'k', name: 'K' }, { activity_id: 'l', name: 'L' }] }))
    expect(nothingToDoText('stop', two).detail).toMatch(/^2 items are kept because other work uses them\./)
    expect(nothingToDoText('stop', previewView(preview())).headline).toBe('Nothing to stop')
  })
  it('names what goes on, and why, when nothing here can be stopped (D-98)', () => {
    const left = (...skipped: PreviewItem[]) => nothingToDoText('stop', previewView(preview({ skipped })))
    expect(left({ activity_id: 'b', name: 'shop-api', why: 'provider_unavailable' })).toEqual({ headline: 'shop-api goes on', detail: "Its worker isn't connected. Try again when it is back." })
    expect(left({ activity_id: 'b', name: 'build', why: 'no_capability' })).toEqual({ headline: 'build goes on', detail: "Can't be stopped from here." })
    expect(left({ activity_id: 'b', name: 'B', why: 'observed' }, { activity_id: 'c', name: 'C', why: 'no_capability' }).headline).toBe('Nothing here can be stopped')
    expect(left({ activity_id: 'b', name: 'B', why: 'terminal' }).headline).toBe('Nothing to stop')
  })
})

describe('the activity word of an attention item', () => {
  it('prefers the live label, then the stored one, then a word for the kind, never the raw kind', () => {
    const it = item('i', { activity_kind: 'agent.session', activity_label: 'Refactor' })
    expect(activityWord(it, activity('a', { label: 'Live' }))).toBe('Live')
    expect(activityWord(it, undefined)).toBe('Refactor')
    expect(activityWord({ ...it, activity_label: null }, undefined)).toBe('Agent session')
    expect(activityWord(item('j', { activity_kind: 'weird.thing' }), undefined)).toBe('Activity')
    expect(activityWord(item('k'), undefined)).toBeNull()
  })

  it('names the kinds of the limits and rules in words, never by their id', () => {
    expect(kindWord('agent.session')).toBe('Agent session')
    expect(kindWord('workflow.run')).toBe('Workflow run')
    expect(kindWord('shell.command')).toBe('Job')
    expect(kindWord('weird.thing')).toBe('Activity')
  })
})

describe('what the Sharing read follows', () => {
  it('follows iii cloud as well as the control plane, which learns of a removed machine there', () => {
    expect(FEDERATION_EVENTS).toEqual(expect.arrayContaining([...LIVE_EVENTS, 'iii-cloud::on-change']))
  })
})

describe('sharedWorkWarning', () => {
  it('counts one shared activity in the singular', () => {
    expect(sharedWorkWarning(1)).toBe('1 activity is in use by other work. Stopping it can break what depends on it.')
    expect(sharedWorkWarning(3)).toBe('3 activities are in use by other work. Stopping them can break what depends on them.')
    expect(sharedWorkWarning(undefined)).toMatch(/^Some activities are/)
  })
})

describe('what "Cost today" is made of (D-140)', () => {
  const by = (project_id: string, cost_today_usd: number | null, tokens_today = 10) => ({ project_id, cost_today_usd, tokens_today, active_count: 0, attention_count: 0, cpu_percent: null, rss_bytes: null })
  const who = (activity_id: string, name: string, project_id: string | null, usd: number | null) => ({ activity_id, name, project_id, usd, tokens: 10 })
  const name = (id: string) => ({ shop: 'loja-api', site: 'site-loja' })[id] ?? null

  it('is each project, the dearest first, and what is of none, and the parts are the whole', () => {
    const spent = [who('a', 'Checkout', 'shop', 0.3), who('b', 'Images', 'site', 0.27), who('c', 'What is heavy?', null, 0.13)]
    const groups = spentToday({ cost_today: { usd: 0.77, tokens: 40, spent }, by_project: [by('site', 0.27), by('shop', 0.37, 20), by('quiet', 0, 0)] }, name)
    expect(groups.map((g) => [g.name, g.amount, g.rows.map((r) => `${r.name} ${r.amount}`), g.rest])).toEqual([
      ['loja-api', '$0.37', ['Checkout $0.30'], '$0.07'],
      ['site-loja', '$0.27', ['Images $0.27'], null],
      ['No project', '$0.13', ['What is heavy? $0.13'], null],
    ])
  })
  it('says the tokens of what nobody priced, never $0.00', () => {
    const spent = [who('a', 'Local model', 'shop', null)]
    expect(spentToday({ cost_today: { usd: null, tokens: 10, spent }, by_project: [by('shop', null)] }, name)).toEqual([{ id: 'shop', name: 'loja-api', amount: '10 tokens', rows: [{ id: 'a', name: 'Local model', amount: '10 tokens' }], rest: null }])
  })
  it('has nothing to open when nothing was spent, or the worker is from before', () => {
    expect(spentToday({ cost_today: { usd: 0, tokens: 0, spent: [] }, by_project: [] }, name)).toEqual([])
    expect(spentToday({ cost_today: { usd: 1, tokens: 5 }, by_project: [by('shop', 1)] }, name)).toEqual([])
  })
})
