/**
 * What the chat beside Activity is about, shared by the ask bar, the page's
 * Chat button and the composer chip (empresa §3.3). Module-level so the
 * registrations the console mounts elsewhere read the same state.
 *
 * The selection (a card, a row, a ticket) is pushed in by the page. The
 * effective context is: the pinned one, else the chosen one when the person
 * stopped following, else the selection. The conversation is always scope
 * `company` (D64): this only decides which ids go into the `iii-context` block.
 */

import { useSyncExternalStore } from 'react'
import type { Host } from '@iii-dev/console-ui'
import { type ChatContext, MACHINE_CONTEXT } from './company'

export const PAGE_REF = 'ext:control-plane'

export interface ChatState {
  selection: ChatContext
  /** Set when the person picked a target or cleared the chip: it stops following the selection. */
  chosen: ChatContext | null
  follow: boolean
  pinned: ChatContext | null
  /** The pane's company conversation, once the first message made it. */
  sessionId: string | null
  /** The chat is beside Activity (the Chat button reads pressed). */
  open: boolean
}

const INITIAL: ChatState = { selection: MACHINE_CONTEXT, chosen: null, follow: true, pinned: null, sessionId: null, open: false }

let state: ChatState = INITIAL
const listeners = new Set<() => void>()

function set(next: Partial<ChatState>) {
  const merged = { ...state, ...next }
  if (Object.keys(next).every((k) => (state as unknown as Record<string, unknown>)[k] === (merged as unknown as Record<string, unknown>)[k])) return
  state = merged
  for (const l of listeners) l()
}

export function getChatState(): ChatState {
  return state
}

export function subscribeChat(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useChatState(): ChatState {
  return useSyncExternalStore(subscribeChat, getChatState, getChatState)
}

/** The context the chat will talk about. */
export function effectiveContext(s: ChatState = state): ChatContext {
  if (s.pinned) return { ...s.pinned, pinned: true }
  if (s.follow) return s.selection
  return s.chosen ?? MACHINE_CONTEXT
}

/** The page tells what is selected; a pinned or chosen context stays. */
export function setSelection(selection: ChatContext) {
  const same = state.selection.kind === selection.kind && state.selection.activity_id === selection.activity_id && state.selection.project_id === selection.project_id && state.selection.label === selection.label
  if (!same) set({ selection })
}

/** A target picked in the chip's menu: the chip stops following. */
export function chooseContext(chosen: ChatContext) {
  set({ chosen, follow: false })
}

/** "Follow my selection" in the chip's menu. */
export function followSelection() {
  set({ follow: true, chosen: null, pinned: null })
}

/** The chip's ×: back to this machine. */
export function clearContext() {
  set({ chosen: MACHINE_CONTEXT, follow: false, pinned: null })
}

export function pinContext() {
  set({ pinned: effectiveContext(state) })
}

export function unpinContext() {
  set({ pinned: null })
}

export function setChatSession(sessionId: string | null) {
  set({ sessionId })
}

export function setChatOpen(open: boolean) {
  set({ open })
}

/** For tests. */
export function resetChat() {
  state = INITIAL
  for (const l of listeners) l()
}

/**
 * Shows a conversation beside Activity, once. `selectConversation` also asks the console to show
 * the chat (a panel of its own), so with `openScreen` available it must not run after it: that
 * opened the conversation twice. The `chat:<id>` screen shows that conversation by itself.
 */
export function showBeside(host: Pick<Host, 'panels' | 'chat'>, sessionId: string) {
  if (host.panels?.openScreen) host.panels.openScreen({ screen: `chat:${sessionId}`, relativeTo: PAGE_REF, reuseBeside: true })
  else host.chat?.selectConversation?.(sessionId)
  setChatOpen(true)
}
