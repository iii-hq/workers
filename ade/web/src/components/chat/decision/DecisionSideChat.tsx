import { errorMessage } from '@iii-dev/console-ui/format'
import { Lock, Pin, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { ChatView } from '@/components/chat/ChatView'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Select } from '@/components/ui/Select'
import { Skeleton } from '@/components/ui/Skeleton'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { startingModel } from '@/hooks/use-conversations'
import {
  SIDE_CHAT_KEEP_KEY,
  sideChatFrom,
  sideChatMessages,
  sideChatQuotes,
} from '@/lib/chat-aside'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { withDecisionSideChatLock } from '@/lib/decision-side-chat-lifetime'
import { getIiiClient } from '@/lib/iii-client'
import type { SessionMeta } from '@/lib/sessions/types'
import { loadLastModel } from '@/lib/storage'
import { formatTokenCount } from '@/lib/token-estimate'
import { cn } from '@/lib/utils'
import type { DecisionChatRequest } from '@/types/injectable-ui'
import { useDecisionChatBinding } from './host'

// viewport: phone chrome — touch sizes of the header and its button; see
// viewport-breakpoint-conformance.test.ts.

export function answerProposal(
  reply: { content: string; stopReason?: string } | undefined,
): string | undefined {
  if (
    !reply ||
    reply.stopReason === 'aborted' ||
    reply.stopReason === 'error' ||
    reply.stopReason === 'function_call'
  )
    return undefined
  const text = reply.content.trim()
  if (
    !text ||
    /^(?:(?:failed|error|refused)\s*[:—-]|i(?:\s+can(?:not|['’]t)|\s+could(?:\s+not|n['’]t)|(?:['’]m|\s+am)\s+unable to)\s+(?:answer|choose|act|help|comply|do (?:that|this)|provide)\b|i\s+must decline\b|sorry\b.{0,80}\b(?:can(?:not|['’]t)|could(?:\s+not|n['’]t)|unable to)\s+(?:answer|choose|act|help|comply|do (?:that|this)|provide)\b)|\b(?:denied|not permitted|not allowed) by policy\b/i.test(
      text,
    )
  )
    return undefined
  return text
}

export function DecisionSideChat({
  sessionId,
  onClose,
}: {
  sessionId: string
  onClose: () => void
}) {
  const ctx = useConversationsCtxOptional()
  const binding = useDecisionChatBinding(sessionId)
  const request = binding?.request
  const [error, setError] = useState<string | null>(null)
  const [keeping, setKeeping] = useState(false)
  const [kept, setKept] = useState(false)
  const [context, setContext] = useState<number | null>(null)
  const sourceId = request?.sessionId
  const contextUsage = ctx?.backend.contextUsage
  useEffect(() => {
    let active = true
    if (!sourceId) return
    void contextUsage?.(sourceId)
      .then((report) => {
        if (active) setContext(report?.total ?? null)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [contextUsage, sourceId])
  const watch = ctx?.watchConversation
  useEffect(() => watch?.(sessionId), [sessionId, watch])
  const records = ctx?.conversationRecords ?? ctx?.conversations
  const conversation = records?.find((row) => row.id === sessionId)
  // A side chat is created by session::fork or session::create, so it starts
  // without a model and would open on "Choose model". It takes the asker's
  // model, else the model a new chat would start on.
  const sourceModel = records?.find((row) => row.id === sourceId)?.model ?? null
  const options = ctx?.modelOptions
  const setModel = ctx?.setModel
  const needsModel = Boolean(conversation && !conversation.model)
  useEffect(() => {
    if (!needsModel || !setModel || !options?.length) return
    const ids = options.map((option) => option.id)
    const model =
      sourceModel && ids.includes(sourceModel)
        ? sourceModel
        : startingModel(loadLastModel(), new Set(ids), null, ids[0] ?? null)
    if (model) setModel(sessionId, model)
  }, [needsModel, setModel, options, sourceModel, sessionId])
  const metadata = conversation?.sessionMetadata ?? binding?.copy.metadata
  const isKept = kept || metadata?.[SIDE_CHAT_KEEP_KEY] === true
  const closed = binding?.closed ?? false
  useEffect(() => {
    if (closed && !isKept) onClose()
  }, [closed, isKept, onClose])
  const since = binding?.copy.created_at ?? conversation?.createdAt ?? 0
  const from = sideChatFrom({ sessionMetadata: metadata })
  const quote = sideChatQuotes({ sessionMetadata: metadata })[0] ?? null
  const own = conversation
    ? sideChatMessages(conversation.messages, since, from)
    : []
  const lastUser = own.map((message) => message.role).lastIndexOf('user')
  const reply = own
    .slice(lastUser + 1)
    .filter((message) => message.role === 'assistant')
    .at(-1)
  const keep = async () => {
    if (keeping) return
    setKeeping(true)
    setError(null)
    try {
      await withDecisionSideChatLock(sessionId, async () => {
        const iii = await getIiiClient()
        const latest = await iii.call<{ meta: SessionMeta } | null>(
          'session::get',
          { session_id: sessionId },
        )
        if (!latest) throw new Error('The side chat is no longer available.')
        const metadata = { ...latest.meta.metadata, [SIDE_CHAT_KEEP_KEY]: true }
        await iii.call('session::set-meta', {
          session_id: sessionId,
          metadata,
        })
        setKept(true)
      })
    } catch (error) {
      setError(errorMessage(error))
    } finally {
      setKeeping(false)
    }
  }
  return (
    <DecisionSideChatPanel
      title={request?.sourceTitle ?? conversation?.title ?? sessionId}
      context={context}
      fresh={!from}
      kept={isKept}
      keeping={keeping}
      onKeep={() => void keep()}
      onClose={onClose}
      proposal={reply?.role === 'assistant' ? answerProposal(reply) : undefined}
      questions={request?.questions}
      held={request?.kind === 'held'}
      onUseAnswer={
        binding?.editable && !closed && conversation?.status !== 'working'
          ? request?.onUseAnswer
          : undefined
      }
      canKeep={!!conversation}
    >
      {error ? (
        <StatusPanel
          variant="alert"
          role="alert"
          headline="Side chat could not be prepared"
          detail={error}
        />
      ) : null}
      {conversation && ctx ? (
        <ChatView
          key={conversation.id}
          conversation={conversation}
          side={{
            since,
            fromEntry: from,
            empty: (
              <p className="text-sm text-ink-faint">
                Ask the copy about this pending decision.
              </p>
            ),
            autoFocus: true,
            quote: own.some((message) => message.role === 'user')
              ? null
              : quote,
            onQuoteSent: () => {},
            quotes: sideChatQuotes(conversation),
            onJumpToQuote: () => {},
            compact: true,
          }}
          backend={ctx.backend}
          modelOptions={ctx.modelOptions}
          catalogLoading={ctx.catalogLoading}
          density="dock"
          onUpdateModel={ctx.setModel}
          onUpdateThinkingLevel={ctx.setThinkingLevel}
          onUpdateWorkingDir={ctx.setWorkingDir}
          onAppendMessage={ctx.appendMessage}
          onPatchMessage={ctx.updateMessage}
          onCompactConversation={ctx.compactConversation}
        />
      ) : !error ? (
        <div
          role="status"
          aria-label="Preparing side chat"
          className="flex flex-col gap-3 p-3"
        >
          <Skeleton className="h-4 w-3/4" />
          <Skeleton className="h-4 w-1/2" />
        </div>
      ) : null}
    </DecisionSideChatPanel>
  )
}

export function DecisionSideChatPanel({
  title,
  context,
  fresh,
  kept,
  keeping,
  canKeep = true,
  onKeep,
  onClose,
  children,
  proposal,
  questions = [],
  held,
  onUseAnswer,
}: {
  title: string
  context?: number | null
  fresh?: boolean
  kept: boolean
  keeping?: boolean
  canKeep?: boolean
  onKeep: () => void
  onClose: () => void
  children: ReactNode
  proposal?: string
  questions?: DecisionChatRequest['questions']
  held?: boolean
  onUseAnswer?: DecisionChatRequest['onUseAnswer']
}) {
  const [target, setTarget] = useState('0')
  const [heldChoice, setHeldChoice] = useState('Deny')
  const panel = useRef<HTMLElement>(null)
  return (
    <aside
      ref={panel}
      className="flex min-h-0 min-w-0 flex-1 flex-col bg-background font-inter text-sm text-ink"
      aria-label="Decision side chat"
    >
      <div className="flex min-h-12 shrink-0 items-center gap-1 border-b border-edge py-1 pr-2 pl-4">
        <div className="flex min-w-0 flex-1 flex-col">
          <h2 className="truncate text-base font-semibold sm:text-sm">
            Side chat
          </h2>
          <span
            className="truncate text-body text-ink-faint"
            title={`read-only copy of ${title}`}
          >
            read-only copy of {title}
          </span>
        </div>
        <IconButton
          label={kept ? 'Kept' : keeping ? 'Keeping…' : 'Keep this side chat'}
          disabled={!canKeep || kept || keeping}
          aria-pressed={kept}
          onClick={onKeep}
          className={TOOL}
        >
          <Pin aria-hidden="true" className="size-4" />
        </IconButton>
        <IconButton
          label="Close the side chat"
          onClick={onClose}
          className={TOOL}
        >
          <X aria-hidden="true" className="size-4" />
        </IconButton>
      </div>
      <p className="flex shrink-0 items-start gap-2 px-4 py-3 text-body text-pretty text-ink-faint">
        <Lock aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
        <span>
          {fresh
            ? 'Session gone · a fresh copy has the question, card and trail.'
            : 'Forked before the pending call.'}
          {context !== null && context !== undefined
            ? ` ${formatTokenCount(context)} tokens.`
            : ''}{' '}
          It can read, but cannot act or answer for you.
          {kept
            ? ' Kept in your chat list.'
            : ' Deleted when the decision closes.'}
        </span>
      </p>
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden [&>.conversation-surface]:min-h-0 [&>.conversation-surface]:flex-1">
        {children}
      </div>
      {proposal || held || !onUseAnswer ? (
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-edge px-4 py-3">
          {held ? (
            <Select
              aria-label="Held call decision to propose"
              value={heldChoice}
              onChange={setHeldChoice}
              options={['Deny', 'Allow once', 'Always allow'].map((label) => ({
                value: label,
                label,
              }))}
            />
          ) : questions.length > 1 ? (
            <Select
              aria-label="Question to fill"
              value={target}
              onChange={setTarget}
              options={questions.map((question, index) => ({
                value: String(index),
                label: question.header,
              }))}
            />
          ) : null}
          <Button
            variant="secondary"
            size="lg"
            className="ml-auto max-sm:h-control-touch"
            title="Uses selected text, or the latest reply."
            disabled={!onUseAnswer || (!held && !proposal)}
            onClick={() => {
              const selection = window.getSelection()
              const selected =
                selection?.anchorNode &&
                panel.current?.contains(selection.anchorNode) &&
                selection.focusNode &&
                panel.current.contains(selection.focusNode)
                  ? selection.toString().trim()
                  : ''
              if (held) onUseAnswer?.(0, { option: heldChoice })
              else {
                const text = selected
                  ? answerProposal({ content: selected })
                  : proposal
                if (!text) return
                const option = questions[Number(target)]?.options.find(
                  (option) => option.label === text.trim(),
                )
                onUseAnswer?.(
                  Number(target),
                  option ? { option: option.label } : { text },
                )
              }
            }}
          >
            Use this answer
          </Button>
          <span
            className={cn(
              'min-w-40 flex-1 text-body text-ink-faint',
              held || questions.length > 1 ? 'basis-full' : 'order-first',
            )}
          >
            Fills the decision. You still send it.
          </span>
        </div>
      ) : null}
    </aside>
  )
}

/** A finger's size on a phone. */
const TOOL = 'shrink-0 max-sm:size-control-touch'
