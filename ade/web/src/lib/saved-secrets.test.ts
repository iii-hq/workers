import { beforeEach, expect, it, vi } from 'vitest'
import { savedSecrets } from './saved-secrets'

const call = vi.hoisted(() => vi.fn())
const registered = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('@/lib/function-presence', () => ({ functionRegistered: registered }))

const row = (name: string, more: object = {}) => ({
  name,
  ref: `secret://${name}`,
  store: 'vault',
  hint: 'made-up…hint',
  fingerprint: 'made-up-fingerprint',
  location: '/made-up/path/.env',
  description: 'made-up description',
  consumers: ['made-up-worker'],
  ...more,
})

beforeEach(() => {
  call.mockReset()
  registered.mockReset().mockResolvedValue(true)
})

it('takes the name and the place out of the list, and nothing else', async () => {
  call.mockResolvedValue({
    secrets: [
      row('ACME_TOKEN'),
      row('IN_ONE_PASSWORD', { backend: 'onepassword' }),
      row('ELSEWHERE', { backend: 'other-vault' }),
      row('FROM_ENV', { store: 'env' }),
    ],
  })
  expect(await savedSecrets()).toEqual([
    { name: 'ACME_TOKEN', from: 'Encrypted in iii', offered: false },
    { name: 'IN_ONE_PASSWORD', from: '1Password', offered: false },
    { name: 'ELSEWHERE', from: 'Kept by another worker', offered: false },
    { name: 'FROM_ENV', from: 'Environment variable', offered: false },
  ])
})

// Prevents: "You approve it" for one that has to be typed after all.
it('says which ones the card can hand out', async () => {
  call.mockResolvedValue({
    once_from: true,
    secrets: [
      row('ACME_TOKEN'),
      row('FROM_ENV', { store: 'env' }),
      row('NOT_SET', { store: 'env', location: null }),
    ],
  })
  const offered = (await savedSecrets()).map((it) => [it.name, it.offered])
  expect(offered).toEqual([
    ['ACME_TOKEN', true],
    ['FROM_ENV', true],
    ['NOT_SET', false],
  ])
})

it("leaves out a worker's own, and a name the reference can't hold as it is", async () => {
  call.mockResolvedValue({
    secrets: [
      row('OWN', { created_by: 'oauth' }),
      row('acme_token'),
      row('ACME-TOKEN'),
      row('ACME.TOKEN'),
      row('1ACME'),
      row('A'.repeat(33)),
      row('FITS (a secret kept'),
      row('A'.repeat(32)),
    ],
  })
  expect((await savedSecrets()).map(({ name }) => name)).toEqual([
    'A'.repeat(32),
  ])
})

it.each([
  ['vault', 'env'],
  ['env', 'vault'],
])('has a name of both stores once (%s, %s)', async (...stores) => {
  call.mockResolvedValue({
    secrets: stores.map((store) => row('ACME_TOKEN', { store })),
  })
  expect(await savedSecrets()).toEqual([
    { name: 'ACME_TOKEN', from: 'Encrypted in iii', offered: false },
  ])
})

it('is empty without a list, and says nothing of why', async () => {
  const said = ['error', 'warn', 'log', 'info', 'debug'].map((level) =>
    vi.spyOn(console, level as 'error').mockImplementation(() => {}),
  )
  for (const answer of [null, 'made-up…hint', {}, { secrets: [null, 'x'] }]) {
    call.mockResolvedValueOnce(answer)
    expect(await savedSecrets()).toEqual([])
  }
  call.mockRejectedValueOnce(new Error('made-up…hint'))
  expect(await savedSecrets()).toEqual([])
  for (const spy of said) expect(spy).not.toHaveBeenCalled()
  // Where the worker isn't there, it isn't called either.
  call.mockClear()
  registered.mockResolvedValue(false)
  expect(await savedSecrets()).toEqual([])
  expect(call).not.toHaveBeenCalled()
})
