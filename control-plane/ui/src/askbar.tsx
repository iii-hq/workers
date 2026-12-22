/**
 * The ask bar and the way into the chat (empresa §3.1, board C4).
 *
 * - `<AskBar host projects narrow? disabled? />`: docks at the foot of every Activity tab. Enter sends:
 *   the first message calls `chat::open {scope: company}` and opens the chat beside Activity; later
 *   messages go to that conversation with `host.chat.compose`. The context chip only sets the focus,
 *   by writing ids into an `iii-context` block (D64).
 * - `useActivityChat(host)` → `{ask, open, close, isOpen, sessionId, available}` for the PageHeader
 *   Chat button (`aria-pressed={isOpen}`) and the rows' "Ask about this".
 * - `ContextChip` and `ContextMenu` are shared with the composer control in `chat-slots.tsx`.
 * - `activityCommands(...)` returns the palette rows; `focusAskBar()` is ⌘J.
 * - `openConversationOf(host, sessionId)` is the detail's "Open chat" (the agent's own conversation).
 */

import {
  Button,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  type Host,
  Input,
  Kbd,
  type PageCommand,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Bot, ChevronDown, Clock, Folder, Laptop, Pin, PinOff, Send, Ticket, X } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { openChat } from './api-company'
import {
  type ChatState,
  chooseContext,
  clearContext,
  effectiveContext,
  PAGE_REF,
  showBeside,
  followSelection,
  getChatState,
  pinContext,
  setChatOpen,
  setChatSession,
  unpinContext,
  useChatState,
} from './chat-context'
import { askPlaceholder, type ChatContext, contextBlock, MACHINE_CONTEXT } from './company'
import { IconButton } from './held'
import type { ProjectRow } from './types'

export { PAGE_REF }

// --- the way into the chat -------------------------------------------------------------

/** Whether this console can show a chat beside the page at all. */
export function chatAvailable(host: Host): boolean {
  return Boolean(host.panels?.openScreen || host.chat?.compose || host.chat?.openConversation)
}

/** The agent's own conversation (not a new chat): the detail's "Open chat". */
export function openConversationOf(host: Host, sessionId: string) {
  if (host.chat?.openConversation) host.chat.openConversation(sessionId)
  else showBeside(host, sessionId)
}

/** The conversation of an activity: its session is in the activity's own answer, not in the lists. */
export async function openChatOfActivity(host: Host, activityId: string): Promise<boolean> {
  const answer = await host.iii.call<{ activity: { external_id?: string | null } }>('control-plane::activities::get', { activity_id: activityId }).catch(() => null)
  const session = answer?.activity.external_id
  if (session) openConversationOf(host, session)
  return Boolean(session)
}

export type AskResult = { ok: true; sessionId: string } | { ok: false; code: string | null; message: string }

/** The message with the focus block on top; a conversation about the whole machine has no block. */
export function withFocus(text: string, context: ChatContext): string {
  const block = contextBlock(context)
  return block ? `${block}\n\n${text}` : text
}

export interface ActivityChat {
  ask: (text: string, context?: ChatContext) => Promise<AskResult>
  open: () => void
  close: () => void
  isOpen: boolean
  sessionId: string | null
  available: boolean
}

export function useActivityChat(host: Host): ActivityChat {
  const state = useChatState()
  const ask = useCallback(
    async (text: string, context?: ChatContext): Promise<AskResult> => {
      const focus = context ?? effectiveContext()
      const existing = getChatState().sessionId
      try {
        if (existing && host.chat?.compose) {
          host.chat.compose({ text: withFocus(text, focus), submit: true, sessionId: existing })
          showBeside(host, existing)
          return { ok: true, sessionId: existing }
        }
        const opened = await openChat(host.iii, withFocus(text, focus))
        setChatSession(opened.session_id)
        showBeside(host, opened.session_id)
        return { ok: true, sessionId: opened.session_id }
      } catch (cause) {
        return { ok: false, code: errorCode(cause) ?? null, message: errorMessage(cause) }
      }
    },
    [host],
  )
  const open = useCallback(() => {
    const id = getChatState().sessionId
    if (id) showBeside(host, id)
    else {
      host.panels?.openScreen?.({ screen: 'chat', relativeTo: PAGE_REF })
      setChatOpen(true)
    }
  }, [host])
  // The host has no call that closes a screen: closing only releases the pressed state.
  const close = useCallback(() => setChatOpen(false), [])
  return { ask, open, close, isOpen: state.open, sessionId: state.sessionId, available: chatAvailable(host) }
}

