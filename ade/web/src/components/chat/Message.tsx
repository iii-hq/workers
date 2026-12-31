import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import {
  Check,
  Copy,
  CornerDownLeft,
  Download,
  Ellipsis,
  FileCode,
  FileIcon,
  FileText,
  MessageSquareQuote,
  MessagesSquare,
  Sparkles,
  Trash2,
} from '@iii-workers/icons'
import {
  type RefObject,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { FunctionCallCard } from '@/components/function-call/FunctionCallCard'
import type { ObserverRegistration } from '@/components/observer-activity/model'
import { ObserverActivityCard } from '@/components/observer-activity/ObserverActivityCard'
import type { FilesystemAccessAction } from '@/components/permissions/FilesystemAccessPrompt'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Badge } from '@/components/ui/Badge'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { Chip } from '@/components/ui/Chip'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { Prompt } from '@/components/ui/Prompt'
import { Card, CardBody, CardHeader } from '@/components/ui/Surface'
import { useMediaQuery } from '@/hooks/use-media-query'
import { markChips } from '@/lib/attachments/chip-marks'
import { isOffset } from '@/lib/attachments/placement'
import {
  AskInSideChatContext,
  isSummaryPrompt,
  SideChatQuotesContext,
  SideChatRepliesContext,
  splitQuotedMessage,
} from '@/lib/chat-aside'
import { copyTextToClipboard } from '@/lib/clipboard'
import { FileMessageContext, useOpenMessageFile } from '@/lib/file-navigation'
import { BUILT_IN_CATALOG, harnessEntry } from '@/lib/harnesses'
import { chipsDrawnIn, Markdown } from '@/lib/markdown'
import { splitMessageBlocks } from '@/lib/message-blocks'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { invocationCommand, parseSlashInvocations } from '@/lib/slash-commands'
import { JsonHighlight } from '@/lib/syntax'
import {
  type ChangedFile,
  formatReplyClock,
  formatTurnDuration,
} from '@/lib/turn-summary'
import { useExtMessageBlockRenderers } from '@/lib/ui-slots'
import {
  type AssistantMessage as AssistantMessageType,
  CATALOG_MODEL_KEY_SEP,
  type Message as MessageType,
  type SubagentAppearance,
  type SystemMessage as SystemMessageType,
  type UserMessage as UserMessageType,
} from '@/types/chat'
import { SUBAGENT_ICON_COMPONENTS } from './ActiveSubagentChips'
import { AttachmentChip } from './AttachmentChip'
import { BackgroundCallAttachment } from './background/BackgroundCallAttachment'
import { CopyMessageButton, downloadReply } from './CopyMessageButton'
import {
  SentByChatMessage,
  SentByUnknownMessage,
  SentByWorkerMessage,
} from './chat-name/SentByChatMessage'
import { TurnStoppedRow } from './chat-name/TurnStoppedRow'
import { hasMemoryChip, MemoryChip } from './MemoryChip'
import { ReplyPictures } from './MessagePicture'
import { ModelDetailsPopover } from './ModelDetailsPopover'
import { ModelIdentityMeta, modelIdentityTitle } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import { formatModelLabel, providerName } from './model-picker-presentation'
import { PlacedChipsContext } from './PlacedChips'
import { ReplyHarnessContext } from './reply-harness'
import { SystemNotice } from './SystemNotice'
import { ThoughtMessage } from './ThoughtMessage'
import { UploadStatus } from './UploadStatus'
import { useSmoothText } from './use-smooth-text'
import './streaming-message.css'
import { takeComposerHandoff } from './composer-handoff'
import './conversation-design.css'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Eyebrow, eyebrowClassName } from '@/components/ui/Eyebrow'
import { rememberedProvider } from '@/lib/models-catalog'
import { connectionKindOf } from '@/lib/provider-connection'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

