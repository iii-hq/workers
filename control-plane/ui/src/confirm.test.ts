import { describe, expect, it } from 'vitest'
import { deletesItem, doneWords, extentOf, foundFor, groupsFor, lineNote, lineTitle, marksFor, placeFor, someOf, stillGroup, underWords } from './confirm'
import type { ActivitySummary, Command, Preview, PreviewItem, PreviewRequest } from './types'

const act = (over: Partial<ActivitySummary> & { id: string }): ActivitySummary =>
  ({ kind: 'agent.session', label: 'Agent session', name: over.id, provider: 'harness', project_id: 'x', parent_id: null, management: 'managed', observed_state: 'running', capabilities: ['pause', 'stop'], ports: null, uses_ports: null, used_by_count: 0, ...over }) as ActivitySummary
const items = (...ids: string[]): PreviewItem[] => ids.map((id) => ({ activity_id: id, name: id }))
const preview = (over: Partial<Preview>): Preview =>
  ({ preview_id: 'p', plan_hash: 'h', expires_at: 0, action: 'stop', target: {}, counts: { will_apply: 0, kept_shared: 0, impacted: 0, skipped: 0 }, will_apply: [], kept_shared: [], impacted: [], skipped: [], memory_in_use_bytes: null, requires_approval: false, ...over })
const stop = (id: string, from: PreviewRequest['from'] = 'row'): PreviewRequest => ({ action: 'stop', target: { activity_id: id }, title: id, from })
const NONE = new Set<string>()

// The tree of `plan`'s own cases: finished, only watched, unable, used by another, and one from outside iii.
const rows = [
  act({ id: 'Fix the release step' }),
  act({ id: 'Read the logs', parent_id: 'Fix the release step' }),
  act({ id: 'Dev server', parent_id: 'Read the logs', kind: 'shell.job', ports: [3000], used_by_count: 1 }),
  act({ id: 'ended', parent_id: 'Fix the release step', observed_state: 'completed' }),
  act({ id: 'seen', parent_id: 'Fix the release step', management: 'observed' }),
  act({ id: 'unable', parent_id: 'Fix the release step', capabilities: ['pause'] }),
  act({ id: 'page', parent_id: 'Fix the release step', kind: 'browser.session', capabilities: ['close'] }),
  act({ id: 'New checkout', project_id: 'y', uses_ports: [3000] }),
]
const byId = new Map(rows.map((a) => [a.id, a]))
const project = (id: string | null) => (id ? `Project ${id.toUpperCase()}` : null)

describe('what the loaded tree already says', () => {
  it('takes the target and what is under it, by the rules of the plan', () => {
    const found = foundFor(stop('Fix the release step'), rows, NONE)
    expect(found.stop.map((a) => a.id)).toEqual(['Fix the release step', 'Read the logs', 'page'])
    expect(found.checking.map((a) => a.id)).toEqual(['Dev server'])
  })

  it('takes a program outside iii only when it can stop it', () => {
    const outside = act({ id: 'node', kind: 'process.listener', provider: 'ports', management: 'observed', capabilities: ['stop'] })
    expect(foundFor(stop('node'), [outside], NONE).stop).toHaveLength(1)
    expect(foundFor(stop('node'), [{ ...outside, capabilities: [] }], NONE).stop).toHaveLength(0)
  })

  it('reads a project, and what nothing uses', () => {
    expect(foundFor({ action: 'pause', target: { project_id: 'y' }, title: 'Y' }, rows, NONE).stop.map((a) => a.id)).toEqual(['New checkout'])
    expect(foundFor({ action: 'stop', target: { selector: 'unused' }, title: '' }, rows, new Set(['page'])).stop.map((a) => a.id)).toEqual(['page'])
  })

  it('checks who uses it only when something ends', () => {
    expect(foundFor({ ...stop('Dev server'), action: 'pause' }, [act({ id: 'Dev server', used_by_count: 2 })], NONE).checking).toHaveLength(0)
  })
})

