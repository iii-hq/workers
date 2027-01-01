// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { editedEngine, engineEdit, keepsToken } from './edit-engine'
import { type SavedEngine, serverOf } from './engines'

const engine: SavedEngine = {
  id: 'engine-a',
  name: 'Studio',
  url: 'ws://10.0.0.2:49134',
  token: 's3cret',
  namespace: 'acme',
  icon: 'laptop',
  pinned: true,
  addedAt: 1,
}
const change = (patch: Partial<ReturnType<typeof engineEdit>>, from = engine) =>
  editedEngine(from, { ...engineEdit(from), ...patch }, [from])

describe('editing an engine', () => {
  it('never puts the saved token in the form', () => {
    expect(JSON.stringify(engineEdit(engine))).not.toContain('s3cret')
    const inAddress = { ...engine, token: undefined }
    inAddress.url = 'ws://10.0.0.2:49134/?token=s3cret&tenant=a'
    const form = engineEdit(inAddress)
    expect(form.address).toBe('ws://10.0.0.2:49134/?tenant=a')
    // Saved again, it moves into its own field.
    expect(change({}, inAddress)).toMatchObject({
      url: 'ws://10.0.0.2:49134/?tenant=a',
      token: 's3cret',
    })
  })

  it('keeps everything that was not edited', () => {
    expect(change({})).toEqual(engine)
    // The same address, written another way.
    expect(change({ address: ' http://10.0.0.2:49134/ ' })).toEqual(engine)
  })

  it('keeps trust and its own name only for exactly the same address', () => {
    const trusted: SavedEngine = {
      ...engine,
      url: 'ws://10.0.0.2:49134/alice?tenant=a',
      trusted: true,
      given: 'Workshop',
    }
    const same = { trusted: true, given: 'Workshop' }
    expect(change({ namespace: 'other' }, trusted)).toMatchObject(same)
    // A token isn't part of it, and neither is how the address is written.
    const again = 'ws://10.0.0.2:49134/alice?tenant=a&token=new'
    expect(change({ address: again }, trusted)).toMatchObject(same)
    for (const address of [
      'ws://10.0.0.2:49134/bob?tenant=a',
      'ws://10.0.0.2:49134/alice?tenant=b',
      'ws://10.0.0.2:49134/alice',
      'ws://10.0.0.2:49134',
      'ws://10.0.0.9:49134/alice?tenant=a',
    ]) {
      const next = change({ address }, trusted)
      expect(next).toMatchObject({ url: expect.stringContaining('10.0.0.') })
      expect(next).not.toHaveProperty('trusted')
      expect(next).not.toHaveProperty('given')
    }
  })

  it.each([
    ['another host', 'ws://10.0.0.9:49134'],
    ['another port', 'ws://10.0.0.2:49135'],
    ['another scheme', 'wss://10.0.0.2:49134'],
    ['a longer host', 'ws://10.0.0.2.example.com:49134'],
    ['another path on the same host', 'ws://10.0.0.2:49134/bob'],
  ])('leaves the token behind for %s', (_what, address) => {
    const next = change({ address })
    expect(keepsToken(engine, address)).toBe(false)
    expect(next).toMatchObject({ url: address })
    expect(next).not.toHaveProperty('token')
    // The rest goes along.
    expect(next).toMatchObject({
      id: 'engine-a',
      name: 'Studio',
      icon: 'laptop',
      namespace: 'acme',
      pinned: true,
    })
    expect(change({ address, token: ' new ' })).toMatchObject({ token: 'new' })
  })

  it('leaves a token from the old address behind as well', () => {
    const inAddress = { ...engine, url: `${engine.url}/?token=old` }
    delete inAddress.token
    const next = change({ address: 'ws://10.0.0.9:49134' }, inAddress)
    expect(JSON.stringify(next)).not.toContain('old')
  })

  it('takes a token out of a pasted address, replaces one and removes one', () => {
    expect(change({ address: 'ws://10.0.0.9:1?token=pasted' })).toMatchObject({
      url: 'ws://10.0.0.9:1',
      token: 'pasted',
    })
    expect(change({ token: 'other' })).toMatchObject({ token: 'other' })
    expect(change({ dropToken: true })).not.toHaveProperty('token')
    expect(change({ namespace: ' ' })).not.toHaveProperty('namespace')
  })

  it('lets a name made from the address follow it', () => {
    const unnamed = { ...engine, name: '10.0.0.2' }
    expect(change({ address: 'ws://10.0.0.9:1' }, unnamed)).toMatchObject({
      name: '10.0.0.9',
    })
  })

  it('refuses what adding would refuse', () => {
    expect(change({ address: 'ftp://10.0.0.2' })).toMatch(/ws:\/\//)
    expect(
      editedEngine(engine, { ...engineEdit(engine), address: '10.0.0.3' }, [
        engine,
        { ...engine, id: 'engine-b', url: 'ws://10.0.0.3:49134/?token=x' },
      ]),
    ).toBe('This engine is already in the list as Studio.')
  })

  it('reads the server of an address', () => {
    expect(serverOf('10.0.0.2')).toBe('ws://10.0.0.2:49134')
    expect(serverOf('https://acme.iii.cloud/_iii/ws')).toBe(
      'wss://acme.iii.cloud',
    )
    expect(serverOf('')).toBeNull()
  })
})