interface MessageProps {
  message: MessageType
  onResolveApproval?: (
    sessionId: string,
    functionCallId: string,
    decision: 'allow' | 'deny',
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
  onAlwaysAllow?: (
    sessionId: string,
    functionCallId: string,
    functionId: string,
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
  onResolveFilesystemAccess?: (
    sessionId: string,
    functionCallId: string,
    action: FilesystemAccessAction,
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
  onManageFilesystemAccess?: () => void
  workingDir?: string | null
  /** Copy payload for an assistant turn (prose + its function calls). Lazy so
 the string is built on click, not on every streaming re-render. */
  copyText?: string | (() => string)
  /** Render function-call cards already expanded (showcase surfaces). */
  defaultOpenCalls?: boolean
  /** A question card still waiting on the person: its row says so instead
   *  of showing the call as done. */
  waitingOnPerson?: boolean
  /** Hydrate an unloaded function-call card when it opens; other roles
 ignore it. May resolve to whether the read succeeded. */
  onLoadDetails?: () => Promise<boolean> | undefined
  /** Registration detail for an observer-fired or notification message
      (resolved in MessageList). */
  registration?: ObserverRegistration
  /** The machine-authored notification entry paired with a durable observer record. */
  observerNotification?: UserMessageType
  /** Current child-session identity for a direct spawn seed message. */
  spawnContext?: SpawnTaskContext
  /** Session agent profile name shown on assistant message headers. */
  agentName?: string
  /**
   * Whether an assistant reply opens with the agent / model header. The list
   * shows it on a turn's first reply (and when the author changes), not on
   * every segment of one turn. Defaults to true.
   */
  showHeader?: boolean
  /**
   * The reply appeared while this list was open, streamed or whole (a
   * mirrored session, a worker that does not stream): write it out at
   * reading pace instead of dropping it in.
   */
  revealOnMount?: boolean
  /** How long the turn took up to this reply; null when unknown. */
  turnDurationMs?: number | null
  /** Files the turn's calls wrote, for the reply footer's chips. */
  changedFiles?: ChangedFile[]
  /**
   * The conversation's session id, for chips whose original bytes live in
   * that session's attachment store. Absent on surfaces with no live session
   * (showcase, fixtures), where the chips stay display-only.
   */
  sessionId?: string
  /** What the reader opened of the messages other chats sent, by id. */
  messageFolds?: Map<string, boolean>
  /** The reader is about to open or fold one of them. */
  onMessageFold?: () => void
  /** A jump is landing on this message: one that is folded opens. */
  revealed?: boolean
}

export interface SpawnTaskContext {
  title?: string | null
  model?: string | null
  appearance?: SubagentAppearance
}

/** Preserve this transcript entry's identity for nested file-reference navigation. */
export function Message(props: MessageProps) {
  return (
    <FileMessageContext.Provider value={props.message.id}>
      <MessageBody {...props} />
    </FileMessageContext.Provider>
  )
}

/** Render a message's role-specific content within the originating entry context. */
function MessageBody({
  message,
  onResolveApproval,
  onAlwaysAllow,
  onResolveFilesystemAccess,
  onManageFilesystemAccess,
  workingDir,
  copyText,
  defaultOpenCalls,
  waitingOnPerson,
  onLoadDetails,
  registration,
  observerNotification,
  sessionId,
  spawnContext,
  agentName,
  showHeader,
  revealOnMount,
  turnDurationMs,
  changedFiles,
  messageFolds,
  onMessageFold,
  revealed,
}: MessageProps) {
  switch (message.role) {
    case 'user':
      return message.notification ? (
        <ObserverActivityCard
          notification={message}
          registration={registration}
          defaultOpen={defaultOpenCalls}
        />
      ) : message.reaction ? (
        <ReactionTaskMessage message={message} />
      ) : message.spawn ? (
        <SpawnTaskMessage message={message} context={spawnContext} />
      ) : message.validation ? (
        <ValidationNudgeMessage message={message} />
      ) : message.sender ? (
        <>
          {message.sender.kind === 'session' ? (
            <SentByChatMessage
              message={message}
              sender={message.sender}
              sessionId={sessionId}
              folds={messageFolds}
              onFold={onMessageFold}
              revealed={revealed}
            />
          ) : message.sender.kind === 'unknown' ? (
            <SentByUnknownMessage
              message={message}
              sessionId={sessionId}
              folds={messageFolds}
              onFold={onMessageFold}
              revealed={revealed}
            />
          ) : (
            <SentByWorkerMessage
              message={message}
              sender={message.sender}
              sessionId={sessionId}
              folds={messageFolds}
              onFold={onMessageFold}
              revealed={revealed}
            />
          )}
          <ForkMarks messageId={message.id} />
        </>
      ) : (
        <UserMessage message={message} sessionId={sessionId} />
      )
    case 'assistant':
      return (
        <AssistantMessage
          message={message}
          sessionId={sessionId}
          copyText={copyText}
          agentName={agentName}
          showHeader={showHeader}
          revealOnMount={revealOnMount}
          turnDurationMs={turnDurationMs}
          changedFiles={changedFiles}
        />
      )
    case 'thought':
      return <ThoughtMessage message={message} />
    case 'function-call': {
      const sessionId = message.sessionId
      const functionCallId = message.functionCallId
      let onApprove: (() => Promise<void>) | undefined
      let onDeny: (() => Promise<void>) | undefined
      let onAlwaysAllowHandler: (() => Promise<void>) | undefined
      let onResolveFilesystemAccessHandler:
        | ((action: FilesystemAccessAction) => Promise<void>)
        | undefined
      if (onResolveApproval && sessionId && functionCallId) {
        onApprove = () =>
          onResolveApproval(
            sessionId,
            functionCallId,
            'allow',
            message.namespace,
            message.pendingAt,
          )
        onDeny = () =>
          onResolveApproval(
            sessionId,
            functionCallId,
            'deny',
            message.namespace,
            message.pendingAt,
          )
      }
      if (onAlwaysAllow && sessionId && functionCallId) {
        onAlwaysAllowHandler = () =>
          onAlwaysAllow(
            sessionId,
            functionCallId,
            message.functionId,
            message.namespace,
            message.pendingAt,
          )
      }
      if (onResolveFilesystemAccess && sessionId && functionCallId) {
        onResolveFilesystemAccessHandler = (action) =>
          onResolveFilesystemAccess(
            sessionId,
            functionCallId,
            action,
            message.namespace,
            message.pendingAt,
          )
      }
      return (
        <>
          <FunctionCallCard
            message={message}
            defaultOpen={defaultOpenCalls}
            waitingOnPerson={waitingOnPerson}
            onLoadDetails={onLoadDetails}
            onApprove={onApprove}
            onDeny={onDeny}
            onAlwaysAllow={onAlwaysAllowHandler}
            onResolveFilesystemAccess={onResolveFilesystemAccessHandler}
            onManageFilesystemAccess={onManageFilesystemAccess}
            workingDir={workingDir}
          />
          {/* A call that left a shell or a monitor running (acp-agents §3.4, §4). */}
          <BackgroundCallAttachment functionCallId={functionCallId} />
        </>
      )
    }
    case 'system':
      return message.kind === 'harness-switch' && message.harnessSwitch ? (
        <HarnessSwitchDivider
          from={message.harnessSwitch.from}
          to={message.harnessSwitch.to}
        />
      ) : message.turnStopped ? (
        <TurnStoppedRow by={message.turnStopped.by} sessionId={sessionId} />
      ) : message.kind === 'compaction' ? (
        <CompactionMarker message={message} />
      ) : message.kind === 'observer-fired' ? (
        <ObserverActivityCard
          record={message}
          registration={registration}
          notification={observerNotification}
          defaultOpen={defaultOpenCalls}
        />
      ) : (
        <SystemNotice message={message} />
      )
  }
}

/**
 * The compaction marker. A phase-3 record (chat-projects contract C) reads
 * its sentence, which names a project in its own case: "Auto-compacted at
 * 160k · 161k → 34k tokens · acme-web rule". An older record keeps the
 * eyebrow, "Compacted · 1,200 tokens".
 */
function CompactionMarker({ message }: { message: SystemMessageType }) {
  const tokens = message.tokensBefore ?? 0
  const summary = message.summaryText ?? ''
  const facts = message.compaction
  return (
    <article className="my-2" data-compaction-trigger={facts?.trigger}>
      <details className="group">
        <summary className="flex items-center gap-3 cursor-pointer list-none select-none">
          <span className="flex-1 h-px bg-edge" aria-hidden="true" />
          {facts ? (
            <span className="flex min-w-0 shrink items-baseline gap-2 text-xs text-ink-faint transition-colors group-hover:text-ink">
              <span
                data-compaction-marker=""
                className="min-w-0 text-center tabular-nums"
              >
                {message.content}
              </span>
              <span className="shrink-0 text-meta text-ink-ghost">
                show summary
              </span>
            </span>
          ) : (
            <Eyebrow
              size="lg"
              className="flex items-center gap-2 group-hover:text-ink transition-colors"
            >
              <span>Compacted</span>
              {tokens > 0 ? (
                <>
                  <span className="text-ink-ghost">·</span>
                  <span className="tabular-nums">
                    {tokens.toLocaleString()} tokens
                  </span>
                </>
              ) : null}
              <span className="text-ink-ghost normal-case tracking-normal text-meta">
                show summary
              </span>
            </Eyebrow>
          )}
          <span className="flex-1 h-px bg-edge" aria-hidden="true" />
        </summary>
        {summary ? (
          <pre className="mt-3 mx-9 p-3 bg-panel border border-border font-mono text-meta leading-relaxed text-ink-faint whitespace-pre-wrap">
            {summary}
          </pre>
        ) : null}
      </details>
    </article>
  )
}

/** Where a conversation moved to another harness, named from the catalogue
 * (a harness it lacks reads as its id). */
function HarnessSwitchDivider({ from, to }: { from: string; to: string }) {
  const catalog = useContext(ReplyHarnessContext)?.catalog ?? BUILT_IN_CATALOG
  const label = `Switched from ${harnessEntry(catalog, from).name} to ${harnessEntry(catalog, to).name}`
  return (
    // biome-ignore lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: a static, non-focusable separator that carries its label text, which an <hr> cannot hold
    <div
      // biome-ignore lint/a11y/useAriaPropsForRole: aria-valuenow is required of a focusable separator only
      role="separator"
      aria-label={label}
      data-harness-switch=""
      className="my-2 flex items-center gap-3"
    >
      <span className="flex-1 h-px bg-edge" aria-hidden="true" />
      <span className="text-xs text-ink-faint">{label}</span>
      <span className="flex-1 h-px bg-edge" aria-hidden="true" />
    </div>
  )
}

export { parseNotification } from '@/components/observer-activity/model'

/**
 * The one-line hint for a reaction's collapsed payload: the firing session
 * and status for an event, the predecessor keys for a join's inputs.
 */
function reactionEventHint(event: {
  label: 'event' | 'inputs'
  json: string
}): string | null {
  try {
    const v = JSON.parse(event.json) as Record<string, unknown>
    if (v === null || typeof v !== 'object') return null
    if (event.label === 'inputs') {
      const keys = Object.keys(v)
      return keys.length > 0 ? keys.join(' + ') : null
    }
    const parts = [v.session_id, v.status].filter(
      (x): x is string => typeof x === 'string',
    )
    return parts.length > 0 ? parts.join(' · ') : null
  } catch {
    return null
  }
}

/**
 * HISTORICAL transcripts only: a reaction task delivered into a session by a
 * binding that targeted `harness::spawn`. An observer's delivery never
 * creates an agent, so new runs never produce these, but old conversations
 * must keep rendering faithfully.
 */
function ReactionTaskMessage({ message }: { message: UserMessageType }) {
  const event = message.reactionEvent
  const hint = event ? reactionEventHint(event) : null
  return (
    <article className="flex flex-col items-start gap-2">
      <Eyebrow as="header" className="text-ink-ghost">
        <Prompt symbol="⚡">Observer · reaction task</Prompt>
      </Eyebrow>
      <div className="max-w-[80%] border-l border-border pl-4 pr-1 py-1 break-words text-ink-faint">
        <Markdown className="max-sm:[&_ol]:text-base max-sm:[&_p]:text-base max-sm:[&_ul]:text-base">
          {message.content}
        </Markdown>
        {event ? (
          <details className="mt-2 group">
            <summary
              className={cn(
                eyebrowClassName,
                'cursor-pointer list-none select-none text-ink-ghost group-hover:text-ink transition-colors',
              )}
            >
              firing event
              {hint ? ` · ${hint}` : ''}
              <span className="normal-case tracking-normal text-meta">
                {' '}
                · show json
              </span>
            </summary>
            <div className="mt-1 max-h-64 overflow-auto border border-border">
              <JsonHighlight code={event.json} wrap />
            </div>
          </details>
        ) : null}
      </div>
    </article>
  )
}

/**
 * A validation nudge (`validation: true`): the harness re-prompting the turn
 * after the output contract or a `harness::hook::on-post-turn` validator
 * rejected its result. Labeled and left-aligned like the other
 * machine-authored user entries so it never reads as something the human
 * typed — the loop is visible AS a loop.
 */
function ValidationNudgeMessage({ message }: { message: UserMessageType }) {
  return (
    <article className="flex flex-col items-start gap-2">
      <Eyebrow as="header" className="text-ink-ghost">
        <Prompt symbol="⟳">Validator · corrective prompt</Prompt>
      </Eyebrow>
      <div className="max-w-[80%] border-l border-border pl-4 pr-1 py-1 break-words text-ink-faint">
        <Markdown className="max-sm:[&_ol]:text-base max-sm:[&_p]:text-base max-sm:[&_ul]:text-base">
          {message.content}
        </Markdown>
      </div>
    </article>
  )
}

/**
 * A direct `harness::spawn` seed task (`spawn: true`): the sub-agent's opening
 * input, but sent by the PARENT agent — labeled and left-aligned like a
 * reaction task so it never reads as something the human typed.
 */
function SpawnTaskMessage({
  message,
  context,
}: {
  message: UserMessageType
  context?: SpawnTaskContext
}) {
  const appearance = context?.appearance
  const title = appearance?.name.trim() || context?.title?.trim() || 'Sub-agent'
  const AgentIcon = appearance?.icon
    ? SUBAGENT_ICON_COMPONENTS[appearance.icon]
    : SUBAGENT_ICON_COMPONENTS.agent

  return (
    <article
      className="w-full"
      data-message-role="spawn-task"
      aria-label={`${title} spawn task`}
    >
      <Card>
        <CardHeader className="border-b border-edge">
          <Sparkles aria-hidden className="size-4 shrink-0 text-accent-ink" />
          <div className="flex min-w-0 items-center gap-2 font-mono text-body font-medium tracking-[0.06em]">
            <span className="shrink-0">Spawn</span>
            {context?.model ? (
              <>
                <span aria-hidden className="shrink-0 text-ink-ghost">
                  ·
                </span>
                <span
                  className="min-w-0 truncate font-normal normal-case tracking-normal text-ink-faint"
                  title={context.model}
                >
                  {context.model}
                </span>
              </>
            ) : null}
          </div>
        </CardHeader>

        <div className="flex min-w-0 items-center gap-3 p-3 bg-ink-faint/3">
          <AgentIcon
            aria-hidden
            className="size-5 shrink-0 text-accent-ink sm:size-4"
          />
          <div className="flex min-w-0 flex-1 flex-wrap align-center items-center gap-2 font-sans text-base sm:text-sm">
            <div
              className="min-w-0 truncate font-semibold text-ink"
              title={title}
            >
              {title}
            </div>
            <Chip tone="accent">Sub-agent</Chip>
          </div>
        </div>

        <div
          className="h-px bg-edge/40"
          style={{ width: 'calc(100% + 24px)', marginLeft: '-12px' }}
        ></div>

        <CardBody className="p-0">
          <div className="break-words p-4 text-ink-faint sm:p-3">
            <Markdown className="max-sm:[&_ol]:text-base max-sm:[&_p]:text-base max-sm:[&_ul]:text-base">
              {message.content}
            </Markdown>
          </div>
        </CardBody>
      </Card>
    </article>
  )
}

/**
 * The sent bubble forms out of the composer (composer-handoff): on the row's
 * first layout its words start where the draft's were and travel into
 * place on the thread's curve, the bubble's fill coming in around them
 * over the last part of the trip. A row with no spot staged (a reload, a
 * queued send, reduced motion) simply appears.
 */
function useComposerHandoff(
  messageId: string,
  bubbleRef: RefObject<HTMLDivElement | null>,
) {
  useLayoutEffect(() => {
    const bubble = bubbleRef.current
    if (!bubble) return
    const from = takeComposerHandoff(messageId)
    if (!from) return
    if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return
    // The words sit inside the bubble's padding: match the draft's first
    // line to the bubble's first line, not box to box.
    const words = bubble.firstElementChild?.firstElementChild ?? bubble
    const to = words.getBoundingClientRect()
    const dx = from.left - to.left
    const dy = from.top - to.top
    if (!Number.isFinite(dx) || !Number.isFinite(dy)) return
    if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return
    bubble.setAttribute('data-forming', '')
    bubble.style.setProperty('--chat-handoff-x', `${dx}px`)
    bubble.style.setProperty('--chat-handoff-y', `${dy}px`)
    // One frame at the start so the travel has somewhere to start from.
    void bubble.offsetWidth
    const frame = requestAnimationFrame(() => {
      bubble.removeAttribute('data-forming')
      bubble.setAttribute('data-landing', '')
    })
    const done = () => {
      // Torn down before its first frame, the bubble would stay without a fill.
      bubble.removeAttribute('data-forming')
      bubble.removeAttribute('data-landing')
      bubble.style.removeProperty('--chat-handoff-x')
      bubble.style.removeProperty('--chat-handoff-y')
    }
    const timer = window.setTimeout(done, 700)
    return () => {
      cancelAnimationFrame(frame)
      window.clearTimeout(timer)
      done()
    }
  }, [messageId, bubbleRef])
}

function UserMessage({
  message,
  sessionId,
}: {
  message: UserMessageType
  sessionId?: string
}) {
  /* A skill invocation already renders as a command pill inside the prose
     (the markdown turns `/skill:<id>` into one wherever it sits), so its
 expansion chip would only repeat the same name one row below the
 bubble. A chip whose command is not in the text (shouldn't happen)
 keeps the strip as a fallback. */
  const chips = useMemo(() => {
    const inline = new Set(
      parseSlashInvocations(message.content).map(invocationCommand),
    )
    return (message.attachments ?? []).filter(
      (a) => !(a.type === 'text/x-skill' && inline.has(a.name)),
    )
  }, [message.content, message.attachments])
  // In a side chat, a question asked about a quote opens with that quote.
  const sideQuotes = useContext(SideChatQuotesContext)
  const sideReplies = useContext(SideChatRepliesContext)
  const quoted = sideQuotes
    ? splitQuotedMessage(message.content, sideQuotes.quotes)
    : null
  const said = quoted ? quoted.rest : message.content
  const quote = message.content.length - said.length
  // A chip whose place in the words is known stands there.
  const text = useMemo(
    () =>
      chips.length > 0 && said.trim()
        ? markChips(
            said,
            chips.flatMap(({ offset, trailing }, index) =>
              isOffset(offset) && !trailing
                ? [{ index, offset: Math.max(0, offset - quote) }]
                : [],
            ),
          )
        : said,
    [said, quote, chips],
  )
  // Blocks a worker wrote into the message (a workflow node's input) are
  // nobody's words: the bubble keeps the prose, its renderer draws each one.
  const blockRenderers = useExtMessageBlockRenderers()
  const { prose, blocks } = useMemo(
    () => splitMessageBlocks(text, blockRenderers),
    [text, blockRenderers],
  )
  // Any other stands above them, also one the words had no room for.
  const inWords = useMemo(() => chipsDrawnIn(prose), [prose])
  const above = chips.filter((_, index) => !inWords.has(index))
  const pendingIds = message.upload?.pendingIds
  const placedChips = useMemo(
    () => ({ chips, sessionId, pendingIds }),
    [chips, sessionId, pendingIds],
  )
  const bubbleRef = useRef<HTMLDivElement>(null)
  useComposerHandoff(message.id, bubbleRef)
  // The summary prompt `harness::side-chat::summarize` sent: one quiet line.
  if (sideReplies && isSummaryPrompt(message.content)) {
    return (
      <article
        className="chat-message flex justify-end"
        data-message-role="user"
        data-summary-prompt=""
      >
        <span className="inline-flex items-center gap-1.5 font-sans text-xs text-ink-faint">
          <Sparkles aria-hidden className="size-4 shrink-0" />
          Asked for a summary
        </span>
      </article>
    )
  }
  return (
    <article
      className="chat-message group flex flex-col items-end gap-2"
      data-message-role="user"
    >
      {quoted && sideQuotes ? (
        <Pressable
          onClick={() => sideQuotes.jump(quoted.quote)}
          aria-label="Show the quoted message"
          title="Show the quoted message"
          className="flex max-w-[92%] flex-col gap-1 rounded-md bg-surface px-3 py-2 text-left hover:bg-surface-active @2xl:max-w-[80%]"
        >
          <Eyebrow className="text-ink-ghost">
            Quoted · {quoted.quote.agent || 'Agent'}
          </Eyebrow>
          <span className="line-clamp-3 text-xs leading-4.5 text-ink-faint">
            {quoted.quote.text}
          </span>
        </Pressable>
      ) : null}
      {prose.trim() || chips.length > 0 ? (
        <div className="chat-user-row">
          <div className="chat-user-bubble-wrap">
            <div
              ref={bubbleRef}
              className="chat-user-bubble chat-prose break-words"
            >
              {/* What the person attached rides in their message, at its
                  place in the words or above them, not on a line of its own
                  under the bubble. */}
              {above.length > 0 ? (
                <div
                  data-user-attachments=""
                  className={cn('flex flex-wrap gap-2', prose.trim() && 'mb-2')}
                >
                  {above.map((a) => (
                    <AttachmentChip
                      key={a.id}
                      attachment={a}
                      sessionId={sessionId}
                      uploading={message.upload?.pendingIds?.includes(a.id)}
                      className="bg-background"
                    />
                  ))}
                </div>
              ) : null}
              {prose.trim() ? (
                <PlacedChipsContext.Provider value={placedChips}>
                  <Markdown className="max-sm:[&_ol]:text-base max-sm:[&_p]:text-base max-sm:[&_ul]:text-base">
                    {prose}
                  </Markdown>
                </PlacedChipsContext.Provider>
              ) : null}
            </div>
            {/* The copy affordance rides the bubble's top-right edge and
 shows on hover; the bubble's shape already says who spoke. */}
            <Tooltip>
              <TooltipTrigger
                render={
                  <CopyMessageButton
                    text={message.content}
                    attachments={chips}
                    sessionId={sessionId}
                    className="chat-user-copy"
                  />
                }
              />
              <TooltipContent side="top">Copy message</TooltipContent>
            </Tooltip>
          </div>
        </div>
      ) : null}
      {message.upload ? <UploadStatus upload={message.upload} /> : null}
      {blocks.length > 0 ? (
        <div
          data-message-blocks=""
          // No prose: room above the first block so the copy never covers its header.
          className={cn(
            'relative flex w-full flex-col gap-2',
            !prose && 'pt-5',
          )}
        >
          {blocks.map((block, index) => {
            const Block = blockRenderers.get(block.tag)?.render
            return Block ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: blocks are positional and never reorder
              <Block key={index} {...block} sessionId={sessionId} />
            ) : null
          })}
          {/* No bubble left to carry the copy: it rides above the first
 block's top-right edge, in the room the padding leaves. */}
          {prose.trim() || chips.length > 0 ? null : (
            <Tooltip>
              <TooltipTrigger
                render={
                  <CopyMessageButton
                    text={message.content}
                    attachments={chips}
                    sessionId={sessionId}
                    className="chat-user-copy"
                  />
                }
              />
              <TooltipContent side="top">Copy message</TooltipContent>
            </Tooltip>
          )}
        </div>
      ) : null}
      <ForkMarks messageId={message.id} />
    </article>
  )
}

function AssistantMessage({
  message,
  sessionId,
  copyText,
  agentName,
  showHeader = true,
  revealOnMount = false,
  turnDurationMs = null,
  changedFiles,
}: {
  message: AssistantMessageType
  sessionId?: string
  copyText?: string | (() => string)
  agentName?: string
  showHeader?: boolean
  revealOnMount?: boolean
  turnDurationMs?: number | null
  changedFiles?: ChangedFile[]
}) {
  const generating = !!message.streaming
  const pictures = message.pictures ?? []
  // The prose surface mounts only once text arrives, which for a worker
  // that sends its reply in one piece is the whole reply. Decide here, when
  // the turn's row first appears, whether this list watched it being
  // produced (it appeared live, or was still empty and generating); then the
  // text is written out at reading pace instead of dropped in.
  const [watched] = useState(revealOnMount || (generating && !message.content))
  // The footer (copy, timing, changed files) waits for the prose to finish
  // writing out, so it never lands under a half-written reply.
  const [revealing, setRevealing] = useState(watched)
  const sideChat = useContext(AskInSideChatContext)
  // A turn of only function calls has no prose but still carries a copy payload (its
  // function calls) via copyText; direct renders without a list-provided
  // payload fall back to the prose gate.
  const copySource = copyText ?? (message.content || undefined)
  const quoted = sideChat?.quotedIds.has(message.id) === true
  const replyProviderId = message.provider || replyProvider(message.model)
  // A side chat's summary reply (`side_chat_summaries`): the summary card.
  const sideReplies = useContext(SideChatRepliesContext)
  if (
    sideReplies &&
    !generating &&
    message.content &&
    sideReplies.summaries.has(entryIdOfMessage(message.id))
  ) {
    return (
      <SummaryCard
        text={message.content}
        bringBackLabel={sideReplies.bringBackLabel}
        onBringBack={() => sideReplies.bringBack(message.content)}
      />
    )
  }
  return (
    <article
      className="chat-message group flex flex-col gap-2"
      data-message-role="assistant"
      data-continuation={showHeader ? undefined : ''}
    >
      {showHeader || hasMemoryChip(message.memory) || quoted ? (
        <header className="chat-agent-header flex flex-wrap items-center font-sans">
          {showHeader ? (
            <>
              {/* An agent worker names itself on the message; the harness's own
 turns do not. Fall back to the session's configured profile
 name, then to the literal "Agent" — a model id is not a name,
 since two agents can run the same model. */}
              <span className="chat-agent-name">
                {message.agent || agentName || 'Agent'}
              </span>
              {message.model ? (
                <ReplyModel
                  model={message.model}
                  providerId={replyProviderId}
                />
              ) : null}
            </>
          ) : null}
          {message.memory ? <MemoryChip memory={message.memory} /> : null}
          {quoted ? (
            <span
              className="inline-flex items-center gap-1 text-meta text-ink-faint"
              data-quoted-in-side-chat=""
            >
              <MessageSquareQuote aria-hidden className="size-4 shrink-0" />
              In side chat
            </span>
          ) : null}
        </header>
      ) : null}
      {message.content || !pictures.length ? (
        <div className="chat-prose min-w-0 pr-1">
          {message.content ? (
            <StreamingMarkdown
              content={message.content}
              streaming={generating}
              revealOnMount={watched}
              onRevealingChange={setRevealing}
            />
          ) : (
            <div className="font-sans text-body text-ink-faint thinking-shimmer">
              thinking
            </div>
          )}
        </div>
      ) : null}
      {pictures.length ? (
        <ReplyPictures pictures={pictures} sessionId={sessionId} />
      ) : null}
      {!message.streaming && !(revealing && message.content) ? (
        // A footer under a reply this list watched being written arrives
        // once the last word has landed; one under a reply from the
        // transcript was always there.
        <div
          className="chat-reply-footer-slot"
          data-arrived={watched ? '' : undefined}
        >
          <ReplyFooter
            message={message}
            copySource={copySource}
            agentName={agentName}
            turnDurationMs={turnDurationMs}
            changedFiles={changedFiles ?? []}
          />
        </div>
      ) : null}
      <ForkMarks messageId={message.id} />
    </article>
  )
}

/**
 * A side chat's summary for its conversation (chat-projects §2.3.2): a card
 * titled "Summary for the main chat", with "Bring back" and "Copy".
 */
function SummaryCard({
  text,
  bringBackLabel,
  onBringBack,
}: {
  text: string
  bringBackLabel: string
  onBringBack: () => void
}) {
  const [copied, setCopied] = useState(false)
  return (
    <article
      className="chat-message flex flex-col gap-2 rounded-xl bg-card px-3.5 py-3 ring-1 ring-card-edge"
      data-message-role="assistant"
      data-side-chat-summary=""
    >
      <header className="flex items-center gap-1.5 font-sans text-xs font-medium text-ink-faint">
        <Sparkles aria-hidden className="size-4 shrink-0" />
        Summary for the main chat
      </header>
      <div className="chat-prose min-w-0">
        <Markdown>{text}</Markdown>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <Button
          type="button"
          variant="secondary"
          size="lg"
          data-bring-back=""
          onClick={onBringBack}
        >
          <CornerDownLeft aria-hidden className="size-4 shrink-0" />
          {bringBackLabel}
        </Button>
        <Button
          type="button"
          variant="quiet"
          size="lg"
          onClick={() => {
            void copyTextToClipboard(text).then((ok) => {
              if (ok) setCopied(true)
            })
          }}
        >
          {copied ? (
            <Check aria-hidden className="size-4 shrink-0" />
          ) : (
            <Copy aria-hidden className="size-4 shrink-0" />
          )}
          {copied ? 'Copied' : 'Copy'}
        </Button>
      </div>
    </article>
  )
}

/**
 * Under a message a side chat was forked at, one line per side chat:
 * "Sidechat from here · <title>"; a click opens it (chat-projects §2.3.1).
 */
function ForkMarks({ messageId }: { messageId: string }) {
  const sideChat = useContext(AskInSideChatContext)
  const marks = sideChat?.marks?.get(messageId)
  const open = sideChat?.open
  if (!marks?.length || !open) return null
  return (
    <div className="flex w-full flex-col items-start gap-0.5">
      {marks.map((mark) => (
        <Pressable
          key={mark.id}
          data-side-chat-mark={mark.id}
          onClick={() => open(mark.id)}
          className="inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-md px-1 py-0.5 font-sans text-xs text-ink-faint hover:bg-surface-hover hover:text-ink max-sm:min-h-control-touch"
        >
          <MessagesSquare aria-hidden className="size-4 shrink-0" />
          <span className="min-w-0 truncate">
            Sidechat from here · {mark.title}
          </span>
        </Pressable>
      ))}
    </div>
  )
}

const FILE_CHIP_ICONS: [RegExp, typeof FileIcon][] = [
  [/\.(pdf|md|txt|docx?)$/i, FileText],
  [
    /\.(html?|json|jsx?|tsx?|mjs|cjs|css|ya?ml|toml|sh|py|rs|go|rb|java|kt|swift|sql)$/i,
    FileCode,
  ],
]

/** How many file chips show before the rest fold into "+N more". */
const VISIBLE_FILE_CHIPS = 2

function ChangedFileChip({
  file,
  onOpen,
}: {
  file: ChangedFile
  onOpen?: (path: string) => void
}) {
  const Icon =
    file.kind === 'delete'
      ? Trash2
      : (FILE_CHIP_ICONS.find(([pattern]) => pattern.test(file.name))?.[1] ??
        FileIcon)
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            className="chat-reply-chip"
            data-reply-file={file.path}
            data-kind={file.kind}
            onClick={() => onOpen?.(file.path)}
          >
            <Icon aria-hidden className="size-4 shrink-0 text-ink-faint" />
            <span className="chat-reply-chip__name">{file.name}</span>
            {file.additions > 0 ? (
              <span className="chat-reply-chip__stat" data-sign="plus">
                +{file.additions}
              </span>
            ) : null}
            {file.deletions > 0 ? (
              <span className="chat-reply-chip__stat" data-sign="minus">
                −{file.deletions}
              </span>
            ) : null}
          </Pressable>
        }
      />
      <TooltipContent side="top">{file.path}</TooltipContent>
    </Tooltip>
  )
}

