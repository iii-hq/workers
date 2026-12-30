import { describe, expect, it, vi } from 'vitest'
import {
  recheckWhileVisible,
  onlyOffers,
  requestRow,
  allowanceAgeMs,
  allowanceState,
  budgetLimit,
  canTurnOn,
  crossingRows,
  crossingText,
  leavesRows,
  grantsLine,
  needsDanger,
  pendingWords,
  refusalWord,
  signInState,
  stageOf,
  toggleKind,
  pickKind,
  kindsChange,
  kindsSettled,
  turnOnChange,
  wasSharing,
} from './sharing-model'
import type { Federation } from './types'

function fed(over: Partial<Federation> = {}, link: Partial<Federation['link']> = {}): Federation {
  return {
    sharing: false,
    machine_id: 'm',
    machine_name: 'Machine',
    public_key: null,
    projects: [{ id: 'p1', name: 'Project A', shared: false }],
    remote_commands: 'off',
    accept_work: { enabled: false, kinds: [] },
    fleet_budgets: false,
    history_sync: false,
    fleet_allowance: null,
    link: { state: 'off', machine_id: null, last_push_at: null, error: null, pending: [], ...link },
    ...over,
  }
}

describe('which drawing Sharing shows', () => {
  it.each([
    ['worker_missing', false, 'not_installed'],
    ['signed_out', false, 'signed_out'],
    ['linking', true, 'linking'],
    ['pending', false, 'linking'],
    ['removed', false, 'removed'],
    ['error', true, 'error'],
    ['off', false, 'off'],
    ['linked', true, 'on'],
    ['linked', false, 'off'],
    ['offline', true, 'on'],
  ])('link %s with sharing %s is %s', (state, sharing, stage) => {
    expect(stageOf(fed({ sharing }, { state }))).toBe(stage)
  })

  it('tells a signed-out machine that was sharing from one that never did', () => {
    expect(wasSharing(fed({ sharing: true }))).toBe(true)
    expect(wasSharing(fed())).toBe(false)
  })
})

describe('turning sharing on', () => {
  it('stays disabled until a project is chosen, and says why', () => {
    expect(canTurnOn(new Set())).toEqual({ ok: false, why: 'Choose at least one project.' })
    expect(canTurnOn(new Set(['p1'])).ok).toBe(true)
  })
  it('sends every project with its choice and a trimmed name', () => {
    expect(turnOnChange(new Set(['p1']), [{ id: 'p1' }, { id: 'p2' }], ' Mac ')).toEqual({
      sharing: true,
      machine_name: 'Mac',
      projects: { p1: true, p2: false },
      remote_commands: 'respond_and_control',
      chat: true,
    })
  })
})

describe('the grants', () => {
  it('asks first only when ticking Shell commands on', () => {
    expect(needsDanger('shell.job', [])).toBe(true)
    expect(needsDanger('shell.job', ['shell.job'])).toBe(false)
    expect(needsDanger('agent.session', [])).toBe(false)
    expect(toggleKind(['a'], 'b')).toEqual(['a', 'b'])
    expect(toggleKind(['a', 'b'], 'a')).toEqual(['b'])
  })
  it('names the refusal reasons and any unknown one', () => {
    expect(refusalWord('project_not_shared')).toBe('Project not shared')
    expect(refusalWord('over_budget')).toBe('Over a budget')
    expect(refusalWord('new_reason')).toBe('New reason')
    expect(refusalWord(null)).toBe('Refused')
  })
  it('writes the boundary line', () => {
    expect(grantsLine(fed({ sharing: true, projects: [{ id: 'a', name: 'A', shared: true }, { id: 'b', name: 'B', shared: true }] }))).toBe('Sharing 2 projects \u00b7 remote commands off')
    expect(grantsLine(fed({ remote_commands: 'respond_and_control', projects: [{ id: 'a', name: 'A', shared: true }] }))).toBe('Sharing 1 project \u00b7 remote commands on')
  })
  it('lists what waits for the connection', () => {
    expect(pendingWords(['machine_removal', 'history_deletion'])).toEqual(['Removing what was sent', 'Deleting synced history'])
  })
})

describe('budgets across machines', () => {
  const now = 1_800_000_000_000
  it('is off, none, fresh or stale', () => {
    expect(allowanceState(fed(), now)).toBe('off')
    expect(allowanceState(fed({ fleet_budgets: true }), now)).toBe('none')
    expect(allowanceState(fed({ fleet_budgets: true, fleet_allowance: { budgets: [] } }), now)).toBe('fresh')
    expect(allowanceState(fed({ fleet_budgets: true, fleet_allowance: { at: now - 60_000, budgets: [] } }), now)).toBe('fresh')
    expect(allowanceState(fed({ fleet_budgets: true, fleet_allowance: { at: now - 3_600_000, budgets: [] } }), now)).toBe('stale')
  })
})

