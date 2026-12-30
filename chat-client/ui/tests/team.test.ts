import { expect, test } from 'vitest'
import { addressForAccount, askedToJoin, forAnybody, hostOf, type TeamList, teamLink } from '../src/team'

test('only a link for anybody asks for a name', () => {
  for (const link of ['https://t.example/#idl_1', 'wss://t#idl_1', 'http://localhost:3113/#/x?context=%23idl_1'])
    expect(forAnybody(link)).toBe(true)
  for (const other of ['wss://t#idi_1', 'wss://t.example/idl_1', '']) expect(forAnybody(other)).toBe(false)
})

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

test('the team link is for a team that takes accounts, and says nothing but its address', () => {
  const url = 'wss://team.example.com/_iii/ws'
  const invited = { host: 'clara', url, invites: [], members: [member('ana', 'invite', [null])] }
  expect(teamLink(null)).toBeNull()
  expect(teamLink(invited)).toBeNull()
  expect(teamLink({ ...invited, accounts: 'iii-cloud', url: null })).toBeNull()
  const link = teamLink({ ...invited, accounts: 'iii-cloud' })
  expect(link).toMatch(/^http:\/\/localhost:3113\/#\/worker\/chat-client\/chat-client\?context=/)
  // An identity of before does not say it: somebody who came with an account does.
  expect(teamLink({ ...invited, members: [member('bia', 'iii-cloud', ['2027-01-01T00:00:00Z'])] })).toBe(link)
  // As the ADE reads it.
  const context = new URLSearchParams(link?.split('?')[1]).get('context')
  expect(askedToJoin(JSON.parse(context ?? ''))).toBe(url)
})

test('a link asks for a plain address, and its server is named as it is', () => {
  for (const join of ['wss://team.example.com#idi_1', 'https://team.example.com', 'wss://', 'wss://a b', 'ws://[', 7])
    expect(askedToJoin({ join })).toBeNull()
  for (const context of [null, undefined, 'x', {}, { conversation: 'c' }]) expect(askedToJoin(context)).toBeNull()
  expect(hostOf('wss://team.example.com@evil.example/_iii/ws')).toBe('evil.example')
  expect(hostOf('wss://Team.example.com:443/_iii/ws')).toBe('team.example.com')
  expect(hostOf('ws://10.0.0.7:49200')).toBe('10.0.0.7:49200')
})