/**
 * The line under a reply: how long the turn took and when it landed, a copy
 * button, a menu for the rarer actions, and a chip per file the turn wrote
 * (the first two, then "+N more" with the rest's totals that unfolds). All
 * of it is always on show; a reader should not have to hunt for the tools.
 */
function ReplyFooter({
  message,
  copySource,
  agentName,
  turnDurationMs,
  changedFiles,
}: {
  message: AssistantMessageType
  copySource?: string | (() => string)
  agentName?: string
  turnDurationMs: number | null
  changedFiles: ChangedFile[]
}) {
  useDateTimeFormat()
  const sideChat = useContext(AskInSideChatContext)
  const sideReplies = useContext(SideChatRepliesContext)
  const fork = sideChat?.fork
  const forkHere = fork ? () => fork(entryIdOfMessage(message.id)) : undefined
  const openFile = useOpenMessageFile()
  const [showAllFiles, setShowAllFiles] = useState(false)
  const visible = showAllFiles
    ? changedFiles
    : changedFiles.slice(0, VISIBLE_FILE_CHIPS)
  const folded = showAllFiles ? [] : changedFiles.slice(VISIBLE_FILE_CHIPS)
  const foldedAdditions = folded.reduce((n, f) => n + f.additions, 0)
  const foldedDeletions = folded.reduce((n, f) => n + f.deletions, 0)
  const open = openFile ? (path: string) => void openFile({ path }) : undefined
  return (
    <footer className="chat-reply-footer" data-reply-footer="">
      <span className="chat-reply-meta" data-reply-meta="">
        {turnDurationMs !== null ? (
          <>
            <Tooltip>
              <TooltipTrigger
                render={<span>{formatTurnDuration(turnDurationMs)}</span>}
              />
              <TooltipContent side="top">
                Time from your message to this reply
              </TooltipContent>
            </Tooltip>
            <span className="chat-reply-meta__dot" aria-hidden>
              ·
            </span>
          </>
        ) : null}
        <Tooltip>
          <TooltipTrigger
            render={<span>{formatReplyClock(message.createdAt)}</span>}
          />
          <TooltipContent side="top">When the reply landed</TooltipContent>
        </Tooltip>
      </span>
      {copySource !== undefined ? (
        <Tooltip>
          <TooltipTrigger
            render={<CopyMessageButton text={copySource} label="Copy reply" />}
          />
          <TooltipContent side="top">Copy reply</TooltipContent>
        </Tooltip>
      ) : null}
      {forkHere ? (
        // Next to Copy on wide screens; in the menu on phones (§2.3.1).
        <IconButton
          label="Side chat"
          tooltipSide="top"
          size="sm"
          data-message-action="side-chat"
          className="relative max-sm:hidden"
          onClick={forkHere}
        >
          <MessagesSquare className="size-4 shrink-0" aria-hidden />
        </IconButton>
      ) : null}
      {sideReplies && message.content ? (
        <Button
          type="button"
          variant="quiet"
          size="xs"
          data-bring-back=""
          className="max-sm:h-control-touch"
          onClick={() => sideReplies.bringBack(message.content)}
        >
          <CornerDownLeft className="size-4 shrink-0" aria-hidden />
          {sideReplies.bringBackLabel}
        </Button>
      ) : null}
      <DropdownMenu>
        <Tooltip>
          <TooltipTrigger
            render={
              <DropdownMenuTrigger
                render={
                  <Pressable className="chat-message-action relative flex size-12 shrink-0 cursor-pointer items-center justify-center text-ink-ghost hover:text-ink sm:size-5" />
                }
                aria-label="More reply actions"
                data-message-action="more"
              >
                <Ellipsis className="size-4 shrink-0" aria-hidden />
              </DropdownMenuTrigger>
            }
          />
          <TooltipContent side="top">More</TooltipContent>
        </Tooltip>
        <ChatMenuContent align="start" sideOffset={6} className="min-w-52">
          {forkHere ? (
            <ChatMenuItem className="sm:hidden" onClick={forkHere}>
              <MessagesSquare aria-hidden />
              Side chat
            </ChatMenuItem>
          ) : null}
          {sideChat && message.content ? (
            <ChatMenuItem
              onClick={() =>
                sideChat.ask({
                  messageId: message.id,
                  text: message.content,
                  agent: message.agent || agentName,
                })
              }
            >
              <MessageSquareQuote aria-hidden />
              Ask about this in side chat
            </ChatMenuItem>
          ) : null}
          <ChatMenuItem onClick={() => downloadReply(message)}>
            <Download aria-hidden />
            Download as Markdown
          </ChatMenuItem>
        </ChatMenuContent>
      </DropdownMenu>
      {visible.map((file) => (
        <ChangedFileChip key={file.path} file={file} onOpen={open} />
      ))}
      {folded.length > 0 ? (
        <Tooltip>
          <TooltipTrigger
            render={
              <Pressable
                className="chat-reply-chip"
                data-reply-more-files={folded.length}
                onClick={() => setShowAllFiles(true)}
              >
                <FileIcon
                  aria-hidden
                  className="size-4 shrink-0 text-ink-faint"
                />
                <span className="chat-reply-chip__name">
                  +{folded.length} more
                </span>
                {foldedAdditions > 0 ? (
                  <span className="chat-reply-chip__stat" data-sign="plus">
                    +{foldedAdditions}
                  </span>
                ) : null}
                {foldedDeletions > 0 ? (
                  <span className="chat-reply-chip__stat" data-sign="minus">
                    −{foldedDeletions}
                  </span>
                ) : null}
              </Pressable>
            }
          />
          <TooltipContent side="top">
            {folded.map((f) => f.path).join('\n')}
          </TooltipContent>
        </Tooltip>
      ) : null}
    </footer>
  )
}