describe('age of the limits', () => {
  it('prefers when this machine received them', () => {
    const now = 1_800_000_000_000
    expect(allowanceAgeMs({ at: now - 9_000_000, received_at: now - 1000, budgets: [] }, now)).toBe(1000)
  })
})

describe('signing in', () => {
  const now = Date.parse('2026-12-19T10:00:00Z')
  const device = (expires_at: string) => ({ user_code: 'ABCD-1234', verification_uri: 'https://x/device', expires_at })
  it('waits for the code, then expires it', () => {
    expect(signInState(null, now, null)).toBe('idle')
    expect(signInState({ status: 'waiting', device: device('2026-12-19T10:05:00Z') }, now, null)).toBe('waiting')
    expect(signInState({ status: 'waiting', device: device('2026-12-19T09:59:00Z') }, now, null)).toBe('expired')
  })
  it('fails on a call error or a refused sign-in', () => {
    expect(signInState(null, now, 'no')).toBe('failed')
    expect(signInState({ status: 'signed_out', error: { message: 'refused' } }, now, null)).toBe('failed')
  })
})

describe('words', () => {
  it('writes limits', () => {
    expect(budgetLimit('daily_cost_usd', 5)).toBe('$5.00 a day')
    expect(budgetLimit('max_concurrent_agents', 1)).toBe('1 agent at once')
  })
})

describe('what leaves', () => {
  const view = {
    machine: { name: 'Laptop' },
    projects: [{ id: 'p1', name: 'Shop', cloud: ['c1', 'c2'] }, { id: 'p2', name: 'Docs' }],
    activities: [{ label: 'Agent session', project_id: 'p1', observed_state: 'running', health: 'healthy' }],
    attention: [{}],
  }
  const row = (term: string, over: Partial<Federation> = {}, v: Parameters<typeof leavesRows>[0] = view) => leavesRows(v, fed(over)).find((r) => r.term === term)

  it('says each link by its id only, and what of the repository goes encrypted', () => {
    expect(row('Projects in iii cloud')).toEqual({
      term: 'Projects in iii cloud',
      lines: ['Shop: c1, c2'],
      note: 'Which iii cloud project each project is linked to (its id only). The repository, branch and commits go encrypted, only for your browsers.',
    })
  })
  it('names the project of each activity', () => {
    expect(row('Activities')?.lines).toEqual(['Agent session · Shop · running · healthy'])
    expect(row('Activities', {}, { ...view, activities: [] })?.lines).toEqual(['None running'])
    expect(row('Needs you')?.lines).toEqual(['1 item'])
  })
  it('says that what an approval would do goes too, with its command or path, and only encrypted', () => {
    expect(row('Needs you')?.note).toBe('The kind of each one, and the function an approval is for. What it would do and delete, which may be a command or a path: encrypted, only for your browsers.')
  })
  it('follows the switches: the chat and the history', () => {
    expect(row('Conversations', { chat: true })?.note).toContain('encrypted, only for that browser')
    expect(row('Conversations', { chat: false })?.lines).toEqual(['Off'])
    // An agent's last sentence is of its conversation: it leaves only with it (D-145).
    expect(row('Names of the work', { chat: true })?.note).toBe('What each one is called, the last sentence of an agent that ended, the step that failed and which work made which commit: encrypted, only for your browsers.')
    expect(row('Names of the work', { chat: false })?.note).toBe('What each one is called, the step that failed and which work made which commit: encrypted, only for your browsers.')
    // So are why it asks, its questions and its words on a fix.
    expect(row('Needs you', { chat: true })?.note).toBe('The kind of each one, and the function an approval is for. What it would do and delete, which may be a command or a path, why the agent asks, and a question with its options: encrypted, only for your browsers.')
    expect(row('Fixes', { chat: true })?.note).toBe("The files each one changed and what tested them, with the agent's words: encrypted, only for your browsers.")
    expect(row('Fixes', { chat: false })?.note).toBe('The files each one changed and what tested them: encrypted, only for your browsers.')
    expect(row('Decisions', { chat: true })?.note).toBe('The last 50 answers given for you: what each one was about, what was answered, when and from where: encrypted, only for your browsers.')
    expect(row('Decisions', { chat: false })?.note).toBe('The last 50 answers given for you: what each one was about, when and from where: encrypted, only for your browsers.')
    expect(row('Channels')?.note).toBe('Which ones call you, where each one sends and whether the last one arrived: encrypted, only for your browsers.')
    expect(row('History', { history_sync: false })?.lines).toEqual(['Off'])
  })
})

