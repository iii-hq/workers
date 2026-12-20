import { describe, expect, it } from 'vitest'
import { activeKeys, ageWords, chatPanelState, gatesOf, keyLine, sendsTo, volumeLine } from './channels-model'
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

  it('needs Accept work with Agent sessions before the switch works', () => {
    expect(chatPanelState({ chat: true, accept_work: { enabled: false, kinds: ['agent.session'] } })).toBe('blocked_by_accept')
    expect(chatPanelState({ chat: false, accept_work: { enabled: true, kinds: ['workflow.run'] } })).toBe('blocked_by_accept')
    expect(chatPanelState({ chat: false, accept_work: { enabled: true, kinds: ['agent.session'] } })).toBe('off')
    expect(chatPanelState({ chat: true, accept_work: { enabled: true, kinds: ['agent.session'] } })).toBe('on')
    expect(chatPanelState({ accept_work: { enabled: true, kinds: ['agent.session'] } })).toBe('off')
  })
})

describe('rows and gates', () => {
  it('words who an item goes to', () => {
    expect(sendsTo(row({ sends_to: { label: '#alerts' } }))).toBe('#alerts')
    expect(sendsTo(row({ sends_to: null, account: 'Workspace name' }))).toBe('Its configured channel in Workspace name')
    expect(sendsTo(row({ channel: 'telegram', sends_to: null }))).toBe('Not connected yet')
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