const STREAMING_BLOCK_BURST_LIMIT = 3
const STREAMING_BLOCK_CHARACTER_LIMIT = 480

/**
 * Markdown can change the meaning of text that arrived earlier (for example,
 * when a closing fence completes a code block). Animating individual words
 * would therefore require splitting or replacing ReactMarkdown's DOM. Keep
 * existing nodes untouched and animate only genuinely appended top-level
 * blocks. Large snapshots stay immediate so reconnects and fast providers do
 * not build a visual queue behind the real transcript.
 */
export function shouldAnimateStreamingBlockBurst(
  blockCount: number,
  characterCount: number,
  reducedMotion: boolean,
): boolean {
  return (
    !reducedMotion &&
    blockCount > 0 &&
    blockCount <= STREAMING_BLOCK_BURST_LIMIT &&
    characterCount <= STREAMING_BLOCK_CHARACTER_LIMIT
  )
}

function StreamingMarkdown({
  content,
  streaming,
  revealOnMount = false,
  onRevealingChange,
}: {
  content: string
  streaming: boolean
  revealOnMount?: boolean
  /** Told when the paced prefix starts and stops trailing the content. */
  onRevealingChange?: (revealing: boolean) => void
}) {
  const surfaceRef = useRef<HTMLDivElement>(null)
  const reducedMotion = useMediaQuery('(prefers-reduced-motion: reduce)')
  // Tokens arrive in bursts; the reader sees one steady pace instead. A
  // reply that landed whole is written out the same way.
  const { text: shown, revealing } = useSmoothText(
    content,
    streaming,
    reducedMotion,
    revealOnMount,
  )
  // Still being written out, whether tokens are arriving or not.
  const live = streaming || revealing

  useEffect(() => {
    onRevealingChange?.(revealing)
  }, [revealing, onRevealingChange])

  useEffect(() => {
    const surface = surfaceRef.current
    if (!live || !surface || typeof MutationObserver === 'undefined') {
      return
    }

    const markdownRoot = surface.firstElementChild
    if (!(markdownRoot instanceof HTMLElement)) return

    const observer = new MutationObserver((records) => {
      const appendedBlockSet = new Set<HTMLElement>()
      for (const record of records) {
        // Text appended to an existing paragraph remains instant. Only a new
        // semantic Markdown block receives motion, so old prose never fades or
        // becomes temporarily unselectable again.
        if (record.target !== markdownRoot || record.removedNodes.length > 0) {
          continue
        }
        for (const node of record.addedNodes) {
          if (node instanceof HTMLElement) appendedBlockSet.add(node)
        }
      }

      const appendedBlocks = [...appendedBlockSet]
      const topLevelBlocks = [...markdownRoot.children]
      const firstAppendIndex = topLevelBlocks.findIndex((block) =>
        appendedBlockSet.has(block as HTMLElement),
      )
      const isAppendedSuffix =
        firstAppendIndex >= 0 &&
        topLevelBlocks
          .slice(firstAppendIndex)
          .every((block) => appendedBlockSet.has(block as HTMLElement))

      const reducedMotion = window.matchMedia?.(
        '(prefers-reduced-motion: reduce)',
      ).matches
      const characterCount = appendedBlocks.reduce(
        (count, block) => count + (block.textContent?.length ?? 0),
        0,
      )
      if (
        !isAppendedSuffix ||
        !shouldAnimateStreamingBlockBurst(
          appendedBlocks.length,
          characterCount,
          !!reducedMotion,
        )
      ) {
        return
      }

      for (const block of appendedBlocks) {
        block.classList.add('assistant-stream-appended-block')
        const clearMotionClass = () => {
          block.classList.remove('assistant-stream-appended-block')
          block.removeEventListener('animationend', clearMotionClass)
          block.removeEventListener('animationcancel', clearMotionClass)
        }
        block.addEventListener('animationend', clearMotionClass, { once: true })
        block.addEventListener('animationcancel', clearMotionClass, {
          once: true,
        })
      }
    })

    observer.observe(markdownRoot, { childList: true })
    return () => observer.disconnect()
  }, [live])

  return (
    <div
      ref={surfaceRef}
      className={
        streaming && shouldAnimateStreamingBlockBurst(1, content.length, false)
          ? 'assistant-stream-surface is-entering'
          : undefined
      }
      data-assistant-stream-surface=""
      data-streaming={live || undefined}
    >
      <Markdown
        streaming={live}
        className="max-sm:[&_ol]:text-base max-sm:[&_p]:text-base max-sm:[&_ul]:text-base"
      >
        {shown}
      </Markdown>
    </div>
  )
}

