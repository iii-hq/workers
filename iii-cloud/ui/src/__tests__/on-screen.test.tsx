import { afterEach, describe, expect, it, vi } from 'vitest'
import { base } from '../fixtures/base'
import { onScreen, placeOf, stayOn } from '../onScreen'
import { fakeHost } from './host'

afterEach(() => sessionStorage.clear())

/** As the console hands it over: frozen, with what it calls. */
const console_ = () => {
  const { host, called } = fakeHost(base)
  return { host: Object.freeze({ ...host, iii: Object.freeze({ ...host.iii }) }), called }
}

describe('where this screen is goes with what it asks', () => {
  it('nothing before a project was opened here; then its environment, to this worker only', async () => {
    const { host, called } = console_()
    const own = onScreen(host)
    await own.iii.call('iii-cloud::status', { refresh: true }, { timeoutMs: 5 })
    stayOn(own, 'e-shop')
    await own.iii.call('iii-cloud::status', { refresh: true }, { timeoutMs: 5 })
    await own.iii.call('iii-cloud::status')
    await own.iii.call('harness::status', { session_id: 's' }).catch(() => undefined)
    expect(called.mock.calls).toEqual([
      ['iii-cloud::status', { refresh: true }, { timeoutMs: 5 }],
      ['iii-cloud::status', { refresh: true, _screen: 'e-shop' }, { timeoutMs: 5 }],
      ['iii-cloud::status', { _screen: 'e-shop' }, undefined],
      ['harness::status', { session_id: 's' }, undefined],
    ])
  })

  it('a reload of the tab is where it was, another tab is not', () => {
    const own = onScreen(console_().host)
    stayOn(own, 'e-shop')
    expect(placeOf(onScreen(console_().host))).toBe('e-shop')
    sessionStorage.clear()
    expect(placeOf(onScreen(console_().host))).toBe('')
  })

  it('a browser that keeps nothing still has it for this page', () => {
    const refuses = () => {
      throw new Error('denied')
    }
    const spies = (['getItem', 'setItem', 'removeItem'] as const).map((k) =>
      vi.spyOn(Storage.prototype, k).mockImplementation(refuses),
    )
    const own = onScreen(console_().host)
    stayOn(own, 'e-shop')
    expect(placeOf(own)).toBe('e-shop')
    for (const s of spies) s.mockRestore()
  })
})