// --- the palette and ⌘J ----------------------------------------------------------------------

let askInput: HTMLInputElement | null = null

/** ⌘J: focus the ask bar from anywhere on Activity. */
export function focusAskBar() {
  askInput?.focus()
}

export function activityCommands(handlers: {
  onNewWork: () => void
  onAssign: () => void
  canAssign: () => boolean
  onOpenChat: () => void
}): PageCommand[] {
  return [
    { id: 'new-work', title: 'New work', detail: 'Start an agent on this machine', keywords: ['start', 'agent'], run: handlers.onNewWork },
    { id: 'assign', title: 'Assign to agent…', detail: 'Put a ticket in an agent’s hands', keywords: ['ticket', 'delegate'], enabled: handlers.canAssign, run: handlers.onAssign },
    { id: 'ask', title: 'Ask about the selection', detail: 'Focus the ask bar', shortcut: 'Mod+J', firesWhileTyping: true, run: focusAskBar },
    { id: 'open-chat', title: 'Open chat', detail: 'Chat beside Activity', run: handlers.onOpenChat },
  ]
}

// --- the context chip --------------------------------------------------------------------------

function ContextIcon({ kind, pinned }: { kind: ChatContext['kind']; pinned?: boolean }) {
  if (pinned) return <Pin size={16} aria-hidden="true" />
  if (kind === 'project') return <Folder size={16} aria-hidden="true" />
  if (kind === 'ticket') return <Ticket size={16} aria-hidden="true" />
  if (kind === 'schedule') return <Clock size={16} aria-hidden="true" />
  if (kind === 'agent' || kind === 'terminal') return <Bot size={16} aria-hidden="true" />
  return <Laptop size={16} aria-hidden="true" />
}

/** The menu of the chip: follow, the targets, pin. */
export function ContextMenu({ state, projects }: { state: ChatState; projects: readonly { id: string; name: string }[] }) {
  const selected = state.selection
  const agent = selected.kind === 'machine' || selected.kind === 'project' ? null : selected
  return (
    <DropdownMenuContent align="start">
      <DropdownMenuGroup>
        <DropdownMenuLabel>Context</DropdownMenuLabel>
        <DropdownMenuCheckboxItem checked={state.follow && !state.pinned} onCheckedChange={() => followSelection()}>
          Follow my selection
        </DropdownMenuCheckboxItem>
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuItem onSelect={() => chooseContext(MACHINE_CONTEXT)}>This machine</DropdownMenuItem>
      {projects.map((p) => (
        <DropdownMenuItem key={p.id} onSelect={() => chooseContext({ kind: 'project', label: p.name, project_id: p.id })}>
          {p.name}
        </DropdownMenuItem>
      ))}
      {agent && <DropdownMenuItem onSelect={() => chooseContext(agent)}>{agent.label}</DropdownMenuItem>}
      <DropdownMenuSeparator />
      {state.pinned ? <DropdownMenuItem onSelect={unpinContext}>Unpin</DropdownMenuItem> : <DropdownMenuItem onSelect={pinContext}>Pin this context</DropdownMenuItem>}
    </DropdownMenuContent>
  )
}

