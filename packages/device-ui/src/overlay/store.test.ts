import { beforeEach, describe, expect, it } from 'vitest'
import { belongsTo, forgetDriver, hideCard, overlayCards, setDriver, showCard, subscribeOverlay } from './store'

const PHONE = 'android/default/Pixel_7'
const IPHONE = 'ios-simulator/default/6F1D'

describe('whose preview it is', () => {
  beforeEach(() => {
    for (const key of [PHONE, IPHONE]) {
      forgetDriver(key)
      hideCard(key)
    }
  })

  it('shows a device in the chat of its agent and in the one that started it, and in no other', () => {
    setDriver(PHONE, ['helper', 'root'])
    expect(['helper', 'root', 'another'].map((chat) => belongsTo(PHONE, chat))).toEqual([true, true, false])
  })

  it('shows one that no agent drives everywhere, and all without an open chat', () => {
    expect(belongsTo(IPHONE, 'any')).toBe(true)
    setDriver(PHONE, ['one'])
    expect([null, undefined].map((chat) => belongsTo(PHONE, chat))).toEqual([true, true])
  })

  it('goes from one chat to the next, and stays when a person or a script does something', () => {
    setDriver(PHONE, ['one'])
    for (const nobody of [[], undefined, 'one', [1]]) setDriver(PHONE, nobody)
    expect(belongsTo(PHONE, 'two')).toBe(false)
    setDriver(PHONE, ['two'])
    expect([belongsTo(PHONE, 'one'), belongsTo(PHONE, 'two')]).toEqual([false, true])
  })

  it('is nobody\'s again after it stopped', () => {
    setDriver(PHONE, ['one'])
    forgetDriver(PHONE)
    expect(belongsTo(PHONE, 'two')).toBe(true)
  })

  it('tells whoever shows the cards when one changes hands', () => {
    showCard(PHONE)
    const before = overlayCards()
    let told = 0
    const stop = subscribeOverlay(() => {
      told += 1
    })
    setDriver(PHONE, ['one'])
    setDriver(PHONE, ['one'])
    stop()
    expect(told).toBe(1)
    expect(overlayCards()).not.toBe(before)
    expect(overlayCards()).toEqual(before)
  })
})
