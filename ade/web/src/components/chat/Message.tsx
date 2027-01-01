import {
  Check,
  ChevronRight,
  Copy,
  CornerDownLeft,
  Eye,
  MessageSquareQuote,
  MessagesSquare,
  Pencil,
  RefreshCw,
  Sparkles,
  TextCursorInput,
} from '@iii-workers/icons'
import {
  type ReactNode,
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
import { AskCard } from '@/components/permissions/AskCard'
import type { FilesystemAccessAction } from '@/components/permissions/FilesystemAccessPrompt'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { Chip } from '@/components/ui/Chip'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import { markChips } from '@/lib/attachments/chip-marks'
import { isOffset } from '@/lib/attachments/placement'
import { copyPromptWithAttachments } from '@/lib/attachments/prompt-clipboard'
import {
  AskInSideChatContext,
  isSummaryPrompt,
  SideChatQuotesContext,
  SideChatRepliesContext,
  splitQuotedMessage,
} from '@/lib/chat-aside'
import { copyTextToClipboard } from '@/lib/clipboard'
import { FileMessageContext } from '@/lib/file-navigation'
import { BUILT_IN_CATALOG, harnessEntry } from '@/lib/harnesses'
import { chipsDrawnIn, Markdown } from '@/lib/markdown'
import { splitMessageBlocks } from '@/lib/message-blocks'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { invocationCommand, parseSlashInvocations } from '@/lib/slash-commands'
import { JsonHighlight } from '@/lib/syntax'
import { type ChangedFile, formatReplyClock } from '@/lib/turn-summary'
import { useExtMessageBlockRenderers } from '@/lib/ui-slots'
import type {
  AssistantMessage as AssistantMessageType,
  Message as MessageType,
  SubagentAppearance,
  SystemMessage as SystemMessageType,
  UserMessage as UserMessageType,
} from '@/types/chat'
import { BackgroundCallAttachment } from './background/BackgroundCallAttachment'
import { ChatSheetBody, ChatSheetContent, ChatSheetHeader } from './ChatSheet'
import { CopyMessageButton } from './CopyMessageButton'
import { HarnessMark } from './HarnessMark'
import { hasMemoryChip, MemoryChip } from './MemoryChip'
import {
  MessageMenu,
  selectWords,
  useMessageActions,
  useMessageMenu,
} from './MessageMenu'
import { ReplyPictures } from './MessagePicture'
import { PlacedChipsContext } from './PlacedChips'
import { ReplyFoot, type ReplyFootKind } from './ReplyFoot'
import { ReplyHarnessContext } from './reply-harness'
import { SentAttachments } from './SentAttachments'
import { SystemNotice } from './SystemNotice'
import { ThoughtMessage } from './ThoughtMessage'
import { UploadStatus } from './UploadStatus'
import { useSmoothText } from './use-smooth-text'
import './streaming-message.css'
import { takeComposerHandoff } from './composer-handoff'
import { SUBAGENT_ICON_COMPONENTS } from './subagent-icons'
import './conversation-design.css'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { cn } from '@/lib/utils'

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
  /** `part`: words said on the way to the answer, which has the foot. */
  foot?: ReplyFootKind
  /**
   * The conversation's session id, for chips whose original bytes live in
   * that session's attachment store. Absent on surfaces with no live session
   * (showcase, fixtures), where the chips stay display-only.
   */
  sessionId?: string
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
  foot,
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
          foot={foot}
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
      const card = (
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
      return message.functionId === 'harness::ask' ? (
        <AskCard message={message}>{card}</AskCard>
      ) : (
        card
      )
    }
    case 'system':
      return message.kind === 'harness-switch' && message.harnessSwitch ? (
        <HarnessSwitchDivider
          from={message.harnessSwitch.from}
          to={message.harnessSwitch.to}
        />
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
 * The compaction marker: where the older turns became a summary. A phase-3
 * record (chat-projects contract C) reads its sentence, which names a project
 * in its own case: "Auto-compacted at 160k · 161k → 34k tokens · acme-web
 * rule". An older record reads "Compacted · 1,200 tokens". The line opens
 * what the agent keeps.
 */
function CompactionMarker({ message }: { message: SystemMessageType }) {
  const [open, setOpen] = useState(false)
  const tokens = message.tokensBefore ?? 0
  const summary = message.summaryText ?? ''
  const facts = message.compaction
  const words = facts ? (
    <span data-compaction-marker="">{message.content}</span>
  ) : (
    <>
      <span>Compacted</span>
      {tokens > 0 ? (
        <>
          <span aria-hidden>·</span>
          <span>{tokens.toLocaleString()} tokens</span>
        </>
      ) : null}
    </>
  )
  if (!summary) {
    return (
      <article data-compaction-trigger={facts?.trigger}>
        <div className="chat-divider">
          <span className="chat-divider__words tabular-nums">{words}</span>
        </div>
      </article>
    )
  }
  return (
    <article data-compaction-trigger={facts?.trigger}>
      <Pressable
        className="chat-divider chat-divider--button"
        aria-haspopup="dialog"
        onClick={() => setOpen(true)}
      >
        <span className="chat-divider__words tabular-nums">
          {words}
          <span className="sr-only">show summary</span>
          <ChevronRight aria-hidden className="size-4 shrink-0" />
        </span>
      </Pressable>
      <Dialog open={open} onOpenChange={setOpen}>
        <ChatSheetContent width="lg">
          <ChatSheetHeader
            title="What the agent keeps"
            subtitle={
              facts
                ? message.content
                : `Compacted${tokens > 0 ? ` · ${tokens.toLocaleString()} tokens` : ''}`
            }
          />
          <ChatSheetBody className="chat-prose border-t border-edge pt-4 pb-5">
            <Markdown>{summary}</Markdown>
          </ChatSheetBody>
        </ChatSheetContent>
      </Dialog>
    </article>
  )
}

/** Where a conversation moved to another harness, named from the catalogue
 * (a harness it lacks reads as its id). */
function HarnessSwitchDivider({ from, to }: { from: string; to: string }) {
  const catalog = useContext(ReplyHarnessContext)?.catalog ?? BUILT_IN_CATALOG
  const left = harnessEntry(catalog, from)
  const entered = harnessEntry(catalog, to)
  const label = `Switched from ${left.name} to ${entered.name}`
  return (
    // biome-ignore lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: a static, non-focusable separator that carries its label text, which an <hr> cannot hold
    <div
      // biome-ignore lint/a11y/useAriaPropsForRole: aria-valuenow is required of a focusable separator only
      role="separator"
      aria-label={label}
      data-harness-switch=""
      className="chat-divider"
    >
      <span className="chat-divider__words">
        <HarnessMark harness={left} className="size-4" />
        <span>{label}</span>
        <HarnessMark harness={entered} className="size-4" />
      </span>
    </div>
  )
}

export { parseNotification } from '@/components/observer-activity/model'
export { replyModelName, replyProvider } from './ReplyFoot'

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
      <TaskLabel icon={<Eye aria-hidden />}>Observer · reaction task</TaskLabel>
      <div className="chat-prose chat-task-words">
        <Markdown>{message.content}</Markdown>
        {event ? (
          <details className="mt-2 group">
            <summary className="flex min-h-control-lg cursor-pointer list-none items-center gap-1.5 text-body text-ink-faint transition-colors select-none hover:text-ink pointer-coarse:min-h-control-touch">
              firing event
              {hint ? ` · ${hint}` : ''} · show json
              <ChevronRight
                aria-hidden
                className="size-4 shrink-0 transition-transform group-open:rotate-90"
              />
            </summary>
            <div className="mt-1 max-h-64 overflow-auto rounded-lg border border-edge">
              <JsonHighlight code={event.json} wrap />
            </div>
          </details>
        ) : null}
      </div>
    </article>
  )
}

