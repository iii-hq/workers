import { expect, it } from 'vitest'
import {
  isPlace,
  ownSettings,
  remotePlace,
  repositorySettings,
} from './repository-settings'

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

it('knows the place a remote leads to, however it is written', () => {
  const tide = { host: 'github.com', scope: 'Quay/Tide' }
  const leads = (host: string, repository: string, of = tide) =>
    isPlace(remotePlace({ host, repository }), of)
  expect(leads('github.com', 'quay/TIDE')).toBe(true)
  // The other door GitHub has for SSH.
  expect(leads('ssh.github.com', 'quay/tide')).toBe(true)
  // A name from somebody's SSH configuration.
  expect(leads('github-work', 'quay/tide')).toBe(true)
  expect(leads('lab.example', 'quay/tide')).toBe(false)
  expect(leads('github.com', 'quay/ferry')).toBe(false)
  const own = { host: 'git.example:8443', scope: 'team/apps/web' }
  expect(leads('git.example', 'team/apps/web', own)).toBe(true)
})
