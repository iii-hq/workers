import { expect, it } from 'vitest'
import { ownSettings, repositorySettings } from './repository-settings'

it('reads what it knows, and offers nothing on a harness without them', () => {
  const descriptions = { agent_writes: true }
  expect(repositorySettings(null)).toBeNull()
  expect(repositorySettings({ descriptions })).toBeNull()
  const read = (repositories: unknown) =>
    repositorySettings({ descriptions, repositories })
  expect(read({ merge_method: 'squash' })).toEqual({
    merge_method: 'squash',
    remove_agent_credits: true,
  })
  expect(
    read({ merge_method: 'octopus', remove_agent_credits: false }),
  ).toEqual({ merge_method: null, remove_agent_credits: false })
  expect(
    ownSettings({ repositories: { remove_agent_credits: false } }),
  ).toEqual({ remove_agent_credits: false })
  expect(ownSettings({ repositories: { merge_method: 'rebase' } })).toEqual({
    merge_method: 'rebase',
  })
  expect(ownSettings({})).toEqual({})
})