/** Who wrote a message no person typed: an icon and a quiet line above it. */
function TaskLabel({
  icon,
  children,
}: {
  icon: ReactNode
  children: ReactNode
}) {
  return (
    <header className="flex items-center gap-2.5 font-sans text-sm text-ink-faint [&_svg]:size-4 [&_svg]:shrink-0">
      {icon}
      {children}
    </header>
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
      <TaskLabel icon={<RefreshCw aria-hidden />}>
        Validator · corrective prompt
      </TaskLabel>
      <div className="chat-prose chat-task-words">
        <Markdown>{message.content}</Markdown>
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
      <div className="overflow-hidden rounded-xl border border-edge bg-card">
        <header className="flex min-w-0 items-center gap-2.5 border-b border-edge px-3.5 py-2.5 font-sans text-sm">
          <AgentIcon aria-hidden className="size-4 shrink-0 text-ink-faint" />
          <span
            className="min-w-0 truncate font-semibold text-ink"
            title={title}
          >
            {title}
          </span>
          <Chip>Sub-agent</Chip>
          {context?.model ? (
            <span
              className="ml-auto min-w-0 truncate font-mono text-xs text-ink-faint"
              title={context.model}
            >
              {context.model}
            </span>
          ) : null}
        </header>
        <div className="chat-prose px-3.5 py-3 break-words">
          <Markdown>{message.content}</Markdown>
        </div>
      </div>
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
  const { longPress, ...menu } = useMessageMenu()
  const actions = useMessageActions()
  // A quote's card and a worker's blocks are not words to change.
  const edit = quoted || blocks.length > 0 ? undefined : actions.edit
  // The summary prompt `harness::side-chat::summarize` sent: one quiet line.
  if (sideReplies && isSummaryPrompt(message.content)) {
    return (
      <article
        className="chat-message flex justify-end"
        data-message-role="user"
        data-summary-prompt=""
      >
        <span className="inline-flex items-center gap-1.5 font-sans text-body text-ink-faint">
          <Sparkles aria-hidden className="size-4 shrink-0" />
          Asked for a summary
        </span>
      </article>
    )
  }
  const tools = (
    <div className="chat-message-aside-actions" data-user-actions="">
      <Tooltip>
        <TooltipTrigger
          render={
            <CopyMessageButton
              text={message.content}
              attachments={chips}
              sessionId={sessionId}
            />
          }
        />
        <TooltipContent side="top">Copy message</TooltipContent>
      </Tooltip>
      <MessageMenu
        label="More message actions"
        title="Your message"
        detail={formatReplyClock(message.createdAt)}
        tooltip="More"
        {...menu}
        actions={[
          {
            id: 'copy',
            label: 'Copy',
            icon: <Copy aria-hidden />,
            run: () => {
              if (chips.length > 0) {
                copyPromptWithAttachments(message.content, chips, sessionId)
              } else void copyTextToClipboard(message.content)
            },
          },
          ...(prose.trim()
            ? [
                {
                  id: 'select-text',
                  label: 'Select text',
                  icon: <TextCursorInput aria-hidden />,
                  run: () => selectWords(bubbleRef.current),
                  afterClose: true,
                  touch: true,
                },
              ]
            : []),
          ...(edit
            ? [
                {
                  id: 'edit',
                  label: 'Edit and resend',
                  icon: <Pencil aria-hidden />,
                  run: () => edit(message),
                  afterClose: true,
                  group: true,
                },
              ]
            : []),
        ]}
      />
    </div>
  )
  return (
    <article
      className="chat-message group flex flex-col items-end"
      data-message-role="user"
      data-long-press=""
      {...longPress}
    >
      {quoted && sideQuotes ? (
        <Pressable
          onClick={() => sideQuotes.jump(quoted.quote)}
          aria-label="Show the quoted message"
          title="Show the quoted message"
          className="chat-user-width flex flex-col gap-0.5 rounded-lg border border-edge bg-card px-3.5 py-2.5 text-left hover:bg-surface-hover"
        >
          <span className="flex items-center gap-1.5 text-body text-ink-faint">
            <MessageSquareQuote aria-hidden className="size-4 shrink-0" />
            Quoted · {quoted.quote.agent || 'Agent'}
          </span>
          <span className="line-clamp-3 text-sm text-ink-faint">
            {quoted.quote.text}
          </span>
        </Pressable>
      ) : null}
      {prose.trim() ? (
        <div className="chat-user-row">
          <div className="chat-user-bubble-wrap">
            <div
              ref={bubbleRef}
              className="chat-user-bubble chat-prose break-words"
            >
              <PlacedChipsContext.Provider value={placedChips}>
                <Markdown>{prose}</Markdown>
              </PlacedChipsContext.Provider>
            </div>
            {tools}
          </div>
        </div>
      ) : null}
      {/* What stands nowhere in the words goes under them. */}
      {above.length > 0 ? (
        <div className="chat-user-row">
          <div className="chat-user-bubble-wrap">
            <SentAttachments
              attachments={above}
              sessionId={sessionId}
              pendingIds={pendingIds}
            />
            {prose.trim() ? null : tools}
          </div>
        </div>
      ) : null}
      {message.upload ? <UploadStatus upload={message.upload} /> : null}
      {blocks.length > 0 ? (
        <div
          data-message-blocks=""
          // No words: room above the first block so the copy never covers its header.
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
          {prose.trim() || above.length > 0 ? null : tools}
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
  foot = 'full',
}: {
  message: AssistantMessageType
  sessionId?: string
  copyText?: string | (() => string)
  agentName?: string
  showHeader?: boolean
  revealOnMount?: boolean
  turnDurationMs?: number | null
  changedFiles?: ChangedFile[]
  foot?: ReplyFootKind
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
  const settled = !message.streaming && !(revealing && message.content)
  const wordsRef = useRef<HTMLDivElement>(null)
  const { longPress, ...menu } = useMessageMenu(settled)
  // The foot says which harness and model answered. A name goes above the
  // words only when there is one to tell apart: an agent profile's.
  const name = showHeader ? agentName : undefined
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
      className="chat-message group flex flex-col"
      data-message-role="assistant"
      data-continuation={showHeader ? undefined : ''}
      data-long-press={settled ? '' : undefined}
      {...longPress}
    >
      {name || hasMemoryChip(message.memory) || quoted ? (
        <header className="chat-agent-header flex flex-wrap items-center font-sans">
          {name ? <span className="chat-agent-name">{name}</span> : null}
          {message.memory ? <MemoryChip memory={message.memory} /> : null}
          {quoted ? (
            <span
              className="inline-flex items-center gap-1.5 text-body text-ink-faint"
              data-quoted-in-side-chat=""
            >
              <MessageSquareQuote aria-hidden className="size-4 shrink-0" />
              In side chat
            </span>
          ) : null}
        </header>
      ) : null}
      {message.content || !pictures.length ? (
        <div ref={wordsRef} className="chat-prose min-w-0">
          {message.content ? (
            <StreamingMarkdown
              content={message.content}
              streaming={generating}
              revealOnMount={watched}
              onRevealingChange={setRevealing}
            />
          ) : (
            <div className="font-sans text-sm text-ink-faint thinking-shimmer">
              thinking
            </div>
          )}
        </div>
      ) : null}
      {pictures.length ? (
        <ReplyPictures pictures={pictures} sessionId={sessionId} />
      ) : null}
      {settled ? (
        // A foot under a reply this list watched being written arrives
        // once the last word has landed; one under a reply from the
        // transcript was always there.
        <div
          className="chat-reply-footer-slot"
          data-arrived={watched && foot === 'full' ? '' : undefined}
          data-foot={foot}
        >
          <ReplyFoot
            message={message}
            copySource={copySource}
            agentName={agentName}
            turnDurationMs={turnDurationMs}
            changedFiles={changedFiles ?? []}
            menu={menu}
            words={wordsRef}
            kind={foot}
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
      className="chat-message flex flex-col gap-2 rounded-lg border border-edge bg-card px-3.5 py-3"
      data-message-role="assistant"
      data-side-chat-summary=""
    >
      <header className="flex items-center gap-2 font-sans text-body font-medium text-ink-faint">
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
    <div className="flex w-full flex-col items-start">
      {marks.map((mark) => (
        <Pressable
          key={mark.id}
          data-side-chat-mark={mark.id}
          onClick={() => open(mark.id)}
          className="chat-quiet-row"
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
      <Markdown streaming={live}>{shown}</Markdown>
    </div>
  )
}
