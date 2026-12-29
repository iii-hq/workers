import { expect, it } from 'vitest'
import {
  isPlace,
  ownSettings,
  remotePlaces,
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
  const leads = (address: string, of = tide) =>
    remotePlaces(`origin\t${address} (fetch)\n`).some((one) => isPlace(one, of))
  for (const address of [
    'git@github.com:Quay/Tide.git',
    'https://github.com/quay/tide',
    'https://mira@github.com/quay/tide.git/',
    'ssh://git@github.com:22/quay/tide.git',
    'ssh://git@ssh.github.com:443/quay/tide.git',
    // A name from somebody's SSH configuration.
    'git@github-work:quay/tide.git',
  ])
    expect([address, leads(address)]).toEqual([address, true])
  for (const address of [
    'git@lab.example:quay/tide.git',
    'git@github.com:quay/ferry.git',
    '/srv/git/tide.git',
    '',
  ])
    expect([address, leads(address)]).toEqual([address, false])
  const own = { host: 'git.example:8443', scope: 'team/apps/web' }
  expect(leads('https://git.example:8443/team/apps/web.git', own)).toBe(true)
  // The fork and what it was made from.
  expect(
    remotePlaces(
      'origin\tgit@github.com:mira/tide.git (fetch)\nupstream\thttps://github.com/quay/tide (fetch)\n',
    ).map(({ path }) => path),
  ).toEqual(['mira/tide', 'quay/tide'])
})