describe('one line or the panel', () => {
  const at = (request: PreviewRequest, state: Parameters<typeof placeFor>[1] = { phase: 'loading' }) => placeFor(request, state, foundFor(request, rows, NONE))
  it('asks in the row to run, pause or resume, and to stop one thing nobody uses', () => {
    expect(at({ ...stop('Fix the release step'), action: 'pause' })).toBe('line')
    expect(at(stop('page'))).toBe('line')
    expect(at(stop('Fix the release step'))).toBe('panel')
    expect(at(stop('Dev server'))).toBe('panel')
  })
  it('turns into the panel when the preview brings more', () => {
    expect(at(stop('page'), { phase: 'ready', changed: null, preview: preview({ will_apply: items('page', 'x') }) })).toBe('panel')
    expect(at(stop('page'), { phase: 'ready', changed: null, preview: preview({ will_apply: items('page'), impacted: items('x') }) })).toBe('panel')
    expect(at(stop('page'), { phase: 'ready', changed: null, preview: preview({ will_apply: items('page') }) })).toBe('line')
  })
  it('is always the panel for many things, or with no row to ask in', () => {
    expect(at({ action: 'pause', target: { project_id: 'x' }, title: 'X', from: 'row' })).toBe('panel')
    expect(at({ ...stop('page'), from: undefined })).toBe('panel')
  })
})

describe('the marks on the tree', () => {
  const ready = preview({ will_apply: items('Fix the release step', 'Dev server'), impacted: items('New checkout', 'page'), kept_shared: items('Read the logs') })
  it('says what will stop at once, and hatches what is being checked and who uses it', () => {
    const request = stop('Fix the release step')
    const marks = marksFor(request, { phase: 'loading' }, foundFor(request, rows, NONE), byId)
    expect(marks?.get('page')).toEqual({ effect: 'stop', text: 'Will stop' })
    expect(marks?.get('Dev server')).toEqual({ effect: 'check', text: 'Checking who uses it' })
    expect(marks?.get('New checkout')).toEqual({ effect: 'look', text: null })
  })
  it('says who loses which port when the preview is there', () => {
    const marks = marksFor(stop('Fix the release step'), { phase: 'ready', changed: null, preview: ready }, { stop: [], checking: [] }, byId)
    expect(marks?.get('New checkout')).toEqual({ effect: 'aff', text: 'Loses :3000' })
    expect(marks?.get('page')).toEqual({ effect: 'aff', text: 'Loses what it uses' })
    expect(marks?.get('Read the logs')).toEqual({ effect: 'keep', text: 'Kept · shared' })
  })
  it('leaves the tree alone when it is over or refused', () => {
    expect(marksFor(stop('page'), { phase: 'refused', code: 'x', message: '' }, { stop: [], checking: [] }, byId)).toBeNull()
  })
})

describe('the panel', () => {
  it('lists each thing once, in the groups that are not empty', () => {
    const p = preview({ will_apply: items('Fix the release step', 'Dev server'), impacted: items('New checkout'), skipped: [{ activity_id: 'ended', name: 'ended', why: 'terminal' }, { activity_id: 'seen', name: 'seen', why: 'observed' }, { activity_id: 'Dev server', name: 'Dev server', why: 'observed' }] })
    const groups = groupsFor(p, 'stop', byId, project)
    expect(groups.map((g) => [g.n, g.word, g.port])).toEqual([[2, 'will stop', null], [1, 'loses', 3000], [1, "won't stop", null]])
    expect(groups[0]?.items[1]).toMatchObject({ name: 'Dev server', kind: 'devserver', port: 3000 })
    expect(groups[1]?.items[0]).toMatchObject({ name: 'New checkout', note: 'Project Y' })
    expect(groups[2]?.items).toMatchObject([{ name: 'seen', under: { text: 'iii only watches it' } }])
  })
  it('draws a block for each thing, and weights when there are many', () => {
    expect(extentOf([{ effect: 'stop', n: 2 }, { effect: 'aff', n: 1 }, { effect: 'skip', n: 9 }])).toEqual([{ effect: 'stop', weight: 1 }, { effect: 'stop', weight: 1 }, { effect: 'aff', weight: 1 }])
    expect(extentOf([{ effect: 'stop', n: 40 }, { effect: 'aff', n: 2 }])).toEqual([{ effect: 'stop', weight: 40 }, { effect: 'aff', weight: 2 }])
  })
})

