import { describe, expect, it } from 'vitest'
import {
  allowanceAgeMs,
  allowanceState,
  budgetLimit,
  canTurnOn,
  mask,
  grantsLine,
  needsDanger,
  pendingWords,
  refusalWord,
  signInState,
  stageOf,
  toggleKind,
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
  it('writes limits and masks names', () => {
    expect(budgetLimit('daily_cost_usd', 5)).toBe('$5.00 a day')
    expect(budgetLimit('max_concurrent_agents', 1)).toBe('1 agent at once')
    expect(mask('Project A')).toBe('P' + '\u00b7'.repeat(8))
  })
})
