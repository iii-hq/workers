import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '../src/api'
import { awayWords, canWriteIn, waitingIn } from '../src/away'

describe('without a connection', () => {
  it('says how many wait, and that they go by themselves', () => {
    expect(awayWords(0, null)).toEqual({
      headline: 'No connection.',
      detail: 'What you write waits here, and goes by itself.',
    })
    expect(awayWords(1, null).detail).toBe('1 waits here, and goes by itself.')
    expect(awayWords(2, null).detail).toBe('2 wait here, and go by themselves.')
  })

  it('names the machine when it is that one the page does not reach', () => {
    expect(awayWords(0, 'Ana’s MacBook').headline).toBe('No connection to Ana’s MacBook.')
    expect(awayWords(0, '').headline).toBe('No connection to your machine.')
  })

  it('counts what waits, not what was refused or is already there', () => {
    const all = [
      { mine: true, sending: 'waiting' },
      { mine: true, sending: 'failed' },
      { mine: true, sending: null },
      { mine: false, sending: null },
    ] as Message[]
    expect(waitingIn(all)).toBe(1)
  })

  it('is told over the field only where there is one', () => {
    const c = { member: true, archived: false, blocked: null } as Conversation
    expect(canWriteIn(c)).toBe(true)
    expect(canWriteIn({ ...c, member: false })).toBe(false)
    expect(canWriteIn({ ...c, archived: true })).toBe(false)
    expect(canWriteIn({ ...c, blocked: 'its keys changed' })).toBe(false)
  })
})