describe('a stop that names what goes with it and what stays (D-98)', () => {
  const tree = [
    act({ id: 'wf', name: 'Build the shop site', kind: 'workflow.run' }),
    act({ id: 'step', name: 'build', kind: 'workflow.node', parent_id: 'wf', capabilities: [] }),
    act({ id: 'srv', name: 'Dev server', kind: 'shell.job', parent_id: 'wf', used_by_count: 2 }),
    act({ id: 'watch', name: 'Watch the files', kind: 'shell.job', parent_id: 'srv' }),
    act({ id: 'mute', name: 'Sync the images', kind: 'shell.job', parent_id: 'wf', capabilities: [] }),
    act({ id: 'api', name: 'Shop API', project_id: 'y' }),
  ]
  const all = new Map(tree.map((a) => [a.id, a]))
  const plan = preview({
    will_apply: [{ activity_id: 'wf', name: 'Build the shop site', kind: 'workflow.run' }],
    stops_with: [{ activity_id: 'step', name: 'build', kind: 'workflow.node', with: 'wf', with_name: 'Build the shop site' }],
    kept_shared: [{ activity_id: 'srv', name: 'Dev server', kind: 'shell.job', used_by: ['api', 'tests'], used_by_names: ['Shop API', 'Integration tests'] }],
    skipped: [{ activity_id: 'mute', name: 'Sync the images', kind: 'shell.job', why: 'no_capability' }, { activity_id: 'gone', name: 'shop-api', kind: 'browser.session', why: 'provider_unavailable' }, { activity_id: 'kan', name: 'KAN-1', kind: 'ticket', why: 'no_capability' }],
  })
  const lines = (p: Preview, known = all) => groupsFor(p, 'stop', known, project).map((g) => [`${g.n} ${g.word}`, ...g.items.map((i) => [i.name, i.under ? underWords(i.under) : i.note].filter(Boolean).join(': '))])

  it('says by name what stops with it, what is kept and for whom, and what no one can stop from here', () => {
    expect(lines(plan)).toEqual([
      ['1 will stop', 'Build the shop site'],
      ['1 stops too', 'build: with Build the shop site'],
      ['2 kept', 'Dev server: used by Shop API and Integration tests', 'Watch the files: with Dev server'],
      ['2 won\'t stop', "Sync the images: can't be stopped from here", "shop-api: its worker isn't connected"],
    ])
  })
  it('draws each one as what it is, also what the tree does not have', () => {
    const groups = groupsFor(plan, 'stop', new Map(), project)
    expect(groups.flatMap((g) => g.items.map((i) => i.kind))).toEqual(['workflow', 'step', 'shell', 'shell', 'browser'])
    expect(groupsFor(plan, 'stop', all, project).find((g) => g.key === 'keep')?.items[0]?.under?.who.map((w) => w.kind)).toEqual(['agent', 'other'])
  })
  it('counts who uses it past two, and those whose name is not said', () => {
    const kept = (used_by: string[], used_by_names?: string[]) => lines(preview({ kept_shared: [{ activity_id: 'srv', name: 'Dev server', used_by, used_by_names }] }))[0]?.[1]
    expect(kept(['a', 'b', 'c', 'd'], ['A', 'B', 'C', 'D'])).toBe('Dev server: used by A, B and 2 more')
    expect(kept(['api', 'hidden'], ['Shop API'])).toBe('Dev server: used by Shop API and 1 more')
    // An older control plane sends the ids alone, and one older still not even them.
    expect(kept(['api'])).toBe('Dev server: used by Shop API')
    expect(lines(preview({ kept_shared: items('srv') }))[0]).toEqual(['2 kept, other work uses it', 'Dev server: Project X', 'Watch the files: with Dev server'])
  })
  it('marks each one in the tree with what happens to it', () => {
    const marks = marksFor(stop('wf'), { phase: 'ready', changed: null, preview: plan }, { stop: [], checking: [] }, all)
    expect(Object.fromEntries([...(marks ?? [])].map(([id, m]) => [id, m.text]))).toEqual({ wf: 'Will stop', step: 'Will stop', srv: 'Kept · shared', watch: 'Kept', mute: "Won't stop", gone: "Won't stop" })
  })
  it('opens the panel when something stops with it, or goes on without it', () => {
    const at = (p: Partial<Preview>) => placeFor(stop('wf'), { phase: 'ready', changed: null, preview: preview({ will_apply: items('wf'), ...p }) }, { stop: tree.slice(0, 1), checking: [] })
    expect(at({})).toBe('line')
    expect(at({ stops_with: plan.stops_with })).toBe('panel')
    expect(at({ skipped: plan.skipped.slice(0, 1) })).toBe('panel')
    expect(at({ skipped: [{ activity_id: 'x', name: 'x', why: 'terminal' }, ...plan.skipped.slice(2)] })).toBe('line')
    expect(at({ will_apply: [], skipped: [{ activity_id: 'wf', name: 'wf', why: 'provider_unavailable' }] })).toBe('line')
  })
  it('keeps "skipped" for what is not a stop', () => {
    expect(groupsFor(plan, 'pause', all, project).at(-1)).toMatchObject({ effect: 'skip', word: 'skipped' })
  })
  it('names some of them in one line', () => {
    expect([['A'], ['A', 'B'], ['A', 'B', 'C']].map(someOf)).toEqual(['A', 'A and B', 'A and 2 more'])
  })
})

