// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { enginePrefix, scopedStorage } from '@/lib/engine-storage'
import {
  broadcastWords,
  isBroadcasting,
  isBroadcastUnsaved,
  loadBroadcastWords,
  saveBroadcastWords,
  setBroadcasting,
  subscribeBroadcast,
} from './store'

afterEach(() => {
  vi.restoreAllMocks()
  setBroadcasting(false)
  saveBroadcastWords('')
  localStorage.clear()
})

describe('broadcast mode’s store', () => {
  it('is the same on every engine, so a switch never turns it off', () => {
    setBroadcasting(true)
    saveBroadcastWords('Acme')
    const other = scopedStorage(localStorage, enginePrefix('work'))
    expect(other.getItem('iii-broadcast-mode')).toBe('on')
    expect(other.getItem('iii-broadcast-words')).toBe('Acme')
  })

  it('follows another tab', () => {
    const changed = vi.fn()
    const stop = subscribeBroadcast(changed)
    localStorage.setItem('iii-broadcast-mode', 'on')
    window.dispatchEvent(
      new StorageEvent('storage', { key: 'iii-broadcast-mode' }),
    )
    window.dispatchEvent(new StorageEvent('storage', { key: 'iii-theme' }))
    expect(changed).toHaveBeenCalledOnce()
    expect(isBroadcasting()).toBe(true)
    stop()
  })

  it('holds for this tab when the browser stores nothing', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked')
    })
    setBroadcasting(true)
    saveBroadcastWords('Acme')
    expect(isBroadcasting()).toBe(true)
    expect(loadBroadcastWords()).toBe('Acme')
    // And says that a reload forgets it, until something is stored again.
    expect(isBroadcastUnsaved()).toBe(true)
    vi.restoreAllMocks()
    setBroadcasting(true)
    saveBroadcastWords('Acme')
    expect(isBroadcastUnsaved()).toBe(false)
  })

  it('takes one word a line and leaves short ones out', () => {
    expect(broadcastWords(' Acme Ltd \n\nab\nBob\nBob\n田中')).toEqual([
      'Acme Ltd',
      'Bob',
      '田中',
    ])
  })
})
