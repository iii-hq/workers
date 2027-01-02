// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  resetWindowIdentityForTest,
  WindowIdentity,
  windowIdentity,
} from '@/lib/window-id'

beforeEach(() => sessionStorage.clear())
afterEach(() => {
  resetWindowIdentityForTest()
  Reflect.deleteProperty(document, 'wasDiscarded')
})

describe('the id of a window', () => {
  it('stays the same over a reload, by the events of the page', () => {
    const before = windowIdentity().id
    expect(windowIdentity().id).toBe(before)
    window.dispatchEvent(new Event('pagehide'))
    resetWindowIdentityForTest()
    expect(windowIdentity().id).toBe(before)
    // Loaded again, it is in use: a copy made now is another window.
    expect(new WindowIdentity().id).not.toBe(before)
  })

  it('is in use again when the browser brings the page back as it was', () => {
    const { id } = windowIdentity()
    window.dispatchEvent(new Event('pagehide'))
    window.dispatchEvent(
      Object.assign(new Event('pageshow'), { persisted: true }),
    )
    expect(new WindowIdentity().id).not.toBe(id)
  })

  it('is new in a duplicate of a window that is still open', () => {
    const original = new WindowIdentity()
    expect(new WindowIdentity().id).not.toBe(original.id)
  })

  it('stays the same when the browser dropped the sleeping tab', () => {
    const before = new WindowIdentity()
    Object.defineProperty(document, 'wasDiscarded', {
      configurable: true,
      value: true,
    })
    expect(new WindowIdentity().id).toBe(before.id)
  })

  it('is taken over from the entry it had together with the layout', () => {
    sessionStorage.setItem(
      'iii-workspace-window',
      JSON.stringify({ windowId: 'window-7', left: true, layout: {} }),
    )
    expect(new WindowIdentity().id).toBe('window-7')
  })
})