describe('what is still running after a stop (D-97)', () => {
  const plan = preview({
    will_apply: [{ activity_id: 'wf', name: 'Build the shop site', kind: 'workflow.run' }, { activity_id: 'web', name: 'shop-api', kind: 'browser.session' }],
    stops_with: [{ activity_id: 'step', name: 'build', kind: 'workflow.node', with: 'wf', with_name: 'Build the shop site' }],
    kept_shared: [{ activity_id: 'srv', name: 'Dev server', kind: 'shell.job', used_by: ['t'], used_by_names: ['Integration tests'] }],
    skipped: [{ activity_id: 'mute', name: 'Sync the images', kind: 'shell.job', why: 'no_capability' }, { activity_id: 'old', name: 'old', why: 'terminal' }],
  })
  const still = (command: Pick<Command, 'status' | 'results'>, p = plan) => {
    const g = stillGroup(p, command, 'stop', new Map(), project)
    return g && [`${g.n} ${g.word}`, ...g.items.map((i) => (i.failed ? '! ' : '') + [i.name, i.under && underWords(i.under)].filter(Boolean).join(': '))]
  }
  it('names what did not stop, with why, before what the preview said would stay', () => {
    const results = [{ activity_id: 'web', name: 'shop-api', status: 'refused', reason: 'provider_unavailable', message: 'The provider of this activity is not connected.' }, { activity_id: 'wf', status: 'completed' }]
    expect(still({ status: 'partial', results })).toEqual(['3 still running', "! shop-api: its worker isn't connected", 'Dev server: used by Integration tests', "Sync the images: can't be stopped from here"])
  })
  it('counts the step of a workflow that did not stop', () => {
    expect(still({ status: 'partial', results: [{ activity_id: 'wf', status: 'failed', reason: 'call_failed', message: 'timeout: 30000ms' }] })?.slice(1, 3)).toEqual(["! Build the shop site: its worker didn't answer", '! build: with Build the shop site'])
  })
  it('names all of it when the whole command was refused, and nothing when it all stopped', () => {
    expect(still({ status: 'refused', results: null })?.slice(0, 3)).toEqual(['5 still running', '! Build the shop site', '! shop-api'])
    expect(still({ status: 'completed', results: [] })).toEqual(['2 still running', 'Dev server: used by Integration tests', "Sync the images: can't be stopped from here"])
    expect(still({ status: 'completed', results: [] }, preview({ will_apply: items('a') }))).toBeNull()
  })
  it('names what the preview did not have, by the result', () => {
    expect(still({ status: 'failed', results: [{ activity_id: 'x', name: 'New one', status: 'failed', reason: 'odd_code', message: null }] }, preview({}))).toEqual(['1 still running', "! New one: its worker didn't say why"])
  })
})

