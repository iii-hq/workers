/** Pure rules of the Channels and Chat from iii cloud panels (empresa.md §4). */

import { channelState, channelWord, type ChannelState } from './company'
import type { ChannelRow, ChatKey, Federation } from './types'

const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR

/** "n min", "n h" or "n d", for how long ago something was. */
export function ageWords(ms: number): string {
  const span = Math.max(0, ms)
  if (span < HOUR) return `${Math.max(1, Math.round(span / MIN))} min`
  if (span < DAY) return `${Math.round(span / HOUR)} h`
  return `${Math.round(span / DAY)} d`
}

function ms(value: number | string | null | undefined): number | null {
  if (value == null) return null
  if (typeof value === 'number') return value
  const parsed = Date.parse(value)
  return Number.isNaN(parsed) ? null : parsed
}

/** Whole minutes a pairing code still works, at least 1. */
export function minutesLeft(expiresAt: number | string | null | undefined, now: number): number {
  const at = ms(expiresAt)
  return at == null ? 10 : Math.max(1, Math.ceil((at - now) / MIN))
}

export function codeLine(expiresAt: number | string | null | undefined, now: number): string {
  const n = minutesLeft(expiresAt, now)
  return `It works once, for ${n} ${n === 1 ? 'minute' : 'minutes'}.`
}

export function codeExpired(expiresAt: number | string | null | undefined, now: number): boolean {
  const at = ms(expiresAt)
  return at != null && at <= now
}

/** Where each channel asks the person to send the code. */
export const OPEN_WORD: Record<string, string> = {
  slack: "Open iii's app in Slack",
  telegram: "Open iii's bot in Telegram",
  whatsapp: "Open iii's number in WhatsApp",
  email: "Send it to iii's address",
}

export const OPEN_BUTTON: Record<string, string> = {
  slack: 'Open Slack',
  telegram: 'Open Telegram',
  whatsapp: 'Open WhatsApp',
  email: 'Write the email',
}

export function sendsTo(row: ChannelRow | undefined): string {
  const who = row?.paired?.label
  if (row?.channel === 'slack') return `You, by direct message${row.account ? ` in ${row.account}` : ''}`
  if (row?.channel === 'email') return who ?? 'Your address'
  return who ? `You · ${who}` : 'You'
}

export function onlyOwnerLine(label: string): string {
  return `Only this ${label} account can approve or answer. Anyone else gets “Only the owner of this machine can answer.”`
}

export function emailOnlyLine(): string {
  return 'Only replies from this address count. Anyone else gets “Only the owner of this machine can answer.”'
}

/** What the row says when the channel failed: the refusal's reason, or the plain line. */
export function errorLine(row: ChannelRow | undefined, label: string): string {
  const state = row?.last_delivery?.state
  return state === 'failed' ? `${label} refused the last message.` : `${label} has a problem. Open its settings.`
}

export const VOLUME_NOTE = {
  title: 'Each item is its own message',
  detail: 'Each item is its own message, so each has its own buttons. Turning a kind off is how to send less.',
}

export function volumeLine(sentToday: number | null | undefined): string | null {
  return sentToday && sentToday > 20 ? `On · ${sentToday} sent today · one message per item` : null
}

/** How each channel is reached and answered (§4.3). */
export const ZONE: Record<string, { to: string; how: string }> = {
  slack: { to: 'Direct message to you', how: 'Approve and Deny buttons. Only you can press them.' },
  telegram: { to: "iii's bot · linked to you", how: 'Buttons for approvals and choices. A reply answers a question.' },
  whatsapp: {
    to: "iii's number · linked to you",
    how: 'WhatsApp lets iii write first only within 24 hours of your last message. Send the bot any message to open it again.',
  },
  email: { to: 'Your address', how: 'No buttons: you answer by replying.' },
}

export interface Gate {
  channel: string
  label: string
  state: ChannelState
  /** on, off, or why it cannot carry anything now. */
  word: string
  on: boolean
}

/** One gate per channel for the boundary, with its switch's word. */
export function gatesOf(rows: readonly ChannelRow[], known: readonly { id: string; label: string }[]): Gate[] {
  return known.map(({ id, label }) => {
    const row = rows.find((r) => r.channel === id)
    const state = channelState(row)
    const closed = row?.window && !row.window.open
    const on = state === 'on' && !closed
    const word = closed ? 'window closed' : state === 'on' ? 'on' : state === 'off' ? 'off' : state === 'disconnected' ? 'disconnected' : state === 'not_installed' ? 'not installed' : 'not linked'
    return { channel: id, label, state, word, on }
  })
}

// --- Chat from iii cloud ------------------------------------------------------------------

export function activeKeys(keys: readonly ChatKey[] | undefined): ChatKey[] {
  return (keys ?? []).filter((k) => !k.blocked_at)
}

/** "Key xxxx xxxx xxxx xxxx · allowed n d ago · last chat n min ago", leaving out what is absent. */
export function keyLine(key: ChatKey, fingerprint: string, now: number): string {
  const parts: string[] = []
  if (fingerprint) parts.push(`Key ${fingerprint}`)
  if (key.blocked_at) parts.push(`blocked ${ageWords(now - key.blocked_at)} ago`)
  else if (key.created_at) parts.push(`allowed ${ageWords(now - key.created_at)} ago`)
  if (key.last_chat_at) parts.push(`last chat ${ageWords(now - key.last_chat_at)} ago`)
  return parts.join(' · ')
}

export type ChatPanelState = 'blocked_by_accept' | 'off' | 'on'

/** The switch needs Accept work with Agent sessions (D69). */
export function chatPanelState(f: Pick<Federation, 'chat' | 'accept_work'>): ChatPanelState {
  if (!(f.accept_work.enabled && f.accept_work.kinds.includes('agent.session'))) return 'blocked_by_accept'
  return f.chat ? 'on' : 'off'
}

export const CHAT_FOOT =
  "Each browser has its own key. Messages are sealed for this machine's key, so iii cloud passes them on without reading them. Needs Accept work on."

export { channelWord }
