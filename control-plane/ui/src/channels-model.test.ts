import { describe, expect, it } from 'vitest'
import { activeKeys, ageWords, browserName, chatPanelState, gatesOf, keyAction, keyLine, sendsTo, volumeLine } from './channels-model'
import type { ChannelRow } from './types'

const row = (over: Partial<ChannelRow>): ChannelRow => ({ channel: 'slack', label: 'Slack', found: true, enabled: true, kinds: ['approval'], sends_to: { label: 'me' }, ...over })

describe('ages and keys', () => {
  it('words an age', () => {
    expect(ageWords(30_000)).toBe('1 min')
    expect(ageWords(5 * 3_600_000)).toBe('5 h')
    expect(ageWords(3 * 86_400_000)).toBe('3 d')
  })

  it('leaves out what a key does not have', () => {
    const now = 10 * 86_400_000
    expect(keyLine({ id: 'k', label: 'B', created_at: now - 2 * 86_400_000, blocked_at: null, last_chat_at: now - 120_000 }, '0123 4567 89ab cdef', now)).toBe('Key 0123 4567 89ab cdef · allowed 2 d ago · last chat 2 min ago')
    expect(keyLine({ id: 'k', label: 'B', created_at: null, blocked_at: null }, '', now)).toBe('')
    expect(activeKeys([{ id: 'a', label: 'a', created_at: 1, blocked_at: null }, { id: 'b', label: 'b', created_at: 1, blocked_at: 5 }]).map((k) => k.id)).toEqual(['a'])
  })

  it('lets a blocked browser back in, and says what it gets', () => {
    expect(keyAction({ label: 'Chrome on Linux', blocked_at: 5 })).toEqual({
      label: 'Allow',
      title: 'Allow Chrome on Linux?',
      description: 'It can chat with this machine and read the names of your work again, with the same key.',
      blocked: false,
    })
  })

  it('calls blocking by one word, and says everything it closes', () => {
    expect(keyAction({ label: 'Chrome on Linux', blocked_at: null })).toEqual({
      label: 'Block',
      title: 'Block Chrome on Linux?',
      description: 'It can no longer chat with this machine or read the names of your work. You can allow it again here.',
      blocked: true,
    })
  })

  it('tells a browser from another of the same name, in the question too (D-114)', () => {
    const now = 10 * 86_400_000
    const key = (id: string, ago: number, over = {}) => ({ id, label: 'Chrome on Linux', created_at: now - ago * 60_000, blocked_at: null, fingerprint: `${id}123456789abcdef`, ...over })
    const [a, b, late] = [key('0', 31), key('1', 180), key('2', 180)]
    expect(browserName(a, [a, key('3', 5, { label: 'Safari on iPhone' })], now)).toBe('Chrome on Linux')
    expect(keyAction(a, browserName(a, [a, b], now)).title).toBe('Block Chrome on Linux, allowed 31 min ago?')
    // Both of the same time: the key, as its row shows it.
    expect(browserName(b, [a, b, late], now)).toBe('Chrome on Linux, key 1123 4567 89ab cdef')
    const blocked = key('4', 200, { blocked_at: now - 2 * 86_400_000 })
    expect(keyAction(blocked, browserName(blocked, [a, blocked], now)).title).toBe('Allow Chrome on Linux, blocked 2 d ago?')
  })

  it('turns the chat on and off by its own switch', () => {
    // Its own switch: Accept work does not hold it.
    expect(chatPanelState({ chat: true })).toBe('on')
    expect(chatPanelState({ chat: false })).toBe('off')
    expect(chatPanelState({})).toBe('off')
  })
})

describe('rows and gates', () => {
  it('words who an item goes to', () => {
    expect(sendsTo(row({ sends_to: { label: '#alerts' } }))).toBe('#alerts')
    expect(sendsTo(row({ sends_to: null, account: 'Workspace name' }))).toBe('Its configured channel in Workspace name')
    expect(sendsTo(row({ channel: 'telegram', sends_to: null }))).toBe('Not connected yet')
    expect(sendsTo(row({ channel: 'telegram', sends_to: { since: 1 } }))).toBe('the chat that connected it')
  })

  it('gives each channel one gate, closed when the window is', () => {
    const known = [{ id: 'slack', label: 'Slack' }, { id: 'whatsapp', label: 'WhatsApp' }, { id: 'email', label: 'Email' }, { id: 'telegram', label: 'Telegram' }]
    const gates = gatesOf([row({}), row({ channel: 'whatsapp', window: { open: false } }), row({ channel: 'email', enabled: false })], known)
    expect(gates.map((g) => g.word)).toEqual(['on', 'window closed', 'off', 'not installed'])
    expect(gates.map((g) => g.on)).toEqual([true, false, false, false])
  })

  it('names the volume only when it is high', () => {
    expect(volumeLine(3)).toBeNull()
    expect(volumeLine(40)).toBe('On · 40 sent today · one message per item')
  })
})