describe('the stop of a saved schedule (D-37)', () => {
  it('says it is deleted, from the machine or by the kind', () => {
    expect(deletesItem({ effect: 'deleted' }, 'stop', 'schedule')).toBe(true)
    expect(deletesItem({ effect: null }, 'stop', 'schedule')).toBe(true)
    expect(deletesItem({}, 'stop', 'shell')).toBe(false)
    expect(deletesItem({}, 'pause', 'schedule')).toBe(false)
    expect(deletesItem({ effect: 'other' }, 'stop', 'schedule')).toBe(false)
    expect(groupsFor(preview({ will_apply: [{ activity_id: 's', name: 'Backup', effect: 'deleted' }] }), 'stop', byId, project)[0]?.items[0]?.note).toBe("won't run again")
  })
  it('says the verb of the action, not always stop', () => {
    expect(groupsFor(preview({ will_apply: items('page') }), 'pause', byId, project)[0]?.word).toBe('will pause')
    expect(marksFor({ ...stop('page'), action: 'run' }, { phase: 'loading' }, { stop: rows.slice(0, 1), checking: [] }, byId)?.get('Fix the release step')?.text).toBe('Will run')
  })
})

describe('the words', () => {
  it('asks by the name of the work and says what happens', () => {
    expect(lineTitle('run', 'Daily report')).toBe('Run Daily report now?')
    expect(lineTitle('pause', 'Image optimization')).toBe('Pause Image optimization?')
    expect(lineNote('pause', 'agent', 0)).toBe('It keeps its place')
    expect(lineNote('pause', 'agent', 2)).toBe('It keeps its place, with 2 more inside it')
    expect(lineNote('stop', 'shell', 0)).toBe('Nothing uses it')
    expect(lineNote('stop', 'schedule', 0)).toBe("Deletes it: it won't run again")
  })
  it('says how many stopped, or the one, and who lost what', () => {
    expect(doneWords('stop', preview({ will_apply: items('Fix the release step', 'Dev server'), impacted: items('New checkout') }), byId)).toEqual({ headline: 'Stopped 2', detail: 'New checkout lost :3000' })
    expect(doneWords('stop', preview({ will_apply: items('page') }), byId)).toEqual({ headline: 'Stopped page', detail: null })
  })
  it('says what was deleted apart (D-189)', () => {
    const backup = { activity_id: 's', name: 'Backup', effect: 'deleted' }
    const said = (...will_apply: Preview['will_apply']) => doneWords('stop', preview({ will_apply }), byId).headline
    expect(said(...items('Fix the release step', 'Dev server'), backup)).toBe('Stopped 2 · deleted 1 schedule')
    expect(said(backup, { ...backup, activity_id: 't' })).toBe('Deleted 2 schedules')
    expect(said(backup)).toBe('Deleted Backup')
  })
})
