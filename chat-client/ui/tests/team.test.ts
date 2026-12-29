import { expect, test } from 'vitest'
import { addressForAccount, type TeamList } from '../src/team'

const member = (name: string, provider: string, ends: (string | null)[], active = true) => ({
  name,
  display_name: name,
  admin: false,
  active,
  provider,
  machines: ends.map((expires_at) => ({ expires_at })),
})

test('only who is here with nothing but an account gets the address for another machine', () => {
  const soon = '2027-01-01T00:00:00Z'
  const team: TeamList = {
    host: 'clara',
    url: 'wss://team.example.com',
    invites: [],
    members: [
      member('ana', 'invite', [null]),
      member('bia', 'iii-cloud', [soon, soon]),
      // One of the machines came with an invite: identity makes another.
      member('caio', 'iii-cloud', [soon, null]),
      member('dani', 'iii-cloud', [soon], false),
    ],
  }
  const of = (name?: string) => addressForAccount(team, name)
  expect(of('bia')).toBe('wss://team.example.com')
  for (const name of ['ana', 'caio', 'dani', 'clara', undefined]) expect(of(name)).toBeNull()
})