describe('the log of what came from iii cloud', () => {
  const row = (over: Record<string, unknown>) =>
    ({ command_id: 'c', origin: 'cloud', kind: 'commands.execute', target: 't', issued_by: 'web', issued_at: 1, received_at: 2, finished_at: 3, result: 'accepted', status: 'completed', reason: null, text: '', detail: null, activity_id: null, ...over }) as never
  it('draws an accepted command', () => {
    expect(requestRow(row({}))).toMatchObject({ tone: 'ok', token: 'Accepted', kind: 'Ran a command', text: null, detail: null, at: 3, by: 'web' })
  })
  it('draws a refused offer with its sentence, detail and activity', () => {
    const r = requestRow(row({ kind: 'work.offer', result: 'refused', reason: 'invalid_input', text: 'The input was not valid.', detail: 'this machine has no default model', activity_id: 'a1' }))
    expect(r).toMatchObject({ tone: 'warn', token: 'Refused', kind: 'Offered work', text: 'The input was not valid.', detail: 'this machine has no default model', activityId: 'a1' })
  })
  it('falls back to the reason code when the sentence is empty, and marks a failure', () => {
    expect(requestRow(row({ result: 'refused', reason: 'grant_off' })).text).toBe('Grant off')
    expect(requestRow(row({ result: 'failed', reason: 'busy' }))).toMatchObject({ tone: 'alert', token: 'Failed', text: 'Busy' })
  })
  it('keeps only offers in the offers log and uses the newest time known', () => {
    expect(onlyOffers([row({ kind: 'work.offer' }), row({ kind: 'commands.execute' })])).toHaveLength(1)
    expect(requestRow(row({ finished_at: null })).at).toBe(2)
  })
})

describe('what crosses to iii cloud', () => {
  it('names a row without empty parts', () => {
    const projects = [{ id: 'p1', name: 'loja-api' }]
    expect(crossingText({ label: 'Browser session', project_id: null, observed_state: 'stopped' }, projects)).toBe('Browser session · stopped')
    expect(crossingText({ label: 'Agent session', project_id: 'p1', observed_state: 'running' }, projects)).toBe('Agent session · loja-api · running')
  })
  it('shows running work before what ended', () => {
    const rows = [
      { id: 'a', observed_state: 'stopped' },
      { id: 'b', observed_state: 'running' },
      { id: 'c', observed_state: 'completed' },
      { id: 'd', observed_state: 'waiting' },
    ]
    expect(crossingRows(rows, 3).map((r) => r.id)).toEqual(['b', 'd', 'a'])
  })
})

describe('ticking kinds of work', () => {
  it('keeps a first tick the machine has not saved when a second one comes', () => {
    let wanted: string[] | null = null
    wanted = pickKind(wanted, [], 'agent.session')
    wanted = pickKind(wanted, [], 'workflow.run')
    expect(wanted).toEqual(['agent.session', 'workflow.run'])
    expect(pickKind(null, ['agent.session'], 'agent.session')).toEqual([])
  })
  it('saves the list ticked, and with all of them it is every kind again (D-263)', () => {
    expect(kindsChange(['shell.job'])).toEqual({ accept_work: { kinds: ['shell.job'] } })
    expect(kindsChange(['shell.job', 'agent.session', 'workflow.run'])).toEqual({ accept_work: { all: true } })
  })
  it('settles when the machine saved the same kinds in any order', () => {
    expect(kindsSettled(['a', 'b'], ['b', 'a'])).toBe(true)
    expect(kindsSettled(['a', 'b'], ['a'])).toBe(false)
  })
})

describe('an open Sharing view asks again', () => {
  it('reads the sign-in again every 30 s while the page is visible, and stops when closed', () => {
    vi.useFakeTimers()
    let visible = true
    const refresh = vi.fn()
    const stop = recheckWhileVisible(refresh, () => visible)
    vi.advanceTimersByTime(30_000)
    expect(refresh).toHaveBeenCalledTimes(1)
    visible = false
    vi.advanceTimersByTime(60_000)
    expect(refresh).toHaveBeenCalledTimes(1)
    visible = true
    stop()
    vi.advanceTimersByTime(60_000)
    expect(refresh).toHaveBeenCalledTimes(1)
    vi.useRealTimers()
  })
})
