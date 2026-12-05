import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import {
  activeProfile,
  createOptionsLoader,
  DEFAULT_PICK,
  type ProfileOption,
  picksOf,
  prunedArgs,
  withPick,
} from './model'

const WORKFLOW: ProfileOption[] = [
  {
    key: 'approve',
    label: 'Approvals',
    choices: [{ value: 'on', label: 'Ask at each step', help: 'Design, Plan and Finish cards' }],
  },
  {
    key: 'finish',
    label: 'Finish',
    choices: [
      { value: 'pr', label: 'Open a PR' },
      { value: 'keep', label: 'Keep the branch' },
    ],
  },
  { key: 'budget_tokens', label: 'Budget', choices: [{ value: '', label: 'No limit' }] },
]

describe('activeProfile', () => {
  it("prefers the chat's agentProfile, else metadata.agent_profile", () => {
    expect(
      activeProfile({
        agentProfile: { id: 'workflow', name: 'Workflow' },
        metadata: { agent_profile: { id: 'deepwork' } },
      }),
    ).toEqual({ id: 'workflow', name: 'Workflow' })
    const stored = { id: 'deepwork', name: 'Deepwork', icon: 'code', color: 'green' }
    expect(activeProfile({ metadata: { agent_profile: stored } })).toEqual(stored)
  })

  it('is null without a string id', () => {
    expect(activeProfile({ metadata: {} })).toBeNull()
    expect(activeProfile({ metadata: { agent_profile: { name: 'x' } } })).toBeNull()
    expect(activeProfile({ metadata: { agent_profile: 'workflow' } })).toBeNull()
  })
})

describe('withPick', () => {
  it("sets a pick and copies other profiles' entries", () => {
    expect(withPick({ profile_args: { deepwork: { finish: 'pr' } } }, 'workflow', 'approve', 'on')).toEqual({
      deepwork: { finish: 'pr' },
      workflow: { approve: 'on' },
    })
  })

  it('Default deletes the key and keeps the entry, even empty', () => {
    expect(withPick({ profile_args: { workflow: { approve: 'on' } } }, 'workflow', 'approve', null)).toEqual({
      workflow: {},
    })
  })

  it('keeps an empty value', () => {
    expect(withPick({}, 'workflow', 'budget_tokens', '')).toEqual({ workflow: { budget_tokens: '' } })
  })

  it('starts from {} when profile_args is not an object', () => {
    for (const bad of ['x', [], null]) {
      expect(withPick({ profile_args: bad }, 'workflow', 'approve', 'on')).toEqual({ workflow: { approve: 'on' } })
    }
  })
})

describe('picksOf', () => {
  it('keeps the empty No limit value; Default is outside the value charset', () => {
    expect(picksOf({ profile_args: { workflow: { budget_tokens: '' } } }, 'workflow', WORKFLOW)).toEqual({
      budget_tokens: '',
    })
    expect(DEFAULT_PICK).not.toMatch(/^[A-Za-z0-9_.,:/@+-]{0,64}$/)
  })
})

describe('prunedArgs', () => {
  it('reduces the entry to declared string choices and copies other entries', () => {
    expect(
      prunedArgs(
        { profile_args: { workflow: { approve: 'on', finish: 'merge', plan_only: 'true' }, deepwork: { x: 'y' } } },
        'workflow',
        WORKFLOW,
      ),
    ).toEqual({ workflow: { approve: 'on' }, deepwork: { x: 'y' } })
    expect(prunedArgs({ profile_args: { workflow: { approve: true } } }, 'workflow', WORKFLOW)).toEqual({
      workflow: {},
    })
  })

  it('is null when there is nothing to prune (no write loop)', () => {
    expect(
      prunedArgs({ profile_args: { workflow: { approve: 'on', budget_tokens: '' } } }, 'workflow', WORKFLOW),
    ).toBeNull()
    expect(prunedArgs({ profile_args: { workflow: {} } }, 'workflow', WORKFLOW)).toBeNull()
    expect(prunedArgs({}, 'workflow', WORKFLOW)).toBeNull()
    expect(prunedArgs({ profile_args: { workflow: 'x' } }, 'workflow', WORKFLOW)).toBeNull()
  })
})

describe('createOptionsLoader', () => {
  const hostWith = (call: (...a: unknown[]) => Promise<unknown>) => ({ iii: { call } }) as unknown as Pick<Host, 'iii'>

  it('one read at a time per profile', async () => {
    const call = vi.fn(async () => ({ options: WORKFLOW }))
    const load = createOptionsLoader(hostWith(call))
    await expect(Promise.all([load('workflow'), load('workflow')])).resolves.toEqual([WORKFLOW, WORKFLOW])
    expect(call).toHaveBeenCalledTimes(1)
    expect(call).toHaveBeenCalledWith('directory::agents::get', { id: 'workflow' })
  })

  it('a later read asks again, so an edited profile shows', async () => {
    const call = vi.fn().mockResolvedValueOnce({ options: WORKFLOW }).mockResolvedValueOnce({ options: [] })
    const load = createOptionsLoader(hostWith(call))
    await expect(load('workflow')).resolves.toEqual(WORKFLOW)
    await expect(load('workflow')).resolves.toEqual([])
    expect(call).toHaveBeenCalledTimes(2)
  })

  it('a profile without options loads as []', async () => {
    await expect(createOptionsLoader(hostWith(vi.fn(async () => ({}))))('workflow')).resolves.toEqual([])
  })

  it('a failure loads as null and is not cached', async () => {
    const call = vi.fn(async () => {
      throw new Error('down')
    })
    const load = createOptionsLoader(hostWith(call))
    await expect(load('workflow')).resolves.toBeNull()
    await expect(load('workflow')).resolves.toBeNull()
    expect(call).toHaveBeenCalledTimes(2)
  })
})