/**
 * The provider that served a reply, from its model id's first segment
 * (`openrouter/aion-labs/aion-3.5` → `openrouter`), so the reply wears that
 * provider's logo rather than a letter tile. `null` for a bare model id.
 */
/**
 * Who answered, in the header: the model's name, the provider that served
 * it and how it is paid for; the raw id stays in the tooltip.
 */
function ReplyModel({
  model,
  providerId,
}: {
  model: string
  providerId: string | null
}) {
  const provider = providerId ? rememberedProvider(providerId) : undefined
  const providerLabel = providerName(providerId, provider?.display_name)
  // A reply records no account: the one in use now may not be the one that
  // answered (the chat or the global account changed since), so a past
  // reply names its provider and how it is paid for, never an account.
  const account = null
  const name = formatModelLabel(replyModelName(model, providerId))
  const title = modelIdentityTitle({
    modelLabel: name,
    providerLabel,
    kind: connectionKindOf(providerId, provider),
    account,
  })
  return (
    <span className="chat-agent-model" title={`${title}\n${model}`}>
      <ModelMark
        modelId={model}
        modelLabel={name}
        providerId={providerId}
        providerIconSvg={provider?.icon_svg}
        providerLabel={providerLabel ?? name}
      />
      <Badge>
        <span className="truncate">{name}</span>
      </Badge>
      <ModelDetailsPopover
        modelId={model}
        modelLabel={name}
        providerId={providerId}
        providerLabel={providerLabel}
        provider={provider}
        account={account}
        align="start"
        className="-my-1 min-w-0"
      >
        <ModelIdentityMeta
          providerId={providerId}
          providerLabel={providerLabel}
          provider={provider}
          account={account}
          className="text-meta"
        />
      </ModelDetailsPopover>
    </span>
  )
}

/** The model half of a reply's model id (`openrouter/aion-labs/aion-3.5` →
 *  `aion-3.5`, `openai-codex::gpt-5` → `gpt-5`). */
export function replyModelName(
  model: string,
  providerId: string | null,
): string {
  const keyed = model.split(CATALOG_MODEL_KEY_SEP)
  const bare =
    keyed.length > 1 ? keyed.slice(1).join(CATALOG_MODEL_KEY_SEP) : model
  const withoutProvider =
    providerId && bare.startsWith(`${providerId}/`)
      ? bare.slice(providerId.length + 1)
      : bare
  return withoutProvider.split('/').at(-1) || withoutProvider
}

export function replyProvider(model: string | null | undefined): string | null {
  // A catalog key (`anthropic::claude-…`) names its provider before the `::`.
  const keyed = model?.indexOf(CATALOG_MODEL_KEY_SEP) ?? -1
  if (model && keyed > 0) return model.slice(0, keyed)
  const slash = model?.indexOf('/') ?? -1
  return model && slash > 0 ? model.slice(0, slash) : null
}