/** The chip: says what the chat will talk about; × goes back to this machine. */
export function ContextChip({ projects, className }: { projects: readonly { id: string; name: string }[]; className?: string }) {
  const state = useChatState()
  const context = effectiveContext(state)
  return (
    <span className={`cp-co-chip ${className ?? ''}`}>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" className="cp-co-chip-b" aria-label={`Context: ${context.label}`}>
            <ContextIcon kind={context.kind} pinned={Boolean(state.pinned)} />
            <span className="cp-ui-trunc">{context.label}</span>
            <ChevronDown size={16} aria-hidden="true" />
          </button>
        </DropdownMenuTrigger>
        <ContextMenu state={state} projects={projects} />
      </DropdownMenu>
      {context.kind !== 'machine' && (
        <button type="button" className="cp-co-chip-x" aria-label="Back to this machine" onClick={clearContext}>
          <X size={16} aria-hidden="true" />
        </button>
      )}
      {state.pinned && (
        <button type="button" className="cp-co-chip-x" aria-label="Unpin" onClick={unpinContext}>
          <PinOff size={16} aria-hidden="true" />
        </button>
      )}
    </span>
  )
}

// --- the bar --------------------------------------------------------------------------------------

export interface AskBarProps {
  host: Host
  projects: ProjectRow[]
  narrow?: boolean
  /** The page cannot reach iii: the field stays, with what to do. */
  offline?: boolean
  /** The machine is still starting: the field waits for it. */
  starting?: boolean
}

export function AskBar({ host, projects, narrow, offline, starting }: AskBarProps) {
  const chat = useActivityChat(host)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<{ code: string | null; message: string } | null>(null)
  const input = useRef<HTMLInputElement | null>(null)
  const back = useRef<HTMLElement | null>(null)

  useEffect(() => {
    askInput = input.current
    return () => {
      if (askInput === input.current) askInput = null
    }
  })

  const context = effectiveContext(useChatState())
  const unavailable = !chat.available || Boolean(starting)
  const send = async () => {
    const value = text.trim()
    if (!value || busy || unavailable) return
    setBusy(true)
    setProblem(null)
    const result = await chat.ask(value)
    setBusy(false)
    if (result.ok) setText('')
    else setProblem({ code: result.code, message: result.message })
  }

  return (
    <div className="cp-co-ask">
      {problem && (
        <StatusPanel
          variant="alert"
          headline="The console's chat isn't running"
          detail={
            problem.code === 'provider_unavailable' || problem.code === 'no_default_model' || !problem.code
              ? 'Chat comes from the harness worker, and it is disconnected. Activity works without it.'
              : problem.message
          }
          action={
            <Button size="sm" variant="secondary" onClick={() => host.panels?.openScreen?.({ screen: 'workers', relativeTo: PAGE_REF })}>
              Open workers
            </Button>
          }
        />
      )}
      <form
        className={`cp-co-bar-row ${unavailable ? 'is-disabled' : ''}`}
        onSubmit={(event) => {
          event.preventDefault()
          void send()
        }}
      >
        {/* A narrow bar keeps its room for the words; the chip comes back when it says something. */}
        {!(narrow && context.kind === 'machine') && <ContextChip projects={projects} />}
        <Input
          className="cp-co-in"
          ref={input}
          value={text}
          onChange={setText}
          disabled={unavailable}
          aria-label="Ask this machine"
          placeholder={!chat.available && !starting ? "Chat isn't available on this machine" : offline ? (narrow ? "Can't reach iii" : "Can't reach iii: the chat can't see this machine's work") : askPlaceholder(Boolean(narrow))}
          onFocus={(e) => {
            if (!back.current) back.current = document.activeElement === e.currentTarget ? null : (document.activeElement as HTMLElement | null)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              input.current?.blur()
              back.current?.focus()
            }
          }}
        />
        {!narrow && <Kbd>⌘J</Kbd>}
        <IconButton acts label="Send" size="sm" variant="ghost" type="submit" disabled={!text.trim() || busy || unavailable}>
          <Send size={16} />
        </IconButton>
      </form>
    </div>
  )
}
