import { describe, expect, it } from 'vitest'
import { checkStand } from '../findings'
import { boards } from '../fixtures'
import type { CloudDeployment, Status } from '../types'

describe('checkStand: the check of what the environment serves', () => {
  const s = boards['deploy-passed'].status as Status
  const c = s.check as NonNullable<Status['check']>
  const envId = c.environment_id as string
  const live = { sha: c.commit, number: 6 }
  const sent = (over: Partial<CloudDeployment>) =>
    ({ id: 'd7', number: 7, status: 'failed', current: false, commit: { sha: c.commit }, ...over }) as CloudDeployment

  it('is live, on every screen that asks', () => {
    expect(checkStand(s, envId, live)).toBe('live')
    expect(checkStand(s, envId, live, [])).toBe('live')
    expect(checkStand(s, envId, null)).toBe('passed')
  })

  it('is not live when the check read another compose file than the one the environment follows', () => {
    const other = { ...s, check: { ...c, manifest: 'other/worker-compose.yaml' } } as Status
    expect(checkStand(other, envId, live)).toBe('passed')
  })

  it('is not live when the same commit was sent again and did not go up', () => {
    expect(checkStand(s, envId, live, [sent({})])).toBe('passed')
    expect(checkStand(s, envId, live, [sent({ status: 'canceled' })])).toBe('passed')
    // An older one, or another commit's, says nothing of this one.
    expect(checkStand(s, envId, live, [sent({ number: 5 })])).toBe('live')
    expect(checkStand(s, envId, live, [sent({ commit: { sha: 'f'.repeat(40) } })])).toBe('live')
  })
})
