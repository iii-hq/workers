import { describe, expect, it } from 'vitest'
import { idFrom, secretFor } from './names'

describe('idFrom', () => {
  it('makes an id the worker takes, and no second one of the same', () => {
    expect(idFrom('Mac mini', [])).toBe('mac-mini')
    expect(idFrom(' Büro: Mac! ', [])).toBe('b-ro-mac')
    expect(idFrom('Mac mini', ['mac-mini', 'mac-mini-2'])).toBe('mac-mini-3')
    expect(idFrom('音', [])).toBe('pool')
    expect(idFrom('x'.repeat(90), [])).toMatch(/^x{34}$/)
  })
})

describe('secretFor', () => {
  it('is a name the secrets worker takes', () => {
    expect(secretFor('mac-mini')).toBe('DEVICES_POOL_MAC_MINI')
  })
})
