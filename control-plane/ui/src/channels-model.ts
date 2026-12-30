/** Pure rules of the Channels and Chat from iii cloud panels (empresa.md §4). */

import { channelState, channelWord, type ChannelState, fingerprintText, NAMELESS } from './company'
import type { ChangeRequest, ChannelRow, ChatKey, Federation } from './types'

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

/** What tells each channel where to send. */
export const OPEN_WORD: Record<string, string> = {
  slack: "Its worker's settings say which channel",
  telegram: "Open iii's bot in Telegram",
  whatsapp: "Open iii's number in WhatsApp",
  email: "Its worker's settings say which address",
}

export const OPEN_BUTTON: Record<string, string> = {
  slack: 'Open settings',
  telegram: 'Open Telegram',
  whatsapp: 'Open WhatsApp',
  email: 'Open settings',
}

export function sendsTo(row: ChannelRow | undefined): string {
  const who = row?.sends_to?.label
  if (who) return who
  if (row?.sends_to) return NAMELESS
  if (row?.awaits_connect) return 'Disconnected'
  if (row?.channel === 'slack') return row.account ? `Its configured channel in ${row.account}` : 'Its configured channel'
  return 'Not connected yet'
}

/** What the row says when the channel failed: the refusal's reason, or the plain line. */
export function errorLine(row: ChannelRow | undefined, label: string): string {
  const state = row?.last_delivery?.state
  return state === 'failed' ? `${label} refused the last message.` : `${label} has a problem. Open its settings.`
}

export const VOLUME_NOTE = {
  title: 'Each item is its own message',
  detail: 'It carries its own buttons. Turning a kind off is how to send less.',
}

export function volumeLine(sentToday: number | null | undefined): string | null {
  return sentToday && sentToday > 20 ? `On · ${sentToday} sent today · one message per item` : null
}

/** How each channel is answered (§4.3); only where it sends, by whoever is there. */
export const ZONE: Record<string, string> = {
  slack: 'Approve and Deny buttons. In a channel, anyone there can press them.',
  telegram: 'Buttons for approvals and choices. A reply answers a question. In a group, anyone there can.',
  whatsapp: 'WhatsApp lets iii write first only within 24 hours of the last message from there. Any message to the number opens it again.',
  email: 'No buttons: a reply from that address answers.',
}

/** How many who asked to receive show at once: anybody who finds the bot can ask. */
export const ASKS_SHOWN = 3

/** Who asked to receive what a channel sends: those the person has not answered, and those refused. */
export function asksOf(row: ChannelRow | undefined): { waiting: ChangeRequest[]; refused: ChangeRequest[] } {
  const all = row?.change_requests ?? []
  return { waiting: all.filter((r) => r.state === 'waiting'), refused: all.filter((r) => r.state !== 'waiting') }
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

/** "allowed 31 min ago": how a browser came to be as it is. */
const sinceOf = (key: ChatKey, now: number): string => (key.blocked_at ? `blocked ${ageWords(now - key.blocked_at)} ago` : key.created_at ? `allowed ${ageWords(now - key.created_at)} ago` : '')

/** A browser's name, with what tells it from another one of the same name: since when, or its key when they are of the same time. */
export function browserName(key: ChatKey, keys: readonly ChatKey[], now: number): string {
  const twins = keys.filter((k) => k.id !== key.id && k.label === key.label)
  if (twins.length === 0) return key.label
  const since = sinceOf(key, now)
  const which = key.fingerprint && (!since || twins.some((k) => sinceOf(k, now) === since)) ? `key ${fingerprintText(key.fingerprint)}` : since
  return which ? `${key.label}, ${which}` : key.label
}

/** "Key xxxx xxxx xxxx xxxx · allowed n d ago · last chat n min ago", leaving out what is absent. */
export function keyLine(key: ChatKey, fingerprint: string, now: number): string {
  const parts: string[] = []
  if (fingerprint) parts.push(`Key ${fingerprint}`)
  const since = sinceOf(key, now)
  if (since) parts.push(since)
  if (key.last_chat_at) parts.push(`last chat ${ageWords(now - key.last_chat_at)} ago`)
  return parts.join(' · ')
}

/** What the person can do about a browser: block it, or allow it again. The question says all that changes. */
export function keyAction(key: Pick<ChatKey, 'label' | 'blocked_at'>, name = key.label): { label: string; title: string; description: string; blocked: boolean } {
  if (key.blocked_at)
    return { label: 'Allow', title: `Allow ${name}?`, description: 'It can chat with this machine and read the names of your work again, with the same key.', blocked: false }
  return { label: 'Block', title: `Block ${name}?`, description: 'It can no longer chat with this machine or read the names of your work. You can allow it again here.', blocked: true }
}

export type ChatPanelState = 'off' | 'on'

/** The chat has its own switch, whatever Accept work says. */
export function chatPanelState(f: Pick<Federation, 'chat'>): ChatPanelState {
  return f.chat ? 'on' : 'off'
}

export const CHAT_FOOT =
  "Each browser has its own key. Messages are sealed for this machine's key, so iii cloud passes them on without reading them."

export { channelWord }
