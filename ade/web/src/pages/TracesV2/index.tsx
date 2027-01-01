/**
 * The Traces screen: `@iii-dev/traces-ui` over this engine, with the ADE's
 * chat sessions, `@trace` focus requests, the `console` configuration entry
 * (saved views, follow turns, span filters) and the function-call renderers
 * workers inject.
 */

import {
  createEngineTraceSource,
  type TraceChatLink,
  type TracesSessions,
  type TracesSettingsStore,
  TracesView,
} from '@iii-dev/traces-ui'
import { Traces } from '@iii-workers/icons'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback, useMemo, useRef } from 'react'
import { useFunctionCallRenderers } from '@/components/function-call/renderer-registry'
import { PageHeader } from '@/components/ui/PageChrome'
import {
  CONSOLE_CONFIG_QUERY_KEY,
  consoleConfigWriter,
} from '@/hooks/lib/console-config-writer'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeTraceFocus } from '@/lib/trace-focus'
import { requestChatMessageFocus } from '@/lib/trace-links'
import { opensOnly } from '@/lib/traces-ask'
import type { PageCommandsApi } from '@/types/injectable-ui'
import { AgentFilterLine } from './AgentFilterLine'
import { useAgentFilter } from './agent-filter'

const source = createEngineTraceSource(getIiiClient)

export interface TracesV2Props {
  /** mount with a trace's detail already expanded (stories/deep links) */
  initialTraceId?: string
  /** The chat this panel belongs to; null for one that every chat shows. */
  chatId?: string | null
  /** The panel is on screen. */
  visible?: boolean
  /** Close the hosting pane — the header's standard ✕ when present. */
  onRequestClose?: () => void
  /** The pane's command registrar: the page's verbs and keys. */
  commands?: PageCommandsApi
}

export function TracesV2({
  initialTraceId,
  chatId = null,
  visible = true,
  onRequestClose,
  commands,
}: TracesV2Props) {
  // The traces settings share the `console` entry, and its one writer,
  // with every other feature that read-modify-writes it.
  const qc = useQueryClient()
  const settings = useMemo((): TracesSettingsStore => {
    const writer = consoleConfigWriter(qc)
    return {
      queryKey: CONSOLE_CONFIG_QUERY_KEY,
      read: () => writer.readForQuery(),
      update: (transform, fallback) => writer.enqueue(transform, fallback),
      settled: () => writer.whenIdle(),
    }
  }, [qc])

  const renderers = useFunctionCallRenderers()

  // Outside the app shell (Storybook) there is no chat: no session scope,
  // no follow toggle, no "open the chat" link.
  const conversationsCtx = useConversationsCtxOptional()
  const conversations = conversationsCtx?.conversations
  const records = conversationsCtx?.conversationRecords ?? conversations
  // A chat's own panel knows that chat only, also while another one beside it is
  // used, or runs.
  const own = useMemo(
    () =>
      chatId === null
        ? null
        : (records?.find((row) => row.id === chatId) ?? { id: chatId }),
    [chatId, records],
  )
  const active = own ?? conversationsCtx?.active ?? null
  const activeId = chatId ?? conversationsCtx?.activeId ?? null
  const openConversation = conversationsCtx?.openConversation
  const open = useCallback(
    (link: TraceChatLink) => {
      // Focus first, open second: the store holds the request before the
      // chat pane mounts, so a freshly placed ChatView reads it on render.
      if (link.turnId) {
        requestChatMessageFocus({
          sessionId: link.sessionId,
          turnId: link.turnId,
        })
      }
      openConversation?.(link.sessionId)
    },
    [openConversation],
  )
  const sessions = useMemo(
    (): TracesSessions | undefined =>
      conversationsCtx
        ? {
            active,
            activeId,
            sessions: own ? [own] : (conversations ?? []),
            open,
          }
        : undefined,
    [conversationsCtx, active, activeId, own, conversations, open],
  )

  const rootRef = useRef<HTMLDivElement>(null)
  const agent = useAgentFilter(chatId, visible, rootRef)
  /** The button that was pressed goes: the panel keeps the focus. */
  const answer = (act: () => void) => () => {
    act()
    rootRef.current?.focus()
  }

  // An agent's search runs only while somebody can see that it is one.
  if (agent.on && !visible) return null
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: only listens for where the focus is
    <div
      ref={rootRef}
      tabIndex={-1}
      onFocus={agent.onFocus}
      onPointerDownCapture={agent.onTouched}
      onTouchMoveCapture={agent.onTouched}
      className="flex min-h-0 min-w-0 flex-1 flex-col outline-none"
    >
      <TracesView
        key={agent.round}
        source={source}
        settings={settings}
        functionCallRenderers={renderers}
        sessions={sessions}
        subscribeFocus={subscribeTraceFocus}
        commands={commands}
        initialTraceId={initialTraceId}
        initialState={agent.initialState}
        onStateChange={agent.onStateChange}
        canSaveViews={!agent.on || opensOnly(agent.on)}
        // learn-iii-traces: tour anchor (workers/learn-iii) — a selector,
        // not styling. Do not remove.
        className="learn-iii-traces font-inter"
        header={
          <>
            <PageHeader
              icon={<Traces />}
              title="Traces"
              onClose={onRequestClose}
            />
            <AgentFilterLine
              on={agent.on}
              offer={agent.offer}
              onShow={answer(agent.show)}
              onBack={answer(agent.goBack)}
              onDecline={answer(agent.decline)}
            />
          </>
        }
      />
    </div>
  )
}
