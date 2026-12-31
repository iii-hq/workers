import { ArrowDown, ChevronDown } from '@iii-workers/icons'
import { useVirtualizer } from '@tanstack/react-virtual'
import { AnimatePresence, motion } from 'motion/react'
import {
  type CSSProperties,
  Fragment,
  forwardRef,
  type ReactNode,
  type Ref,
  type SyntheticEvent,
  type TouchEvent,
  type UIEvent,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type WheelEvent,
} from 'react'
import { flushSync } from 'react-dom'
import { callFailed } from '@/components/function-call/call-failed'
import { resultEnvelope } from '@/components/function-call/FunctionCallCard'
import {
  isObserveCall,
  ObserveRunCard,
} from '@/components/function-call/ObserveRunCard'
import {
  firstRendered,
  rawRedactor,
  useFunctionCallRenderers,
} from '@/components/function-call/renderer-registry'
import {
  collapsedTimelineActivities,
  type TimelineActivityGroupRow,
  timelineActivityPresentationKey,
} from '@/components/observer-activity/grouping'
import {
  type ObserverRegistration,
  observerDisplayName,
  registrationFromCall,
  registrationFromRow,
} from '@/components/observer-activity/model'
import { isChromiumMissingCall } from '@/components/onboarding/ChromiumMissingAction'
import type { FilesystemAccessAction } from '@/components/permissions/FilesystemAccessPrompt'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ImageViewer } from '@/components/ui/ImageViewer'
import { JumpPill } from '@/components/ui/JumpPill'
import { ObserverIcon } from '@/components/ui/ObserverIcon'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { leavesOut, useChatDetail } from '@/lib/chat-detail'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { useFoldUpdates } from '@/lib/fold-updates'
import {
  assistantCopyText,
  functionCallsByAssistant,
} from '@/lib/function-call-copy'
import {
  entryIdOfMessage,
  notificationBindingId,
  observerFiredName,
} from '@/lib/sessions/entry-mapper'
import {
  assistantHeaderIds,
  changedFilesFromCalls,
  turnDurationMs,
} from '@/lib/turn-summary'
import { cn } from '@/lib/utils'
import type {
  Conversation,
  FunctionCallMessage,
  Message as MessageType,
} from '@/types/chat'
import { useLiveBackgroundCalls } from './background/background-store'
import { timelineRows, withWholeBatchKeys } from './batch-keys'
import { ConversationSkeleton } from './ConversationSkeleton'
import { withChecklistMarkers } from './checklist/checklist'
import { hasComposerHandoff } from './composer-handoff'
import type { WorktreePickerOptions } from './DirectoryPicker'
import { callFactsReader, needsResult, stepsLabel } from './detail-level'
import { EmptyState, type EmptyStateProps } from './EmptyState'
import { FoldLine } from './FoldLine'
import { imageZoomTarget } from './image-zoom-target'
import { Message, type SpawnTaskContext } from './Message'
import { ModelWaitingIndicator } from './ModelWaitingIndicator'
import {
  type OffscreenQuestions,
  type QuestionJumps,
  questionCardNode,
  useOffscreenQuestions,
} from './question-jump'
import { TimelineActivityTrail } from './TimelineActivityTrail'
import {
  nextTailScrollTop,
  type PrependScrollMetrics,
  scrollTopAfterPrepend,
  TAIL_GLIDE_SETTLE_DISTANCE_PX,
  TAIL_REARM_DISTANCE_PX,
  type TailGlideWrite,
  type TailScrollState,
  tailDistanceFromBottom,
  tailScrollTarget,
  tailStateAfterScroll,
  wasTailGlideOverridden,
} from './tail-scroll'
import {
  agentMovedPast,
  estimateRowSlot,
  type FlatTimelineRow,
  flattenTimelineRows,
  isHistoryPrepend,
  isLiveRow,
  isObserverFireRow,
  isProseRow,
  measureRowSlot,
  observeNonEmptyRect,
  rowEntryIds,
  rowIndexByEntryId,
  rowSlot,
  rowsWithSpacers,
  topLevelRowKey,
  useSelectedRowKeys,
  WINDOW_MIN_ROWS,
  WINDOW_OVERSCAN_ROWS,
  windowedRowIndexes,
} from './transcript-window'
import { createTurnFolds, type Fold } from './turn-folds'
import type { TurnVisualPhase } from './turn-visual-state'
import { createUpdateFolds } from './update-folds'
import { useDetailLevel } from './use-detail-level'
import { useFolds } from './use-folds'
import { useOlderHold, useQuestionAbove } from './use-older-pages'
import {
  ARRIVE_MS,
  isOpening,
  revealInList,
  scrollsUpInside,
  useToolList,
} from './use-tool-list'
import './chat-motion.css'
import './tool-group.css'

interface MessageListProps {
  messages: MessageType[]
  /**
   * False while an existing conversation is still loading its durable
   * transcript. Initializing content stays pinned instantly until this flips,
   * so opening a chat never glides through a partial history.
   */
  transcriptHydrated?: boolean
  /** Show the model-waiting indicator at the bottom while the agent is
 between visible outputs (after submit, or between fcall-end and the
 next turn's first token). */
  isThinking?: boolean
  /** Under-the-hood context shown in the waiting indicator (e.g. "dispatching
 zai::glm-5.2" or the session's status_reason). Falls back to "thinking…"
 when absent. */
  thinkingDetail?: string
  /** The chat waits on the person (an open question card), not a model:
   the indicator holds still and shows no elapsed clock. */
  waitingOnPerson?: boolean
  /** Current protocol-derived phase; presence animations never own this. */
  turnVisualPhase?: TurnVisualPhase
  /** User message that began the active turn; keeps elapsed time across gaps. */
  turnKey?: string
  density?: 'route' | 'dock'
  /** Rendered at the top of the transcript scroller, above the messages, so
 it scrolls away with them instead of unmounting. When given it replaces
 the `EmptyState` on an empty transcript (landing demo); `null` asks for
 nothing there (a side chat, whose fork strip says what it is). */
  header?: ReactNode
  /** Who started the chat, when no person did: said where it begins. */
  startedBy?: string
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
  /** Open the model/provider picker from the empty provider state. */
  onConfigureProvider?: () => void
  /** The chat's harness brings its own model list (not iii's): the empty
   *  state then never asks for an iii provider. */
  ownModelList?: boolean
  /** Current child-session identity shown by direct spawn seed messages. */
  spawnContext?: SpawnTaskContext
  /** Session agent profile name shown on assistant message headers. */
  agentName?: string
  /**
   * The conversation's session id, handed to user-message chips so a stored
   * attachment can be downloaded. Optional: showcase and fixture surfaces
   * have no session store behind them.
   */
  sessionId?: string
  workingDir?: string | null
  onWorkingDirChange?: (next: string) => void
  workingDirError?: string | null
  defaultWorkingDir?: string | null
  worktreePicker?: WorktreePickerOptions
  /**
   * Render every function-call card (and group) already expanded. Off in the
   * product, where a turn's calls collapse to one line each; on for showcase
   * surfaces whose whole point is the result renderers.
   */
  defaultOpenCalls?: boolean
  /**
   * Whether a finished turn's steps go behind one line ("Worked for 9s"), and
   * replaced updates behind another where the setting says so. Off
   * where the steps are what is shown, as with `defaultOpenCalls`.
   */
  foldTurns?: boolean
  /** Observer rows by observer id, for observer-fired card detail. */
  observersById?: ReadonlyMap<string, SessionObserverInfo>
  /**
   * External landing request (trace → "go to message"): once this row's node
   * exists, the list centers it, flashes it, and calls
   * `onFocusMessageHandled` so the owner can consume the request. A target
   * hidden behind a collapsed activity group is revealed first.
   */
  focusMessageId?: string | null
  onFocusMessageHandled?: () => void
  /**
   * Question cards (`harness::ask`) that still wait on the person, as
   * message ids, oldest first. Their rows stay mounted, and the list
   * reports which are out of view (`onQuestionsOffscreen`).
   */
  awaitingQuestionIds?: readonly string[]
  /**
   * Called when the waiting cards out of view change, with the jumps that
   * centre a card and focus its first answer control: `next` walks the
   * waiting cards in order (wrapping), `jumpTo` lands on one. The owner
   * shows the notice (by the composer, not over the transcript).
   */
  onQuestionsOffscreen?: (
    offscreen: OffscreenQuestions,
    jumps: QuestionJumps,
  ) => void
  /**
   * Where the loaded window ends at the top (`Conversation.history`). Drives
   * the status row above the first message and the upward infinite scroll:
   * while `hasMore`, a sentinel entering the viewport asks `onLoadOlder` for
   * the page above. Absent on surfaces that hold the whole transcript.
   */
  history?: Conversation['history']
  onLoadOlder?: () => void
  /**
   * Fetch whole entries for placeholder calls a paged read left behind, so a
   * group can show them when expanded, a single card can show them when
   * opened, or a renderer that wants the call visible while collapsed can
   * draw it. May resolve to whether the read succeeded, so an open card can
   * show a failure instead of a skeleton.
   */
  onLoadActivityEntries?: (entryIds: string[]) => Promise<boolean> | undefined
  /**
   * Open the side panel's Observers section. Given, a run of observer events
   * shows as an eye and a count that opens it, not an inline group.
   */
  onShowObservers?: () => void
}

const ACTIVITY_RESULT_DWELL_MS = 250
const NO_QUESTIONS: readonly string[] = []
const NO_FOLDS: readonly Fold[] = []

/**
 * How far above the viewport the top sentinel counts as "reached". A page is
 * requested before the reader hits the edge, so the row they are heading for
 * is usually there by the time they arrive.
 */
const OLDER_PAGE_ROOT_MARGIN = '600px 0px 0px 0px'
/** No content resize for this long after hydration = the open has settled. */
const OPEN_SETTLE_QUIET_MS = 120
/** Reveal no later than this after hydration, settled or not. */
const OPEN_SETTLE_MAX_MS = 800
/** How long a landed row flashes (chat-projects §1.3.6). */
const JUMP_FLASH_MS = 1200
/** How long after a jump to the latest message the tail is pinned by direct
 *  writes while the rows it landed on mount and measure. */
const JUMP_LANDING_MS = 600

/** A fast open shows nothing rather than a flash of the loading line. */
const OPEN_INDICATOR_DELAY_MS = 150
const HISTORY_EDGE_BUTTON_CLASS =
  'cursor-pointer underline decoration-dotted underline-offset-2 hover:text-ink'

/**
 * Transcript entry ids a placeholder row needs fetched: its own entry and,
 * when the read named it, the result entry. A fallback row whose id IS the
 * result entry asks for that one entry.
 */
export function unloadedEntryIds(
  rows: readonly FunctionCallMessage[],
): string[] {
  const ids = new Set<string>()
  for (const row of rows) {
    if (!row.unloaded) continue
    ids.add(entryIdOfMessage(row.id))
    if (row.resultEntryId) ids.add(row.resultEntryId)
  }
  return [...ids]
}

/**
 * Keys whose rows were appended live since the last commit: only those get
 * the appear animation. A key is live when it is new AND sits after the
 * newest previously known key that still exists. Anything new BEFORE that
 * anchor was inserted into history: an older page prepended by the reader
 * scrolling up, or a placeholder swapped for its whole entry. Animating
 * those made every page-up look like a burst of fresh messages.
 */
export function liveAppendedKeys(
  previousKeys: readonly string[],
  keys: readonly string[],
): Set<string> {
  const known = new Set(previousKeys)
  let anchor = -1
  for (let i = previousKeys.length - 1; i >= 0 && anchor === -1; i--) {
    anchor = keys.indexOf(previousKeys[i])
  }
  return new Set(keys.filter((key, index) => index > anchor && !known.has(key)))
}

function useLiveEntryKeys(
  keys: readonly string[],
  transcriptHydrated: boolean,
): ReadonlySet<string> {
  const signature = keys.join('\u0000')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the primitive signature is the list's semantic identity.
  const stableKeys = useMemo(() => keys, [signature])
  const previousKeysRef = useRef<readonly string[]>(stableKeys)
  const wasHydratedRef = useRef(transcriptHydrated)
  const animate = transcriptHydrated && wasHydratedRef.current
  const liveKeys: ReadonlySet<string> = animate
    ? liveAppendedKeys(previousKeysRef.current, stableKeys)
    : new Set()

  useLayoutEffect(() => {
    previousKeysRef.current = stableKeys
    wasHydratedRef.current = transcriptHydrated
  }, [stableKeys, transcriptHydrated])

  return liveKeys
}

interface LiveTimelineRowProps {
  children: ReactNode
  messageRow: string
  animate: boolean
  staggerIndex?: number
  className?: string
  /** A transcript-level row: how the window measures it and finds its index. */
  rowRef?: Ref<HTMLDivElement>
  rowIndex?: number
  /** Its fold has just closed: it gives its height back and is gone. */
  leaving?: boolean
  /** Sibling spacing, from the row model: the neighbor may not be mounted. */
  beforeGroup?: boolean
  afterProse?: boolean
  /** Under the line of a fold. */
  afterFold?: boolean
  afterObserverFire?: boolean
}

function LiveTimelineRow({
  children,
  messageRow,
  animate,
  staggerIndex = 0,
  className,
  rowRef,
  rowIndex,
  leaving,
  beforeGroup,
  afterProse,
  afterFold,
  afterObserverFire,
}: LiveTimelineRowProps) {
  const [present, setPresent] = useState(!animate)

  useLayoutEffect(() => {
    if (!animate) {
      setPresent(true)
      return
    }
    const frame = requestAnimationFrame(() => setPresent(true))
    return () => cancelAnimationFrame(frame)
  }, [animate])

  return (
    <div
      ref={rowRef}
      data-index={rowIndex}
      data-leaving={leaving ? '' : undefined}
      inert={leaving ? true : undefined}
      data-before-group={beforeGroup ? '' : undefined}
      data-after-prose={afterProse ? '' : undefined}
      data-after-fold={afterFold ? '' : undefined}
      data-after-observer-fire={afterObserverFire ? '' : undefined}
      data-message-row={messageRow}
      data-presence={present ? 'present' : 'entering'}
      className={cn('chat-live-row', className)}
      style={
        {
          '--chat-entry-delay': `${Math.min(staggerIndex, 4) * 40}ms`,
        } as CSSProperties
      }
    >
      {children}
    </div>
  )
}

/**
 * Pull `observer_id` out of a `harness::observe` output. Outputs arrive as
 * the `{ content: [{text}], details }` result envelope (see
 * functionResultOutput); the id lives in a JSON text block — bare
 * objects/strings are handled too.
 */
export function observerIdOf(output: unknown): string | null {
  return observeResultOf(output).observerId ?? null
}

function observeResultOf(output: unknown): {
  observerId?: string
  once?: boolean
  note?: string
} {
  const parseObserveResult = (
    v: unknown,
  ): { observerId?: string; once?: boolean; note?: string } => {
    if (typeof v === 'string') {
      try {
        return parseObserveResult(JSON.parse(v))
      } catch {
        return {}
      }
    }
    if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
    const record = v as Record<string, unknown>
    return {
      ...(typeof record.observer_id === 'string'
        ? { observerId: record.observer_id }
        : {}),
      ...(typeof record.once === 'boolean' ? { once: record.once } : {}),
      ...(typeof record.note === 'string' ? { note: record.note } : {}),
    }
  }
  const envelope = resultEnvelope(output)
  if (envelope) {
    for (const text of envelope.texts) {
      const result = parseObserveResult(text)
      if (result.observerId) return result
    }
    return parseObserveResult(envelope.details)
  }
  return parseObserveResult(output)
}

/**
 * Registration detail per message id, for observer-fired notices AND the
 * notification deliveries their observers produce. Two-tier per
 * observer: the harness's live/seen observer row when available, else
 * recovered from the transcript — the `harness::observe` call whose result
 * carries the same observer id (its input IS the registration).
 * Notifications correlate by the observer id carried by their trusted origin
 * or recovered from the current/legacy deterministic entry id, with a
 * name-match fallback only for older records. Resolution is order-independent:
 * notifying an idle session appends the notification before its fire record.
 */
export function resolveRegistrations(
  messages: MessageType[],
  observersById?: ReadonlyMap<string, SessionObserverInfo>,
): Map<string, ObserverRegistration> {
  const fromCalls = new Map<string, ObserverRegistration>()
  const notifyFireByName = new Map<string, string>()
  for (const m of messages) {
    if (m.role === 'function-call' && m.functionId === 'harness::observe') {
      const result = observeResultOf(m.output)
      const observerId = result.observerId
      if (observerId && m.input !== undefined) {
        fromCalls.set(
          observerId,
          registrationFromCall({
            id: m.id,
            input: m.input,
            observerId,
            effectiveOnce: result.once,
            note: result.note,
          }),
        )
      }
    } else if (
      m.role === 'system' &&
      m.kind === 'observer-fired' &&
      m.observer
    ) {
      const t = m.observer
      if (!t.target || t.target === 'notify' || t.target === 'harness::send')
        notifyFireByName.set(observerFiredName(t), t.observer_id)
    }
  }
  const regFor = (observerId: string): ObserverRegistration | undefined => {
    const row = observersById?.get(observerId)
    const fromCall = fromCalls.get(observerId)
    // A post-reload ghost row is reconstructed from the activity record. Even
    // when that record carries args and filters, it does not retain
    // registration-only conditions or lifecycle limits; the transcript call
    // is richer. The activity record still overlays its current source/state
    // in the card.
    if (row?.fired && fromCall) return fromCall
    if (row && (row.args !== undefined || row.filters !== undefined)) {
      return registrationFromRow(row)
    }
    return fromCall ?? (row ? registrationFromRow(row) : undefined)
  }
  const out = new Map<string, ObserverRegistration>()
  for (const m of messages) {
    if (m.role === 'system' && m.kind === 'observer-fired' && m.observer) {
      const t = m.observer
      const reg =
        regFor(t.observer_id) ??
        (t.function_id
          ? registrationFromCall({
              id: `observer-registration:${t.observer_id}`,
              observerId: t.observer_id,
              effectiveOnce: t.once,
              input: {
                function_id: t.function_id,
                args: t.args,
                filters: t.filters,
                label: t.label,
                action: t.action,
                target:
                  t.target &&
                  t.target !== 'notify' &&
                  t.target !== 'harness::send'
                    ? { function_id: t.target }
                    : undefined,
              },
            })
          : undefined)
      if (reg) out.set(m.id, reg)
    } else if (m.role === 'user' && m.notification) {
      const fromId = m.observerId ?? notificationBindingId(m.id)
      const name = /^\[notification\]\s*([^:]+):/.exec(m.content)?.[1]?.trim()
      const fromName = name ? notifyFireByName.get(name) : undefined
      // Some legacy `e_notify_*` ids append an ordinal that is impossible to
      // distinguish from an underscore inside the observer id. Trust an id
      // only when it resolves; otherwise retain the historical name match.
      const reg =
        (fromId ? regFor(fromId) : undefined) ??
        (fromName ? regFor(fromName) : undefined)
      if (reg) out.set(m.id, reg)
    }
  }
  return out
}

export function MessageList({
  messages: rawMessages,
  transcriptHydrated = true,
  isThinking: betweenSteps,
  thinkingDetail,
  waitingOnPerson = false,
  turnVisualPhase = 'idle',
  turnKey,
  density = 'route',
  header,
  startedBy,
  onResolveApproval,
  onAlwaysAllow,
  onResolveFilesystemAccess,
  onManageFilesystemAccess,
  onConfigureProvider,
  ownModelList,
  spawnContext,
  agentName,
  sessionId,
  workingDir,
  onWorkingDirChange,
  workingDirError,
  defaultWorkingDir,
  worktreePicker,
  defaultOpenCalls,
  foldTurns = !defaultOpenCalls,
  observersById,
  focusMessageId,
  onFocusMessageHandled,
  awaitingQuestionIds = NO_QUESTIONS,
  onQuestionsOffscreen,
  history,
  onLoadOlder,
  onLoadActivityEntries,
  onShowObservers,
}: MessageListProps) {
  const containerRef = useRef<HTMLElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const topSentinelRef = useRef<HTMLDivElement>(null)
  const didInitialScrollRef = useRef(false)
  const animationFrameRef = useRef<number | null>(null)
  const lastAnimationTimeRef = useRef<number | null>(null)
  // Where the tail glide's last step left the list, to catch the browser
  // putting it back; set means this list follows by direct writes instead.
  const lastGlideWriteRef = useRef<TailGlideWrite | null>(null)
  const glideOverriddenRef = useRef(false)
  /** Until this time (performance.now()) the tail is pinned by direct
   *  writes, not glided to: a jump to the latest message lands at once and
   *  stays down while the rows it landed on mount and measure. */
  const landingUntilRef = useRef(0)
  const lastScrollTopRef = useRef(0)
  const lastTouchYRef = useRef<number | null>(null)
  // A mouse button held on the list: a scrollbar drag or a selection
  // auto-scroll is the one upward scroll that reaches handleScroll with no
  // wheel, touch or key event of its own.
  const mouseHeldRef = useRef(false)
  const tailStateRef = useRef<TailScrollState>('initializing')
  const [tailState, setTailState] = useState<TailScrollState>('initializing')
  // Any content image in the transcript opens in the viewer on click,
  // whichever renderer produced it; controls keep their own behaviour.
  const [zoomedImage, setZoomedImage] = useState<{
    src: string
    alt: string
  } | null>(null)

  const reducedMotion = useMediaQuery('(prefers-reduced-motion: reduce)')
  const reducedMotionRef = useRef(reducedMotion)
  reducedMotionRef.current = reducedMotion

  // Every reader below sees the one list: todo calls folded into their
  // notices (the checklist strip above the composer shows the list itself).
  const allMessages = useMemo(
    () => withChecklistMarkers(rawMessages),
    [rawMessages],
  )
  const renderers = useFunctionCallRenderers()
  const knownRowKeysRef = useRef<ReadonlySet<string>>(new Set())
  const allTimeline = useMemo(() => timelineRows(allMessages), [allMessages])
  const allRows = useMemo(
    () => flattenTimelineRows(allTimeline, knownRowKeysRef.current),
    [allTimeline],
  )
  const isDisplay = useMemo(() => {
    const display = new Map<string, boolean>()
    return (functionId: string) => {
      let claimed = display.get(functionId)
      if (claimed === undefined) {
        claimed = renderers.some(
          (renderer) =>
            renderer.isMatch(functionId) && renderer.metadata?.display === true,
        )
        display.set(functionId, claimed)
      }
      return claimed
    }
  }, [renderers])
  const liveBackgroundCalls = useLiveBackgroundCalls()
  const factsOf = useMemo(() => callFactsReader(renderers), [renderers])
  const keepsInSight = useCallback(
    (call: FunctionCallMessage) => {
      if (
        call.functionCallId !== undefined &&
        liveBackgroundCalls.has(call.functionCallId)
      ) {
        return true
      }
      return (
        factsOf(call).display !== null ||
        // It offers to install what was missing.
        isChromiumMissingCall(call.functionId, call.output)
      )
    },
    [liveBackgroundCalls, factsOf],
  )
  const idle = turnVisualPhase === 'idle'
  const [turnFolds] = useState(createTurnFolds)
  const detail = useChatDetail()
  const foldsTurns = foldTurns && detail !== 'all'
  const turnLines = useMemo(
    () => (foldsTurns ? turnFolds(allRows, { idle, keepsInSight }) : NO_FOLDS),
    [foldsTurns, turnFolds, allRows, idle, keepsInSight],
  )
  // A turn that ends under a level gets its line, and the line stands for calls
  // the level had left out. While somebody reads further up it waits, so that
  // nothing moves there. A turn that comes with an older page has it at once.
  const leveled = leavesOut(detail)
  const isReading = leveled && tailState === 'paused'
  const drawnRef = useRef<{
    lines: ReadonlySet<string>
    messages: ReadonlySet<string>
  }>({ lines: new Set(), messages: new Set() })
  const settledLines = useMemo(() => {
    if (!isReading) return turnLines
    const drawn = drawnRef.current
    const settled = turnLines.filter(
      ({ key, hidden }) =>
        drawn.lines.has(key) ||
        ![...hidden].some((id) => drawn.messages.has(id)),
    )
    return settled.length === turnLines.length ? turnLines : settled
  }, [turnLines, isReading])
  useLayoutEffect(() => {
    drawnRef.current = {
      lines: new Set(settledLines.map(({ key }) => key)),
      messages: new Set(leveled ? allMessages.map(({ id }) => id) : []),
    }
  }, [settledLines, allMessages, leveled])
  const registrations = useMemo(
    () => resolveRegistrations(allMessages, observersById),
    [allMessages, observersById],
  )
  // Rows somebody clicked in or opened, by key. Answering an approval is not
  // reading.
  const usedRowsRef = useRef(new Set<string>())
  const isInUse = useCallback((rowKeys: readonly string[]) => {
    if (tailStateRef.current === 'paused') return true
    const focused = topLevelRowKey(document.activeElement)
    if (rowKeys.some((key) => key === focused || usedRowsRef.current.has(key)))
      return true
    // Text marked in these rows. What is marked in an older answer stays.
    const selection = document.getSelection()
    if (!selection || selection.isCollapsed) return false
    const marked = selection.getRangeAt(0)
    const keys = new Set(rowKeys)
    return Array.from(contentRef.current?.children ?? []).some(
      (row) =>
        keys.has((row as HTMLElement).dataset.messageRow ?? '') &&
        marked.intersectsNode(row),
    )
  }, [])
  // Short replies to background events that a newer one replaced, where the
  // setting says so. A failed call keeps one in sight, and so does one whose result
  // isn't there yet.
  const foldsUpdates = useFoldUpdates() && foldsTurns
  const [updateFolds] = useState(createUpdateFolds)
  const shownRowKeysRef = useRef<ReadonlySet<string>>(new Set())
  const isRowInUse = useCallback(
    (key: string) =>
      shownRowKeysRef.current.has(key) &&
      (tailState === 'paused' || isInUse([key])),
    [tailState, isInUse],
  )
  const keepsUpdate = useCallback(
    (call: FunctionCallMessage) =>
      keepsInSight(call) ||
      factsOf(call).failed ||
      needsResult(call, renderers),
    [keepsInSight, factsOf, renderers],
  )
  const updates = useMemo(
    () =>
      foldsUpdates
        ? updateFolds(allRows, {
            messages: allMessages,
            idle,
            keepsInSight: keepsUpdate,
            registrations,
            isInUse: isRowInUse,
          })
        : NO_FOLDS,
    [
      foldsUpdates,
      updateFolds,
      allRows,
      allMessages,
      idle,
      keepsUpdate,
      registrations,
      isRowInUse,
    ],
  )
  // The level leaves to a line what stands behind it.
  const allLines = useMemo(
    () => (updates.length > 0 ? [...updates, ...settledLines] : settledLines),
    [updates, settledLines],
  )
  // What the chosen detail level leaves of them, which is all the rest draws.
  const loadCalls = useCallback(
    (calls: readonly FunctionCallMessage[]) =>
      onLoadActivityEntries?.(unloadedEntryIds(calls)),
    [onLoadActivityEntries],
  )
  const {
    messages,
    steps,
    folds,
    hiddenIds,
    reduced,
    activity,
    toggleSteps,
    setTurnOpen,
  } = useDetailLevel({
    messages: allMessages,
    phase: turnVisualPhase,
    awaitingQuestionIds,
    factsOf,
    liveBackgroundCalls,
    folds: allLines,
    readsResults: foldsUpdates,
    focusMessageId,
    loadCalls,
  })
  const isThinking = betweenSteps || activity !== null
  const rows = useMemo(
    () => (messages === allMessages ? allTimeline : timelineRows(messages)),
    [messages, allMessages, allTimeline],
  )
  const unfoldedRows = useMemo(
    () =>
      rows === allTimeline
        ? allRows
        : withWholeBatchKeys(
            flattenTimelineRows(rows, knownRowKeysRef.current),
            allRows,
          ),
    [rows, allTimeline, allRows],
  )
  useLayoutEffect(() => {
    knownRowKeysRef.current = new Set(
      [...allRows, ...unfoldedRows].map(({ key }) => key),
    )
  }, [allRows, unfoldedRows])
  // Read from the raw transcript: a checklist notice is a system row, which
  // this attribution takes for a turn boundary, and the calls after it would
  // leave the reply they follow.
  const fcallsByAssistant = useMemo(
    () => functionCallsByAssistant(rawMessages),
    [rawMessages],
  )
  const presentationKeys = rows.flatMap((row) => {
    if (row.kind === 'activity-group') {
      return [
        ...row.items.map(timelineActivityPresentationKey),
        ...(row.summary ? [row.summary.id] : []),
      ]
    }
    return [row.message.id]
  })
  // One identity ledger spans top-level prose, grouped summaries, calls, and
  // observer activities. Reclassification never makes an existing surface look
  // newly inserted.
  const livePresentationKeys = useLiveEntryKeys(
    presentationKeys,
    transcriptHydrated,
  )
  const [waitingMounted, setWaitingMounted] = useState(Boolean(isThinking))
  if (isThinking && !waitingMounted) setWaitingMounted(true)
  const newestPendingApprovalId = useMemo(() => {
    for (let index = messages.length - 1; index >= 0; index--) {
      const message = messages[index]
      if (
        message.role === 'function-call' &&
        message.pendingApproval === true
      ) {
        return message.id
      }
    }
    return null
  }, [messages])
  const hasPendingApproval = newestPendingApprovalId !== null
  // Same registry `FunctionCallCard` uses for its own raw pane: an
  // assistant-turn copy serializes each call's arguments the same way the
  // call's own card does, so a worker's `redactRaw` (e.g.
  // sandbox-code-runner's runtime_id) has to cover this exit too — see
  // function-call-copy.ts.
  const redactFor = (functionId: string) => rawRedactor(renderers, functionId)

  // Read optionally so isolated renders (Storybook) still work without the
  // ConversationsProvider; the empty state falls back to `ready` there.
  const ctx = useConversationsCtxOptional()

  /* Windowing. Only the rows around the viewport are mounted, in normal flow,
 with a spacer standing in for each run of the others, so tail following
 and prepend restoration keep reading real DOM geometry. A row that leaves
 the window loses its local state, so a row the reader has clicked or
 focused stays mounted for good: that keeps every card's own state,
 including worker UI the host cannot lift, without the card knowing. Live
 rows, a landing target and the selected rows stay while they last. No
 ResizeObserver means no layout to window against (SSR, jsdom), so every
 row renders. */
  const windowed = typeof ResizeObserver !== 'undefined'
  const {
    rows: flatRows,
    hidden: foldedEntries,
    setOpen: setFoldOpen,
    lineComes,
  } = useFolds(unfoldedRows, folds, {
    isInUse,
    focusMessageId,
    // Under a level most of a turn's rows were never there: none may come back
    // for the moment it takes them to go.
    still: reducedMotion || reduced,
  })
  useLayoutEffect(() => {
    shownRowKeysRef.current = new Set(flatRows.map((flat) => flat.key))
  }, [flatRows])
  // A turn names its agent and model once, on its first reply that is there.
  const headerIds = useMemo(
    () =>
      assistantHeaderIds(
        foldedEntries.size > 0
          ? messages.filter((m) => !foldedEntries.has(m.id))
          : messages,
        agentName,
      ),
    [messages, foldedEntries, agentName],
  )
  const rowIndexById = useMemo(() => rowIndexByEntryId(flatRows), [flatRows])
  // A thought folded into an earlier one has no row of its own, and neither has
  // a failure that joined the one before: a jump lands on the row of the first.
  const foldKeyById = useMemo(() => {
    const keys = new Map<string, string>()
    for (const flat of flatRows) {
      if (flat.kind !== 'message') continue
      for (const id of rowEntryIds(flat).slice(1)) keys.set(id, flat.key)
    }
    return keys
  }, [flatRows])
  const awaitingQuestionSet = useMemo(
    () => new Set(awaitingQuestionIds),
    [awaitingQuestionIds],
  )
  // Placeholders a display renderer keeps visible in a folded batch (a
  // sub-agent card) are fetched when their page arrives, not when their row
  // mounts: a windowed row mounts as it scrolls in, and a card landing then
  // pushes the transcript down under the reader. Once per id; the store
  // dedupes reads still in flight, and opening a card is the retry.
  const requestedDisplayIdsRef = useRef(new Set<string>())
  useEffect(() => {
    if (!onLoadActivityEntries) return
    // The folded ones too: only once it is read can a call show its card.
    const calls = unfoldedRows.flatMap((flat) =>
      flat.kind === 'activity-group'
        ? flat.row.items.flatMap((item) =>
            item.kind === 'function-call' &&
            item.message.unloaded &&
            isDisplay(item.message.functionId)
              ? [item.message]
              : [],
          )
        : [],
    )
    const ids = unloadedEntryIds(calls).filter(
      (id) => !requestedDisplayIdsRef.current.has(id),
    )
    if (ids.length === 0) return
    for (const id of ids) requestedDisplayIdsRef.current.add(id)
    void onLoadActivityEntries(ids)
  }, [unfoldedRows, isDisplay, onLoadActivityEntries])
  const [stickyRowKeys, setStickyRowKeys] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  const pinRow = useCallback((key: string | undefined) => {
    if (!key) return
    setStickyRowKeys((current) =>
      current.has(key) ? current : new Set(current).add(key),
    )
  }, [])
  const pinInteractedRow = useCallback(
    (event: SyntheticEvent<HTMLElement>) => {
      pinRow(topLevelRowKey(event.target as Element))
    },
    [pinRow],
  )
  const selectedRows = useSelectedRowKeys(contentRef)
  const pinnedRowIndexes = useMemo(() => {
    const pinned = new Set<number>()
    flatRows.forEach((flat, index) => {
      if (isLiveRow(flat)) pinned.add(index)
    })
    for (const key of stickyRowKeys) {
      const index = rowIndexById.get(key)
      if (index !== undefined) pinned.add(index)
    }
    // Pinned in the commit the request arrives, so the landing effect below
    // finds its row in the DOM and a collapsed batch reveals it in that render.
    const focusIndex = focusMessageId
      ? rowIndexById.get(focusMessageId)
      : undefined
    if (focusIndex !== undefined) pinned.add(focusIndex)
    // A waiting question card stays mounted: it keeps what the person has
    // ticked so far, and the jump pill can measure where it is.
    for (const id of awaitingQuestionIds) {
      const index = rowIndexById.get(id)
      if (index !== undefined) pinned.add(index)
    }
    if (selectedRows) {
      const anchor = rowIndexById.get(selectedRows.anchor)
      const focus = rowIndexById.get(selectedRows.focus)
      if (anchor !== undefined && focus !== undefined) {
        const last = Math.max(anchor, focus)
        for (let index = Math.min(anchor, focus); index <= last; index++) {
          pinned.add(index)
        }
      }
    }
    return pinned
  }, [
    flatRows,
    focusMessageId,
    rowIndexById,
    selectedRows,
    stickyRowKeys,
    awaitingQuestionIds,
  ])
  const prevFirstIdRef = useRef<string | undefined>(undefined)
  const renderedRowKeysRef = useRef<readonly string[]>([])
  // Only rows already mounted: one first mounted in this commit would add its
  // real height to the delta the prepend restoration reads, and then be
  // corrected a second time when it is measured. A short chat mounts everything
  // anyway, so it only needs this for a paused reader, the one who gets that
  // correction.
  const frozenRowIndexes =
    isHistoryPrepend(prevFirstIdRef.current, rawMessages) &&
    (tailStateRef.current === 'paused' || flatRows.length > WINDOW_MIN_ROWS)
      ? flatRows.flatMap((flat, index) =>
          renderedRowKeysRef.current.includes(flat.key) ? [index] : [],
        )
      : null
  const getRowKey = useCallback(
    (index: number) => flatRows[index]?.key ?? index,
    [flatRows],
  )
  const virtualizer = useVirtualizer<HTMLElement, HTMLDivElement>({
    enabled: windowed,
    count: flatRows.length,
    getScrollElement: () => containerRef.current,
    getItemKey: getRowKey,
    estimateSize: estimateRowSlot,
    overscan: WINDOW_OVERSCAN_ROWS,
    initialRect: { width: 0, height: windowed ? window.innerHeight : 0 },
    observeElementRect: observeNonEmptyRect,
    measureElement: measureRowSlot,
    // Recorded so a correction is not read as the reader scrolling up.
    scrollToFn: (offset, { adjustments = 0 }) => {
      const container = containerRef.current
      if (!container) return
      container.scrollTop = offset + adjustments
      lastScrollTopRef.current = container.scrollTop
    },
    rangeExtractor: (range) =>
      windowedRowIndexes(range, {
        opening: tailState === 'initializing',
        frozen: frozenRowIndexes,
        pinned: pinnedRowIndexes,
      }),
  })
  const correctedRef = useRef(false)
  /** The list has just been put in its place with the drawn rows as they are
   *  now. Without this, one that changed right before would be reported after
   *  it, and corrected for a second time. */
  const takeHeights = useCallback(() => {
    correctedRef.current = true
    for (const node of virtualizer.elementsCache.values()) {
      // None in a pane that isn't shown: what is known of the row stays.
      const { height } = node.getBoundingClientRect()
      if (!node.isConnected || height === 0) continue
      virtualizer.resizeItem(
        virtualizer.indexFromElement(node),
        rowSlot(node, height),
      )
    }
    correctedRef.current = false
  }, [virtualizer])
  // Keep what a paused reader sees still when a row above them changes height.
  // While following, the tail loop owns the offset. Live rects, because
  // `item.start` is stale until the next render while each correction in this
  // pass has already moved the offset. A row straddling the top edge only counts
  // on its first measurement: once known, its growth happens below the part in
  // view.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = (
    item,
    delta,
    instance,
  ) => {
    if (tailStateRef.current !== 'paused') return false
    if (correctedRef.current) return false
    const rect = instance.elementsCache.get(item.key)?.getBoundingClientRect()
    const top = instance.scrollElement?.getBoundingClientRect().top
    if (!rect || top === undefined) return false
    return instance.itemSizeCache.has(item.key)
      ? rect.bottom - delta <= top
      : rect.top < top
  }
  const virtualItems = windowed ? virtualizer.getVirtualItems() : null
  useLayoutEffect(() => {
    renderedRowKeysRef.current =
      virtualItems?.map((item) => String(item.key)) ?? []
  })
  /* A height floor under the window. When the window moves (the open, a
 jump to the latest message, rows streaming in) React removes every row
 that leaves before it inserts the ones that arrive, so for a moment the
 stack holds little more than the spacers that are going. WebKit (every
 browser on an iPhone) clamps the offset to that short stack and never
 gives it back: the list landed at the top on open and snapped away from
 the latest message right after a jump, and only in a chat long enough to
 window, so the longer the chat the more it broke. The stack keeps a
 min-height of its height at the last commit, so nothing in a commit can
 shrink it; after the commit the floor drops to the rows' real extent,
 measured from the children so the floor itself never counts, and it
 follows any child that resizes between commits. */
  const floorObserverRef = useRef<ResizeObserver | null>(null)
  const applyHeightFloor = useCallback(() => {
    const content = contentRef.current
    if (!content) return
    const top = content.getBoundingClientRect().top
    let bottom = top
    for (const child of content.children) {
      const rect = child.getBoundingClientRect()
      if (rect.height > 0 && rect.bottom > bottom) bottom = rect.bottom
    }
    const extent = Math.ceil(bottom - top)
    content.style.minHeight = extent > 0 ? `${extent}px` : ''
  }, [])
  useLayoutEffect(() => {
    const content = contentRef.current
    if (!windowed || !content) return
    applyHeightFloor()
    if (typeof ResizeObserver === 'undefined') return
    floorObserverRef.current ??= new ResizeObserver(applyHeightFloor)
    const observer = floorObserverRef.current
    observer.disconnect()
    for (const child of content.children) observer.observe(child)
  })
  useEffect(
    () => () => {
      floorObserverRef.current?.disconnect()
      floorObserverRef.current = null
    },
    [],
  )
  // A hidden tab runs no ResizeObserver: a row growing there would leave the
  // window with the height it had when it mounted.
  useLayoutEffect(() => {
    if (!windowed || !document.hidden) return
    for (const node of virtualizer.elementsCache.values()) {
      if (!node.isConnected) continue
      virtualizer.resizeItem(
        virtualizer.indexFromElement(node),
        rowSlot(node, node.offsetHeight),
      )
    }
  })
  // What the reader chose for a batch, kept here to outlive its time in the
  // window. Nothing else is remembered: a batch left alone shows what a reload
  // would show.
  const expandedGroupsRef = useRef(new Map<string, boolean>())
  /** Whether the reader is in this element, so it must not change under them. */
  const readerIsIn = useCallback((element: HTMLElement | null) => {
    const container = containerRef.current
    if (!element || !container) return false
    if (element.contains(document.activeElement)) return true
    const selection = document.getSelection()
    if (selection && !selection.isCollapsed) {
      if (selection.getRangeAt(0).intersectsNode(element)) return true
    }
    if (tailStateRef.current !== 'paused') return false
    const box = container.getBoundingClientRect()
    const rect = element.getBoundingClientRect()
    return rect.bottom > box.top && rect.top < box.bottom
  }, [])

  const transitionTailState = useCallback((next: TailScrollState) => {
    if (tailStateRef.current === next) return
    tailStateRef.current = next
    setTailState(next)
  }, [])

  const cancelTailAnimation = useCallback(() => {
    if (animationFrameRef.current !== null) {
      cancelAnimationFrame(animationFrameRef.current)
      animationFrameRef.current = null
    }
    lastAnimationTimeRef.current = null
    lastGlideWriteRef.current = null
  }, [])

  /** Whether the write moved the window, so a commit with new rows is coming. */
  const writeScrollTop = useCallback(
    (container: HTMLElement, scrollTop: number, drawNow = false) => {
      container.scrollTop = scrollTop
      // Programmatic scroll events arrive later. Recording the clamped value
      // now keeps them from looking like manual upward movement.
      lastScrollTopRef.current = container.scrollTop
      // The virtualizer would only hear of this from that later event, and
      // until then a row resize would write back from the stale offset. Told
      // now, it reads that event as a no-op, so the window moves from here.
      const before = virtualizer.range
      virtualizer.scrollOffset = container.scrollTop
      const after = virtualizer.calculateRange()
      const moved =
        after?.startIndex !== before?.startIndex ||
        after?.endIndex !== before?.endIndex
      if (moved) virtualizer.options.onChange?.(virtualizer, drawNow)
      return moved
    },
    [virtualizer],
  )

  /**
   * Center a mounted row. A far or upward landing jumps: the smooth path would
   * cross rows mounting above it, each one correcting the offset and cancelling
   * the glide.
   */
  const landingRowRef = useRef<HTMLElement | null>(null)
  const scrollRowToCenter = useCallback(
    (container: HTMLElement, node: HTMLElement, settling = false) => {
      const containerRect = container.getBoundingClientRect()
      const nodeRect = node.getBoundingClientRect()
      const centeredTop =
        container.scrollTop +
        nodeRect.top -
        containerRect.top -
        (container.clientHeight - nodeRect.height) / 2
      const target = Math.max(
        0,
        Math.min(tailScrollTarget(container), centeredTop),
      )
      const jump =
        settling ||
        reducedMotionRef.current ||
        target < container.scrollTop ||
        target - container.scrollTop > container.clientHeight * 2
      if (!jump) {
        container.scrollTo({ top: target, behavior: 'smooth' })
      } else if (writeScrollTop(container, target) && !settling) {
        landingRowRef.current = node
      }
    },
    [writeScrollTop],
  )
  // The rows around a jump mount in the next commit, and a tall one above the
  // target pushes it down without counting as above the viewport.
  useLayoutEffect(() => {
    const node = landingRowRef.current
    const container = containerRef.current
    landingRowRef.current = null
    if (!node || !container) return
    scrollRowToCenter(container, node, true)
    // While the list still scrolls, those rows report their height only after
    // this, and each one above would move the target away again.
    takeHeights()
  })
  /** A call that is gone to in a batch that opens for it: the list grows under
   *  the view, and takes the call along. */
  const arrivingRef = useRef<{ row: HTMLElement; until: number } | null>(null)

  /**
   * One retargetable animation follows the live tail. ResizeObserver callbacks
   * only ask for this loop; they never create competing smooth-scroll jobs.
   */
  const scheduleTailFollow = useCallback(() => {
    const container = containerRef.current
    if (!container || tailStateRef.current !== 'following') return

    const target = tailScrollTarget(container)
    if (
      reducedMotionRef.current ||
      glideOverriddenRef.current ||
      performance.now() < landingUntilRef.current
    ) {
      cancelTailAnimation()
      writeScrollTop(container, target)
      return
    }
    if (animationFrameRef.current !== null) return

    const step = (time: number) => {
      animationFrameRef.current = null
      const currentContainer = containerRef.current
      if (!currentContainer || tailStateRef.current !== 'following') {
        lastAnimationTimeRef.current = null
        return
      }

      const nextTarget = tailScrollTarget(currentContainer)
      const current = currentContainer.scrollTop
      // The browser put the last step back (WebKit's threaded scrolling):
      // gliding on would restart from there every few frames and judder short
      // of the tail forever. One direct write lands, and this list follows by
      // direct writes from now on.
      if (
        wasTailGlideOverridden(lastGlideWriteRef.current, {
          scrollTop: current,
          scrollHeight: currentContainer.scrollHeight,
          clientHeight: currentContainer.clientHeight,
        })
      ) {
        glideOverriddenRef.current = true
        lastGlideWriteRef.current = null
        writeScrollTop(currentContainer, nextTarget, true)
        lastAnimationTimeRef.current = null
        return
      }
      const remaining = nextTarget - current
      if (Math.abs(remaining) <= TAIL_GLIDE_SETTLE_DISTANCE_PX) {
        writeScrollTop(currentContainer, nextTarget)
        lastAnimationTimeRef.current = null
        return
      }

      const previousTime = lastAnimationTimeRef.current
      const elapsed = previousTime === null ? 1000 / 60 : time - previousTime
      lastAnimationTimeRef.current = time
      // Many rows at once make a step longer than the spare rows reach. Drawn a
      // moment later, the rows there would miss this frame and it would be empty.
      writeScrollTop(
        currentContainer,
        nextTailScrollTop(current, nextTarget, elapsed),
        true,
      )
      // Drawing runs the list's effects, and one of them can stop the glide.
      if (tailStateRef.current !== 'following') {
        lastAnimationTimeRef.current = null
        return
      }
      // The browser rounds the offset, so a step under a pixel lands nowhere:
      // the glide would spin short of the tail, every frame, until new content.
      if (currentContainer.scrollTop === current) {
        writeScrollTop(currentContainer, nextTarget)
        lastAnimationTimeRef.current = null
        return
      }
      lastGlideWriteRef.current = {
        scrollTop: currentContainer.scrollTop,
        scrollHeight: currentContainer.scrollHeight,
        clientHeight: currentContainer.clientHeight,
      }
      animationFrameRef.current = requestAnimationFrame(step)
    }

    lastGlideWriteRef.current = null
    animationFrameRef.current = requestAnimationFrame(step)
  }, [cancelTailAnimation, writeScrollTop])

  /* Opening veil. From mount until the first page has landed AND its layout
 has gone quiet, the list is laid out and scrolled to the tail behind a
     `visibility: hidden` veil with a loading line in front. The loaded state
 a reader first sees must be final: no rows popping in, no glide chasing
 late layout (images, rich cards, fonts, lazy chips). Quiet means no
 content resize for OPEN_SETTLE_QUIET_MS; OPEN_SETTLE_MAX_MS caps the
 wait so a page that keeps growing (a live turn, slow images) still
 reveals. ChatView is keyed by conversation id, so every open starts
 veiled, including a cached transcript re-opened. */
  const [opening, setOpening] = useState(true)
  const openingRef = useRef(true)
  const [openingIndicator, setOpeningIndicator] = useState(false)
  const openQuietTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const transcriptHydratedRef = useRef(transcriptHydrated)
  transcriptHydratedRef.current = transcriptHydrated
  const finishOpening = useCallback(() => {
    if (!openingRef.current) return
    openingRef.current = false
    if (openQuietTimerRef.current !== null) {
      clearTimeout(openQuietTimerRef.current)
      openQuietTimerRef.current = null
    }
    setOpening(false)
  }, [])
  /* Every layout change while opening re-arms the quiet timer; the open ends
 when it fires. Before hydration there is nothing to settle yet. */
  const noteOpeningLayout = useCallback(() => {
    if (!openingRef.current || !transcriptHydratedRef.current) return
    if (openQuietTimerRef.current !== null) {
      clearTimeout(openQuietTimerRef.current)
    }
    openQuietTimerRef.current = setTimeout(finishOpening, OPEN_SETTLE_QUIET_MS)
  }, [finishOpening])
  useEffect(() => {
    if (!transcriptHydrated || !openingRef.current) return
    noteOpeningLayout()
    const cap = setTimeout(finishOpening, OPEN_SETTLE_MAX_MS)
    return () => clearTimeout(cap)
  }, [transcriptHydrated, noteOpeningLayout, finishOpening])
  // The card the last notice jump landed on: the next jump goes on from
  // there. Forgotten once that card no longer waits.
  const [landedQuestionId, setLandedQuestionId] = useState<string | null>(null)
  const lastLandedQuestion =
    landedQuestionId && awaitingQuestionIds.includes(landedQuestionId)
      ? landedQuestionId
      : null
  const { offscreen: offscreenQuestions, check: checkQuestions } =
    useOffscreenQuestions(
      awaitingQuestionIds,
      containerRef,
      contentRef,
      !opening,
      lastLandedQuestion,
    )
  useEffect(() => {
    if (!opening) return
    const timer = setTimeout(
      () => setOpeningIndicator(true),
      OPEN_INDICATOR_DELAY_MS,
    )
    return () => clearTimeout(timer)
  }, [opening])
  useEffect(
    () => () => {
      if (openQuietTimerRef.current !== null) {
        clearTimeout(openQuietTimerRef.current)
      }
    },
    [],
  )

  const hasScrollableContent =
    messages.length > 0 || Boolean(header) || waitingMounted

  /* Opening a session lands on the latest exchange before paint. ChatView is
 keyed by conversation id, so every open gets a fresh initializing state;
 the first hydrated content is always an instant jump, never a glide. */
  // biome-ignore lint/correctness/useExhaustiveDependencies: message identity and thinking are deliberate pre-paint layout triggers while a transcript hydrates.
  useLayoutEffect(() => {
    if (didInitialScrollRef.current || !hasScrollableContent) return
    if (tailStateRef.current === 'paused') return
    const container = containerRef.current
    if (!container) return
    cancelTailAnimation()
    writeScrollTop(container, tailScrollTarget(container))
    if (!transcriptHydrated) return
    didInitialScrollRef.current = true
    transitionTailState('following')
  }, [
    cancelTailAnimation,
    hasScrollableContent,
    isThinking,
    messages,
    transcriptHydrated,
    transitionTailState,
    writeScrollTop,
  ])

  /* Content height can change without a messages identity change: markdown
 wraps, images load, results expand, the waiting indicator mounts, or the pane
 resizes. Observe both the content and viewport, coalescing all of it into
 the single follow loop. A paused reader is never moved. */
  useEffect(() => {
    if (!hasScrollableContent || typeof ResizeObserver === 'undefined') return
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content) return

    let previousTarget = tailScrollTarget(container)
    const observer = new ResizeObserver(() => {
      const target = tailScrollTarget(container)
      const growth = Math.max(0, target - previousTarget)
      previousTarget = target
      noteOpeningLayout()
      const arriving = arrivingRef.current
      if (arriving && performance.now() < arriving.until) {
        revealInList(arriving.row)
        scrollRowToCenter(container, arriving.row, true)
        return
      }
      if (tailStateRef.current === 'paused') return
      if (!didInitialScrollRef.current || openingRef.current) {
        // Hydration and the veiled settle include late layout (images, rich
        // cards, fonts). Keep the tail pinned with direct writes: nothing
        // glides while nothing is visible, and the reveal shows the settled
        // bottom, never a scroll in progress.
        writeScrollTop(container, target)
        return
      }
      // Moving focus or find-in-page scrolls up with no gesture to pause on, and
      // then rows mounting there change the height. Far from the tail by more
      // than this growth, with no glide of ours running, the reader went there.
      if (
        animationFrameRef.current === null &&
        performance.now() >= landingUntilRef.current &&
        tailDistanceFromBottom(container) - growth > container.clientHeight
      ) {
        transitionTailState('paused')
        return
      }
      // Without a glide this goes to the end at once: the rows there are drawn
      // before the frame is shown.
      flushSync(scheduleTailFollow)
    })
    observer.observe(container)
    observer.observe(content)
    return () => observer.disconnect()
  }, [
    hasScrollableContent,
    noteOpeningLayout,
    scheduleTailFollow,
    scrollRowToCenter,
    transitionTailState,
    writeScrollTop,
  ])

  useEffect(() => {
    if (reducedMotion && tailStateRef.current === 'following') {
      scheduleTailFollow()
    }
  }, [reducedMotion, scheduleTailFollow])

  /* Upward infinite scroll. The sentinel sits above the first message; while
 older history exists and none is loading, its entering the (margin-
 extended) viewport asks for the page above. Armed ONLY for a reader who
 has scrolled away from the tail (`paused`): opening a session lands at
 the bottom in `following`, and a short first page has the sentinel in
 view right there, so arming in that state pulled in page after page the
 reader never asked for. A page that is too short to scroll cannot be
 scrolled up either; the edge row offers the load as a button instead.
 Observed once per arming: the effect re-arms when `loadingOlder` clears,
 so a reader still heading up keeps getting pages ahead of them. A failed
 page does NOT re-arm (the row offers the retry) or a dead connection
 would loop request after request. */
  const hasOlderHistory = history?.hasMore === true
  const loadingOlder = history?.loadingOlder === true
  const olderHistoryError = history?.error
  const holdsOlder = foldedEntries.size > 0 || hiddenIds.size > 0
  const {
    held: olderHeld,
    hold: holdOlder,
    movedUp: movedUpForOlder,
    touched: touchedForOlder,
  } = useOlderHold()
  const onLoadOlderRef = useRef(onLoadOlder)
  onLoadOlderRef.current = onLoadOlder
  const looksForQuestion = useQuestionAbove({
    // Of a turn. Above earlier updates there are only more of them.
    line:
      hasOlderHistory &&
      flatRows[0]?.kind === 'fold' &&
      flatRows[0].key.startsWith('turn:')
        ? flatRows[0].key
        : null,
    opened: transcriptHydrated && flatRows.length > 0,
    ready:
      transcriptHydrated &&
      !loadingOlder &&
      !olderHistoryError &&
      onLoadOlder !== undefined,
    firstId: rawMessages[0]?.id,
    load: useCallback(() => onLoadOlderRef.current?.(), []),
  })
  useEffect(() => {
    if (
      !hasOlderHistory ||
      loadingOlder ||
      olderHistoryError ||
      olderHeld ||
      looksForQuestion ||
      !onLoadOlder ||
      !transcriptHydrated ||
      tailState !== 'paused' ||
      typeof IntersectionObserver === 'undefined'
    ) {
      return
    }
    const container = containerRef.current
    const sentinel = topSentinelRef.current
    if (!container || !sentinel) return
    let requested = false
    const observer = new IntersectionObserver(
      (entries) => {
        if (requested || !entries.some((entry) => entry.isIntersecting)) return
        requested = true
        onLoadOlderRef.current?.()
      },
      { root: container, rootMargin: OLDER_PAGE_ROOT_MARGIN },
    )
    observer.observe(sentinel)
    return () => observer.disconnect()
  }, [
    hasOlderHistory,
    loadingOlder,
    olderHistoryError,
    olderHeld,
    looksForQuestion,
    onLoadOlder,
    tailState,
    transcriptHydrated,
  ])

  /* Prepend scroll restoration. A page landing above the fold pushes
 everything down by its height; the reader must not notice. The height
 recorded at the last commit (and refreshed by the resize observer, since
 images and cards grow without a re-render) is what the container
 measured before this commit; the difference in scrollHeight is exactly
 how far the content moved. The BASE is the container's live scrollTop,
 not the recorded one: a paused reader keeps scrolling while the page is
 in flight and no re-render records that, and with scroll anchoring off
 the live value is still where the reader is at this instant. Written
 through `writeScrollTop` so the resulting scroll event is not mistaken
 for a manual gesture. Applied in EVERY tail state, not just `paused`:
 for a reader at the bottom the shifted offset IS the new bottom (the
 browser clamps it there), so the follow loop finds nothing to glide. It
 cannot be left to the follow loop: the observer re-arms in this same
 commit, and with the offset still at its old value the viewport sits on
 the TOP of the page that just landed, sentinel in view, so the next page
 is requested before the glide has moved a pixel, and the whole history
 cascades in on a short first page. `didInitialScrollRef` is left alone,
 this is not the open. */
  const prevMetricsRef = useRef<PrependScrollMetrics | null>(null)
  const recordScrollMetrics = useCallback((container: HTMLElement) => {
    prevMetricsRef.current = {
      scrollTop: container.scrollTop,
      scrollHeight: container.scrollHeight,
    }
  }, [])
  useLayoutEffect(() => {
    const container = containerRef.current
    // The raw head: a checklist notice takes its id from the first call it
    // folds, which an older page can replace.
    const firstId = rawMessages[0]?.id
    const prevFirstId = prevFirstIdRef.current
    prevFirstIdRef.current = firstId
    if (!container) return
    const previous = prevMetricsRef.current
    if (previous !== null && isHistoryPrepend(prevFirstId, rawMessages)) {
      writeScrollTop(
        container,
        scrollTopAfterPrepend(
          {
            scrollTop: container.scrollTop,
            scrollHeight: previous.scrollHeight,
          },
          container.scrollHeight,
        ),
      )
      // Also a row that changed with the page: the first reply hands its
      // agent's name to an older one.
      takeHeights()
      holdOlder(holdsOlder)
    }
    recordScrollMetrics(container)
  }, [
    rawMessages,
    holdsOlder,
    holdOlder,
    recordScrollMetrics,
    takeHeights,
    writeScrollTop,
  ])
  /** The row in the middle of the view, for somebody who reads further up. The
   *  line a finished turn gets above it must not push it down. */
  const readRowRef = useRef<{ row: Element; top: number } | null>(null)
  useLayoutEffect(() => {
    const container = containerRef.current
    const read = readRowRef.current
    readRowRef.current = null
    if (!container || tailStateRef.current !== 'paused') return
    if (read?.row.isConnected) {
      const moved = read.row.getBoundingClientRect().top - read.top
      if (moved !== 0) writeScrollTop(container, container.scrollTop + moved)
      takeHeights()
    }
    if (!lineComes) return
    const { top, height } = container.getBoundingClientRect()
    const row = Array.from(contentRef.current?.children ?? []).find(
      (child) => child.getBoundingClientRect().bottom > top + height / 2,
    )
    if (row) readRowRef.current = { row, top: row.getBoundingClientRect().top }
  })
  useEffect(() => {
    if (typeof ResizeObserver === 'undefined') return
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content) return
    const observer = new ResizeObserver(() => recordScrollMetrics(container))
    observer.observe(content)
    return () => observer.disconnect()
  }, [recordScrollMetrics])

  useEffect(() => cancelTailAnimation, [cancelTailAnimation])

  const pauseTailFollow = useCallback(() => {
    const container = containerRef.current
    if (
      !container ||
      container.scrollHeight <= container.clientHeight + TAIL_REARM_DISTANCE_PX
    ) {
      return
    }
    cancelTailAnimation()
    transitionTailState('paused')
  }, [cancelTailAnimation, transitionTailState])

  /** The reader heads up, by wheel, touch or key. */
  const headUp = useCallback(() => {
    movedUpForOlder()
    pauseTailFollow()
  }, [movedUpForOlder, pauseTailFollow])

  const handleScroll = useCallback(
    (event: UIEvent<HTMLElement>) => {
      const container = event.currentTarget
      const currentScrollTop = container.scrollTop
      // The list's own writes are recorded, so this one is the reader's.
      if (currentScrollTop < lastScrollTopRef.current) movedUpForOlder()
      const nextState = tailStateAfterScroll(
        tailStateRef.current,
        lastScrollTopRef.current,
        container,
        mouseHeldRef.current,
      )
      if (nextState === 'paused') cancelTailAnimation()
      transitionTailState(nextState)
      lastScrollTopRef.current = currentScrollTop
      // A prepend restores against the offset the reader was at, not the
      // one at the last commit.
      recordScrollMetrics(container)
      checkQuestions()
    },
    [
      cancelTailAnimation,
      movedUpForOlder,
      recordScrollMetrics,
      transitionTailState,
      checkQuestions,
    ],
  )

  const handleWheel = useCallback(
    (event: WheelEvent<HTMLElement>) => {
      arrivingRef.current = null
      if (event.deltaY >= 0) return
      // A list of calls that scrolls by itself: the chat doesn't move.
      if (!scrollsUpInside(event.target, containerRef.current)) headUp()
    },
    [headUp],
  )

  const handleMouseDown = useCallback(() => {
    arrivingRef.current = null
    touchedForOlder()
    mouseHeldRef.current = true
    window.addEventListener(
      'mouseup',
      () => {
        mouseHeldRef.current = false
      },
      { once: true },
    )
  }, [touchedForOlder])

  const handleTouchStart = useCallback(
    (event: TouchEvent<HTMLElement>) => {
      arrivingRef.current = null
      touchedForOlder()
      lastTouchYRef.current = event.touches[0]?.clientY ?? null
    },
    [touchedForOlder],
  )

  const handleTouchMove = useCallback(
    (event: TouchEvent<HTMLElement>) => {
      const nextY = event.touches[0]?.clientY
      const previousY = lastTouchYRef.current
      if (
        nextY !== undefined &&
        previousY !== null &&
        nextY > previousY &&
        !scrollsUpInside(event.target, containerRef.current)
      ) {
        headUp()
      }
      lastTouchYRef.current = nextY ?? null
    },
    [headUp],
  )

  const clearTouchPosition = useCallback(() => {
    lastTouchYRef.current = null
  }, [])

  /* "latest" lands at once, from any distance, even mid-fling. A glide down
 would race the momentum a phone is still applying (WebKit puts written
 offsets back while it runs) and judder short of the end; so the fling is
 stopped first (a scroller with no overflow has nothing to fling, and the
 overflow comes back next frame), the offset is written outright, and for
 a moment after the tail is pinned by direct writes while the rows it
 landed on mount and their real heights move the end. */
  const handleJumpToLatest = useCallback(() => {
    arrivingRef.current = null
    didInitialScrollRef.current = true
    cancelTailAnimation()
    transitionTailState('following')
    const container = containerRef.current
    if (!container) return
    container.focus({ preventScroll: true })
    landingUntilRef.current = performance.now() + JUMP_LANDING_MS
    container.style.overflowY = 'hidden'
    writeScrollTop(container, tailScrollTarget(container))
    requestAnimationFrame(() => {
      container.style.overflowY = ''
      if (tailStateRef.current !== 'following') return
      writeScrollTop(container, tailScrollTarget(container))
    })
  }, [cancelTailAnimation, transitionTailState, writeScrollTop])

  // The steps open under the line that was clicked: following the tail would
  // carry it out of view. At the end all the same, the list goes on following.
  const handleToggleSteps = (markerId: string) => {
    cancelTailAnimation()
    transitionTailState('paused')
    // What was opened while the turn ran stays open when it ends.
    const turn = steps.get(markerId)
    const ids = new Set(turn?.messageIds)
    for (const row of allRows) {
      if (!rowEntryIds(row).some((id) => ids.has(id))) continue
      if (turn?.open) usedRowsRef.current.delete(row.key)
      else usedRowsRef.current.add(row.key)
    }
    toggleSteps(markerId)
    requestAnimationFrame(() => {
      const container = containerRef.current
      if (!container || tailStateRef.current !== 'paused') return
      if (tailDistanceFromBottom(container) <= TAIL_REARM_DISTANCE_PX) {
        transitionTailState('following')
      }
    })
  }

  const handleJumpToAction = useCallback(() => {
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content || !newestPendingApprovalId) {
      handleJumpToLatest()
      return
    }

    const approval = Array.from(
      content.querySelectorAll<HTMLElement>('[data-message-id]'),
    ).find((node) => node.dataset.messageId === newestPendingApprovalId)
    if (!approval) {
      handleJumpToLatest()
      return
    }

    cancelTailAnimation()
    // The scroll up to the card is this button's doing; the scroll handler
    // no longer reads direction, so pause here. Landing on the tail (a card
    // at the very end) re-arms following from the scroll event itself.
    transitionTailState('paused')
    revealInList(approval)
    scrollRowToCenter(container, approval)

    const action = approval.querySelector<HTMLElement>(
      '[data-approval-actions] button:not([disabled])',
    )
    const focusTarget = action ?? approval
    focusTarget.focus({ preventScroll: true })
  }, [
    cancelTailAnimation,
    handleJumpToLatest,
    newestPendingApprovalId,
    scrollRowToCenter,
    transitionTailState,
  ])

  // Land on a waiting card: center it, flash it, and put focus on its first
  // control so the keyboard can answer at once. The next notice jump goes on
  // from here.
  const landOnQuestion = useCallback(
    (target: string) => {
      const container = containerRef.current
      const content = contentRef.current
      if (!container || !content) return
      setLandedQuestionId(target)
      // The card itself, or failing that the transcript row that holds it
      // (waiting rows are pinned, so it is mounted): a jump always lands.
      const index = rowIndexById.get(target)
      const rowKey = index === undefined ? undefined : flatRows[index]?.key
      const card =
        questionCardNode(content, target) ??
        Array.from(
          content.querySelectorAll<HTMLElement>('[data-message-row]'),
        ).find(
          (node) =>
            rowKey !== undefined &&
            node.dataset.messageRow?.split(' ').includes(rowKey),
        )
      if (!card) {
        if (index !== undefined) {
          cancelTailAnimation()
          transitionTailState('paused')
          virtualizer.scrollToIndex(index, { align: 'center' })
        }
        return
      }
      cancelTailAnimation()
      transitionTailState('paused')
      revealInList(card)
      scrollRowToCenter(container, card)
      // The answer controls first: the card's own header toggle comes before
      // them in the DOM, and landing there would not let the keyboard answer.
      const control =
        card.querySelector<HTMLElement>(
          'input:not([disabled]), textarea:not([disabled]), select:not([disabled])',
        ) ?? card.querySelector<HTMLElement>('button:not([disabled])')
      ;(control ?? card).focus({ preventScroll: true })
      if (typeof card.animate === 'function' && !reducedMotionRef.current) {
        card.animate(
          [
            {
              backgroundColor:
                'color-mix(in srgb, currentColor 6%, transparent)',
            },
            { backgroundColor: 'transparent' },
          ],
          { duration: 900, easing: 'ease-out' },
        )
      }
    },
    [
      cancelTailAnimation,
      flatRows,
      rowIndexById,
      scrollRowToCenter,
      transitionTailState,
      virtualizer,
    ],
  )

  // Read through refs, so the actions keep one identity and a new target
  // does not re-report an unchanged state.
  const landOnQuestionRef = useRef(landOnQuestion)
  landOnQuestionRef.current = landOnQuestion
  const nextQuestionRef = useRef(offscreenQuestions.target)
  nextQuestionRef.current = offscreenQuestions.target
  const questionJumps = useMemo<QuestionJumps>(
    () => ({
      next: () => {
        const target = nextQuestionRef.current
        if (target) landOnQuestionRef.current(target)
      },
      jumpTo: (id) => landOnQuestionRef.current(id),
    }),
    [],
  )
  useEffect(() => {
    onQuestionsOffscreen?.(offscreenQuestions, questionJumps)
  }, [offscreenQuestions, onQuestionsOffscreen, questionJumps])

  /* External landing (trace → "go to message"): center the requested row
 once it exists, then hand the request back to the owner. Tail following
 is paused first so a live tail can't yank the view back down; the flash
 gives the jump a visible landmark. Gated on hydration so it never
 centers against a partial history. */
  const focusAppliedRef = useRef<string | null>(null)
  // The landed row carries `data-flash="true"` for as long as it flashes:
  // a mark the reduced-motion case, tests and reviewers can see.
  const flashRef = useRef<{ node: HTMLElement; timer: number } | null>(null)
  const endFlash = useCallback(() => {
    const flash = flashRef.current
    if (!flash) return
    flashRef.current = null
    window.clearTimeout(flash.timer)
    delete flash.node.dataset.flash
  }, [])
  useEffect(() => endFlash, [endFlash])
  // biome-ignore lint/correctness/useExhaustiveDependencies: message arrival is the retry trigger while the target row hasn't rendered yet.
  useEffect(() => {
    if (!focusMessageId) {
      focusAppliedRef.current = null
      return
    }
    if (!transcriptHydrated || focusAppliedRef.current === focusMessageId) {
      return
    }
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content) return
    // `data-message-row` is the transcript-row identity (top-level rows,
    // group items, group summaries) — not `data-message-id`, which is the
    // card-level attribute the approval jump uses. A row that absorbed a
    // observer notification carries both entry ids, space-separated.
    const rowId = foldKeyById.get(focusMessageId) ?? focusMessageId
    const node = Array.from(
      content.querySelectorAll<HTMLElement>('[data-message-row]'),
    ).find((el) => el.dataset.messageRow?.split(' ').includes(rowId))
    if (!node) return
    focusAppliedRef.current = focusMessageId
    cancelTailAnimation()
    didInitialScrollRef.current = true
    transitionTailState('paused')
    // The request is handed back below; the row must outlive it to be landed on.
    pinRow(topLevelRowKey(node))
    arrivingRef.current = isOpening(node)
      ? { row: node, until: performance.now() + ARRIVE_MS }
      : null
    scrollRowToCenter(container, node)
    endFlash()
    node.dataset.flash = 'true'
    flashRef.current = {
      node,
      timer: window.setTimeout(endFlash, JUMP_FLASH_MS),
    }
    if (typeof node.animate === 'function') {
      node.animate(
        [
          {
            backgroundColor: 'color-mix(in srgb, currentColor 5%, transparent)',
          },
          { backgroundColor: 'transparent' },
        ],
        // 1.2 s: the landing of a jump (chat-projects §1.3.6).
        { duration: JUMP_FLASH_MS, easing: 'ease-out' },
      )
    }
    onFocusMessageHandled?.()
  }, [
    focusMessageId,
    foldKeyById,
    transcriptHydrated,
    messages,
    onFocusMessageHandled,
    cancelTailAnimation,
    endFlash,
    pinRow,
    scrollRowToCenter,
    transitionTailState,
  ])

  if (
    allMessages.length === 0 &&
    header === undefined &&
    !isThinking &&
    transcriptHydrated
  ) {
    return (
      <EmptyState
        {...resolveEmptyState(
          ctx,
          density,
          onConfigureProvider,
          {
            workingDir,
            onWorkingDirChange,
            workingDirError,
            defaultWorkingDir,
            worktreePicker,
          },
          ownModelList,
        )}
      />
    )
  }

  const listPad =
    density === 'dock'
      ? 'px-3 py-5 @2xl:px-4 @2xl:py-6'
      : 'px-3 py-5 @2xl:px-6 @2xl:py-7 @5xl:px-9 @5xl:py-8'

  const measureRow = windowed ? virtualizer.measureElement : undefined
  // What stays doesn't count the rows on their way out, or it would move once
  // more when they are gone.
  const isLeaving = (flat: FlatTimelineRow | undefined) =>
    flat !== undefined && flat.kind !== 'fold' && flat.leaving === true
  const isUnderFold = (index: number) => {
    let above = index - 1
    if (!isLeaving(flatRows[index])) while (isLeaving(flatRows[above])) above--
    return flatRows[above]?.kind === 'fold'
  }
  const renderFlatRow = (flat: FlatTimelineRow, index: number) => {
    if (flat.kind === 'fold') {
      return (
        <LiveTimelineRow
          key={flat.key}
          rowRef={measureRow}
          rowIndex={index}
          messageRow={flat.key}
          animate={false}
        >
          <FoldLine
            label={flat.label}
            open={flat.open}
            onToggle={() => {
              // Opened to be read: the end of the chat must not pull it away.
              if (!flat.open) pauseTailFollow()
              setFoldOpen(flat.key, !flat.open)
              // Should the turn go on, its line goes: what was opened stays.
              const fold = folds.find(({ key }) => key === flat.key)
              if (reduced && fold) {
                setTurnOpen(fold.members ?? fold.hidden, !flat.open)
              }
            }}
          />
        </LiveTimelineRow>
      )
    }
    const beforeGroup =
      isProseRow(flat) && flatRows[index + 1]?.kind === 'activity-group'
    if (flat.kind === 'activity-group') {
      return (
        <LiveTimelineRow
          key={flat.key}
          rowRef={measureRow}
          rowIndex={index}
          leaving={flat.leaving}
          afterProse={isProseRow(flatRows[index - 1])}
          afterFold={isUnderFold(index)}
          messageRow={flat.key}
          // Activity children own their stagger; animating the whole
          // group too would double-transform rich worker surfaces.
          animate={false}
          staggerIndex={flat.staggerIndex}
        >
          <FunctionCallGroup
            row={flat.row}
            kept={flat.kept}
            renderers={renderers}
            registrations={registrations}
            reducedMotion={reducedMotion}
            livePhaseChildKeys={livePresentationKeys}
            groupKey={flat.key}
            expandedGroups={expandedGroupsRef.current}
            keepsEveryCall={reduced}
            agentMovedOn={agentMovedPast(
              flatRows,
              index,
              turnVisualPhase !== 'idle',
            )}
            readerIsIn={readerIsIn}
            defaultOpenCalls={defaultOpenCalls}
            focusMessageId={focusMessageId}
            awaitingQuestionIds={awaitingQuestionSet}
            onLoadActivityEntries={onLoadActivityEntries}
            onShowObservers={onShowObservers}
            onResolveApproval={onResolveApproval}
            onAlwaysAllow={onAlwaysAllow}
            onResolveFilesystemAccess={onResolveFilesystemAccess}
            onManageFilesystemAccess={onManageFilesystemAccess}
            workingDir={workingDir}
            agentName={agentName}
          />
        </LiveTimelineRow>
      )
    }

    if (flat.kind === 'summary') {
      const summary = flat.message
      const calls = fcallsByAssistant.get(summary.id)
      const copyText =
        summary.content || calls?.length
          ? () => assistantCopyText(summary.content, calls ?? [], redactFor)
          : undefined
      return (
        <LiveTimelineRow
          key={flat.key}
          rowRef={measureRow}
          rowIndex={index}
          leaving={flat.leaving}
          afterFold={isUnderFold(index)}
          beforeGroup={beforeGroup}
          messageRow={flat.key}
          animate={!reducedMotion && livePresentationKeys.has(summary.id)}
          staggerIndex={flat.staggerIndex}
        >
          <Message
            message={summary}
            copyText={copyText}
            agentName={agentName}
            showHeader={headerIds.has(summary.id)}
            turnDurationMs={turnDurationMs(allMessages, summary.id)}
            changedFiles={changedFilesFromCalls(calls ?? [])}
            revealOnMount={
              !reducedMotion && livePresentationKeys.has(summary.id)
            }
          />
        </LiveTimelineRow>
      )
    }

    const m = flat.message
    const hiddenSteps = steps.get(m.id)
    if (hiddenSteps) {
      return (
        <LiveTimelineRow
          key={flat.key}
          rowRef={measureRow}
          rowIndex={index}
          messageRow={flat.key}
          animate={false}
        >
          <FoldLine
            label={stepsLabel(hiddenSteps)}
            open={hiddenSteps.open}
            onToggle={() => handleToggleSteps(m.id)}
          />
        </LiveTimelineRow>
      )
    }
    // Assistant turns copy their prose plus the calls that follow them;
    // the thunk defers building that string until the copy click. Left
    // undefined when the turn has nothing to copy (no prose, no calls)
    // so the header shows no copy affordance.
    const calls =
      m.role === 'assistant' ? fcallsByAssistant.get(m.id) : undefined
    const copyText =
      m.role === 'assistant' && (m.content || calls?.length)
        ? () => assistantCopyText(m.content, calls ?? [], redactFor)
        : undefined
    return (
      <LiveTimelineRow
        key={flat.key}
        rowRef={measureRow}
        rowIndex={index}
        leaving={flat.leaving}
        afterFold={isUnderFold(index)}
        beforeGroup={beforeGroup}
        afterObserverFire={
          isObserverFireRow(flat) && isObserverFireRow(flatRows[index - 1])
        }
        messageRow={flat.key}
        animate={
          !reducedMotion &&
          livePresentationKeys.has(m.id) &&
          // These live surfaces own their internal reveal; wrapping
          // them in a second translate/fade would compound motion.
          m.role !== 'thought' &&
          !(m.role === 'assistant' && m.streaming) &&
          // A sent message forms out of the composer (composer-handoff);
          // a second rise under it would read as two arrivals.
          !(m.role === 'user' && hasComposerHandoff(m.id))
        }
        staggerIndex={flat.staggerIndex}
        className={cn(m.role === 'thought' && 'chat-thought-row')}
      >
        <Message
          message={m}
          spawnContext={spawnContext}
          agentName={agentName}
          showHeader={m.role === 'assistant' ? headerIds.has(m.id) : undefined}
          waitingOnPerson={awaitingQuestionSet.has(m.id)}
          sessionId={sessionId}
          copyText={copyText}
          turnDurationMs={
            m.role === 'assistant' ? turnDurationMs(allMessages, m.id) : null
          }
          changedFiles={
            m.role === 'assistant'
              ? changedFilesFromCalls(calls ?? [])
              : undefined
          }
          revealOnMount={
            !reducedMotion &&
            m.role === 'assistant' &&
            livePresentationKeys.has(m.id)
          }
          defaultOpenCalls={defaultOpenCalls}
          onResolveApproval={onResolveApproval}
          onAlwaysAllow={onAlwaysAllow}
          onResolveFilesystemAccess={onResolveFilesystemAccess}
          onManageFilesystemAccess={onManageFilesystemAccess}
          workingDir={workingDir}
          registration={registrations.get(m.id)}
        />
      </LiveTimelineRow>
    )
  }

  return (
    <div className="relative flex min-h-0 min-w-0 flex-1">
      <ImageViewer
        open={zoomedImage !== null}
        onOpenChange={(next) => {
          if (!next) setZoomedImage(null)
        }}
        src={zoomedImage?.src}
        alt={zoomedImage?.alt ?? 'image'}
      />
      <section
        ref={containerRef}
        data-message-list=""
        data-tail-scroll={tailState}
        data-turn-phase={turnVisualPhase}
        aria-label="conversation messages"
        tabIndex={-1}
        data-transcript-opening={opening ? '' : undefined}
        className={cn(
          // Scroll anchoring is off: the prepend restoration above is the one
          // adjustment, and it must not add to the browser's own.
          'conversation-transcript min-h-0 min-w-0 flex-1 overflow-y-auto [overflow-anchor:none] focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-inset focus-visible:ring-ring/50',
          // Opacity, not display or visibility: the veiled list keeps its
          // layout so the tail jump and the settle happen for real behind it,
          // and opacity composites the whole subtree, whereas `visibility:
          // hidden` is only inherited: the status glyph/copy layers switch
          // themselves to `visibility: visible` and showed through.
          opening && 'pointer-events-none opacity-0',
          listPad,
        )}
        onScroll={handleScroll}
        // A list of calls in here scrolls by itself, and can hide a question.
        onScrollCapture={checkQuestions}
        onClickCapture={(event) => {
          pinInteractedRow(event)
          const target = event.target as Element
          const key = topLevelRowKey(target)
          if (key && !target.closest('[data-approval-actions]')) {
            usedRowsRef.current.add(key)
          }
        }}
        onFocusCapture={pinInteractedRow}
        onClick={(event) => {
          if (event.defaultPrevented) return
          const zoom = imageZoomTarget(event.target)
          if (zoom) setZoomedImage(zoom)
        }}
        onKeyDown={(event) => {
          if (event.defaultPrevented) return
          // The keys the browser scrolls a focused list up with.
          if (
            event.key === 'ArrowUp' ||
            event.key === 'PageUp' ||
            event.key === 'Home' ||
            (event.key === ' ' && event.shiftKey)
          ) {
            if (!event.repeat) touchedForOlder()
            headUp()
            return
          }
          if (event.key !== 'Enter' && event.key !== ' ') return
          const zoom = imageZoomTarget(event.target)
          if (!zoom) return
          event.preventDefault()
          setZoomedImage(zoom)
        }}
        onWheel={handleWheel}
        onMouseDown={handleMouseDown}
        onTouchStart={handleTouchStart}
        onTouchMove={handleTouchMove}
        onTouchEnd={clearTouchPosition}
        onTouchCancel={clearTouchPosition}
      >
        <div
          ref={contentRef}
          className="chat-message-stack mx-auto flex max-w-180 flex-col gap-y-6 @2xl:gap-y-8"
        >
          {header}
          {history && messages.length > 0 ? (
            <HistoryEdgeRow
              ref={topSentinelRef}
              history={history}
              startedBy={startedBy}
              onLoadOlder={onLoadOlder}
            />
          ) : null}
          {virtualItems
            ? rowsWithSpacers(
                virtualItems,
                virtualizer.getTotalSize(),
                (index) => renderFlatRow(flatRows[index], index),
                (key, slot) => <TranscriptSpacer key={key} slot={slot} />,
              )
            : flatRows.map(renderFlatRow)}
          {waitingMounted ? (
            <div
              className="chat-waiting-slot"
              data-active={Boolean(isThinking)}
              aria-hidden={!isThinking}
              inert={!isThinking ? true : undefined}
            >
              <div className="chat-waiting-slot-inner">
                <ModelWaitingIndicator
                  label={
                    waitingOnPerson
                      ? thinkingDetail
                      : (activity ?? thinkingDetail)
                  }
                  active={Boolean(isThinking)}
                  calm={waitingOnPerson}
                  turnKey={turnKey}
                />
              </div>
            </div>
          ) : null}
        </div>
      </section>
      {opening ? (
        // The same skeleton as ChatPanel's "conversation not yet loaded"
        // state, so the two waits read as one to the reader.
        <div
          data-transcript-loading=""
          aria-live="polite"
          className={cn(
            'pointer-events-none absolute inset-0 overflow-hidden transition-opacity duration-[var(--motion-duration-control)]',
            openingIndicator ? 'opacity-100' : 'opacity-0',
          )}
        >
          <ConversationSkeleton />
        </div>
      ) : null}
      {tailState === 'paused' ? (
        <div className="absolute bottom-3 left-1/2 z-10 -translate-x-1/2">
          <JumpPill
            tone={hasPendingApproval ? 'warn' : 'default'}
            onClick={
              hasPendingApproval ? handleJumpToAction : handleJumpToLatest
            }
            aria-label={
              hasPendingApproval
                ? 'jump to action required'
                : 'jump to latest message'
            }
            icon={<ArrowDown aria-hidden="true" className="text-current" />}
          >
            {hasPendingApproval ? 'action required' : 'latest'}
          </JumpPill>
        </div>
      ) : null}
    </div>
  )
}

/** Stands in for unmounted rows; a flex child, so it brings one gap itself. */
function TranscriptSpacer({ slot }: { slot: number }) {
  return (
    <div
      aria-hidden="true"
      data-transcript-spacer=""
      style={{ height: `max(0px, calc(${slot}px - var(--chat-stack-gap)))` }}
    />
  )
}

/**
 * The row above the first message: the top edge of the loaded window. It
 * keeps one fixed height whatever it says, so switching from "loading" to a
 * loaded page does not itself move the content the prepend restoration is
 * measuring. It also carries the infinite-scroll sentinel (the forwarded
 * ref), which therefore sits exactly at the edge of what is loaded.
 */
const HistoryEdgeRow = forwardRef<
  HTMLDivElement,
  {
    history: NonNullable<Conversation['history']>
    startedBy?: string
    onLoadOlder?: () => void
  }
>(function HistoryEdgeRow({ history, startedBy, onLoadOlder }, ref) {
  const state = history.loadingOlder
    ? 'loading'
    : history.error
      ? 'error'
      : history.hasMore
        ? 'more'
        : 'beginning'
  return (
    <div
      ref={ref}
      data-history-edge={state}
      className="flex h-6 items-center justify-center font-mono text-meta text-ink-ghost"
      aria-live="polite"
    >
      {state === 'loading' ? (
        <span className="animate-pulse">loading earlier messages…</span>
      ) : state === 'error' ? (
        <span className="flex items-center gap-2">
          <span className="text-warn">earlier messages failed to load</span>
          {onLoadOlder ? (
            <Pressable
              onClick={onLoadOlder}
              className={HISTORY_EDGE_BUTTON_CLASS}
            >
              retry
            </Pressable>
          ) : null}
        </span>
      ) : state === 'beginning' ? (
        <span className="truncate" title={startedBy}>
          {startedBy ?? 'beginning of conversation'}
        </span>
      ) : onLoadOlder ? (
        // The explicit path to older history: the only one when the page is
        // too short to scroll, and a visible promise that nothing loads on
        // its own while the reader sits at the tail.
        <Pressable onClick={onLoadOlder} className={HISTORY_EDGE_BUTTON_CLASS}>
          load earlier messages
        </Pressable>
      ) : null}
    </div>
  )
})

interface FunctionCallGroupProps {
  row: TimelineActivityGroupRow
  /** By id, what a closed fold leaves in sight: only that, and no line that
   *  counts it. */
  kept?: ReadonlySet<string>
  renderers: ReturnType<typeof useFunctionCallRenderers>
  registrations: ReadonlyMap<string, ObserverRegistration>
  reducedMotion: boolean
  livePhaseChildKeys: ReadonlySet<string>
  /** This row's key in the window, stable as older calls merge into it. */
  groupKey: string
  /** The reader's choices by group key, outliving this group's mount. */
  expandedGroups: Map<string, boolean>
  /** The detail level already left out what a fold would: nothing folds. */
  keepsEveryCall: boolean
  /** The turn ended, or something other than a thought came after this batch. */
  agentMovedOn: boolean
  readerIsIn: (element: HTMLElement | null) => boolean
  defaultOpenCalls?: boolean
  onResolveApproval?: MessageListProps['onResolveApproval']
  onAlwaysAllow?: MessageListProps['onAlwaysAllow']
  onResolveFilesystemAccess?: MessageListProps['onResolveFilesystemAccess']
  onManageFilesystemAccess?: MessageListProps['onManageFilesystemAccess']
  workingDir?: string | null
  agentName?: string
  /** External landing target — a hidden matching item expands the group. */
  focusMessageId?: string | null
  /** Waiting question cards: shown even while the batch is folded, so the
   *  composer's notice always has a card to land on. */
  awaitingQuestionIds?: ReadonlySet<string>
  onLoadActivityEntries?: MessageListProps['onLoadActivityEntries']
  onShowObservers?: () => void
}

function useDwelledActivityKeys(
  desiredKeys: ReadonlySet<string>,
  reducedMotion: boolean,
): ReadonlySet<string> {
  const signature = `${reducedMotion ? 'reduced' : 'motion'}\u0000${[
    ...desiredKeys,
  ].join('\u0000')}`
  const [presenceState, setPresenceState] = useState(() => ({
    desiredKeys: new Set(desiredKeys) as ReadonlySet<string>,
    retainedKeys: new Set(desiredKeys) as ReadonlySet<string>,
    signature,
  }))
  const timersRef = useRef(new Map<string, number>())
  let renderedPresenceState = presenceState

  if (presenceState.signature !== signature) {
    renderedPresenceState = {
      desiredKeys: new Set(desiredKeys),
      retainedKeys: reducedMotion
        ? new Set(desiredKeys)
        : new Set([...presenceState.retainedKeys, ...desiredKeys]),
      signature,
    }
    setPresenceState(renderedPresenceState)
  }

  useEffect(() => {
    if (reducedMotion) {
      for (const timer of timersRef.current.values()) window.clearTimeout(timer)
      timersRef.current.clear()
      return
    }

    for (const key of renderedPresenceState.desiredKeys) {
      const timer = timersRef.current.get(key)
      if (timer === undefined) continue
      window.clearTimeout(timer)
      timersRef.current.delete(key)
    }
    for (const key of renderedPresenceState.retainedKeys) {
      if (
        renderedPresenceState.desiredKeys.has(key) ||
        timersRef.current.has(key)
      ) {
        continue
      }
      const timer = window.setTimeout(() => {
        timersRef.current.delete(key)
        setPresenceState((current) => {
          if (current.desiredKeys.has(key) || !current.retainedKeys.has(key)) {
            return current
          }
          const next = new Set(current.retainedKeys)
          next.delete(key)
          return { ...current, retainedKeys: next }
        })
      }, ACTIVITY_RESULT_DWELL_MS)
      timersRef.current.set(key, timer)
    }
  }, [reducedMotion, renderedPresenceState])

  useEffect(
    () => () => {
      for (const timer of timersRef.current.values()) window.clearTimeout(timer)
      timersRef.current.clear()
    },
    [],
  )

  return renderedPresenceState.retainedKeys
}

/**
 * A sequence of agent calls reads as one phase: a line that counts the functions
 * it called, and the calls as lines under it; one call alone is its line. A
 * batch seen live opens in full until the agent moves past it; a settled batch
 * keeps the latest call plus any rich-display, approval, or live call visible,
 * and the header chevron restores every call in chronological order. The
 * assistant's intermediate prose stays normal prose after the lines and doubles
 * as the batch summary.
 */
function FunctionCallGroup({
  row,
  kept,
  renderers,
  registrations,
  reducedMotion,
  livePhaseChildKeys,
  groupKey,
  expandedGroups,
  keepsEveryCall,
  agentMovedOn,
  readerIsIn,
  defaultOpenCalls,
  onResolveApproval,
  onAlwaysAllow,
  onResolveFilesystemAccess,
  onManageFilesystemAccess,
  workingDir,
  agentName,
  focusMessageId,
  awaitingQuestionIds,
  onLoadActivityEntries,
  onShowObservers,
}: FunctionCallGroupProps) {
  // Only the set of calls whose item runs: a notice that changes nothing
  // there does not redraw the group.
  const liveBackgroundCalls = useLiveBackgroundCalls()
  // A batch observed live opens in full: its rows arrive one by one and the
  // reader watches them settle. Once the agent moves past it, and for a settled
  // batch from the transcript, it folds to its latest call (plus anything a
  // renderer keeps on display) behind the header, where "Called 11 functions"
  // and a chevron say what is there.
  const live = row.items.some(
    (item) =>
      item.kind === 'function-call' &&
      (item.message.running === true || item.message.pendingApproval === true),
  )
  // A phase of nothing but observer activity counts what it observed; one
  // with calls in it says what it called.
  const observedOnly = row.items.every(
    (item) => item.kind === 'observer-activity',
  )
  const noun = observedOnly
    ? row.items.length === 1
      ? 'event'
      : 'events'
    : row.items.length === 1
      ? 'function'
      : 'functions'
  const failedCount = row.items.filter(
    (item) =>
      item.kind === 'function-call' && callFailed(renderers, item.message),
  ).length
  // Mounting settled means the window brought it back or history landed:
  // nothing in it is arriving, so nothing in it animates in.
  const [mountedSettled] = useState(!live)
  const [opened, setExpanded] = useState(
    () => expandedGroups.get(groupKey) ?? (!!defaultOpenCalls || live),
  )
  const expanded = opened && !kept
  const sectionRef = useRef<HTMLElement>(null)
  const contentId = useId()
  const listRef = useRef<HTMLDivElement>(null)
  // A renderer that keeps its calls visible while the phase is collapsed
  // (`metadata.display`) is decided by function id alone for a placeholder:
  // there is nothing to `tryRender` yet, and the call must be fetched anyway
  // so the display can draw it.
  const hasDisplayRenderer = (functionId: string) =>
    renderers.some(
      (renderer) =>
        renderer.isMatch(functionId) && renderer.metadata?.display === true,
    )
  const latestItems = collapsedTimelineActivities(row.items, (call) => {
    if (keepsEveryCall || awaitingQuestionIds?.has(call.id)) return true
    // A call whose shell or monitor still runs keeps its chip or live card
    // in sight in a folded batch (acp-agents §3.4, §4).
    if (call.functionCallId && liveBackgroundCalls.has(call.functionCallId))
      return true
    // Observe receipts stay visible as durable activity receipts without
    // opting the engine renderer into the richer `display` presentation.
    if (call.functionId === 'harness::observe') return true
    if (call.unloaded) return hasDisplayRenderer(call.functionId)

    const rendered = firstRendered(renderers, (renderer) => {
      if (!renderer.isMatch(call.functionId) || call.pendingApproval)
        return null
      return call.running
        ? (renderer.tryRenderRunning ?? renderer.tryRender)(call)
        : renderer.tryRender(call)
    })
    return rendered?.renderer.metadata?.display === true
  })
  const collapsedItems = kept
    ? row.items.filter((item) => kept.has(item.message.id))
    : latestItems
  const collapsedKeyValues = collapsedItems.map(timelineActivityPresentationKey)
  const collapsedKeySignature = collapsedKeyValues.join('\u0000')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the primitive signature is the set's semantic identity.
  const collapsedKeys = useMemo(
    () => new Set(collapsedKeyValues),
    [collapsedKeySignature],
  )
  // External landing (trace → "go to message"): a target hidden behind the
  // collapse must have a DOM row in the same render the request resolves, so
  // the reveal happens here, via the render-phase setState pattern. Latched
  // through `expanded` — not derived — so consuming the request doesn't
  // re-collapse the revealed row. An absorbed observer notification is this
  // row's transcript entry too, so it counts as a match.
  const ownsFocusTarget = (item: (typeof row.items)[number]) =>
    item.message.id === focusMessageId ||
    (item.kind === 'observer-activity' &&
      item.notification?.id === focusMessageId)
  // A run of observer events shows as an eye and a count that opens the side
  // panel. One event shows as itself: its text is the news.
  const rollsUp = observedOnly && !!onShowObservers && row.items.length > 1
  if (
    !expanded &&
    focusMessageId != null &&
    (rollsUp || !collapsedItems.some(ownsFocusTarget)) &&
    row.items.some(ownsFocusTarget)
  ) {
    // A landing needs the target's row on screen: the roll-up has none.
    setExpanded(true)
  }
  const toolList = useToolList(
    listRef,
    row.items.some(ownsFocusTarget) ? (focusMessageId ?? null) : null,
  )
  // A batch that ran live folds when it is over, as a reload would show it,
  // unless the reader chose or is in it. Read once, when it finishes. One that
  // mounted settled has nothing to fold: if open, a landing just revealed it.
  const over = !live && agentMovedOn
  // biome-ignore lint/correctness/useExhaustiveDependencies: fires when the batch finishes; the rest is read at that moment.
  useLayoutEffect(() => {
    if (!over || mountedSettled || defaultOpenCalls) return
    if (expandedGroups.has(groupKey)) return
    if (!toolList.isRead() && !readerIsIn(sectionRef.current)) {
      setExpanded(false)
    }
  }, [over])
  const hiddenCount = row.items.length - collapsedItems.length
  const canCollapse = hiddenCount > 0
  // Placeholders the collapsed view shows anyway are fetched by MessageList
  // when their page arrives. The rest wait for their card to open or "show
  // all"; the store dedupes ids still in flight.
  const unloadedCalls = row.items.flatMap((item) =>
    item.kind === 'function-call' && item.message.unloaded
      ? [item.message]
      : [],
  )
  const requestedEntryIdsRef = useRef(new Set<string>())
  // `retry` bypasses this group's once-per-id set: "show all" and a card
  // opening are explicit asks, and a placeholder still standing after an
  // earlier request means that fetch failed, so asking again is the retry.
  // The store dedupes ids still in flight, so a double click costs nothing.
  const requestEntries = (
    calls: readonly FunctionCallMessage[],
    retry = false,
  ) => {
    if (!onLoadActivityEntries) return
    const ids = unloadedEntryIds(calls).filter(
      (id) => retry || !requestedEntryIdsRef.current.has(id),
    )
    if (ids.length === 0) return
    for (const id of ids) requestedEntryIdsRef.current.add(id)
    return onLoadActivityEntries(ids)
  }
  // A placeholder the folded batch keeps in sight because its background
  // shell or monitor still runs: fetched once, so the row shows its title
  // and command, not a bare function id. (The batch's last call stays the
  // lazy skeleton it always was; `display` placeholders MessageList fetches.)
  // What a fold leaves in sight is read as well: it is there to be seen.
  const keptUnloaded = expanded
    ? []
    : collapsedItems.flatMap((item) =>
        item.kind === 'function-call' &&
        item.message.unloaded &&
        (kept ||
          (item.message.functionCallId !== undefined &&
            liveBackgroundCalls.has(item.message.functionCallId)))
          ? [item.message]
          : [],
      )
  const keptUnloadedSignature = keptUnloaded
    .map((call) => call.id)
    .join('\u0000')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the ids' signature is the set's identity; requestEntries asks once per id.
  useEffect(() => {
    if (keptUnloaded.length > 0) void requestEntries(keptUnloaded)
  }, [keptUnloadedSignature])
  const toggleExpanded = () => {
    if (!expanded) requestEntries(unloadedCalls, true)
    expandedGroups.set(groupKey, !expanded)
    setExpanded(!expanded)
  }
  const presentedKeyValues = expanded
    ? row.items.map(timelineActivityPresentationKey)
    : collapsedKeyValues
  const presentedKeySignature = presentedKeyValues.join('\u0000')
  // Track expanded rows as desired presence too. When “show latest” is
  // clicked, they then remain mounted for the closing track instead of
  // disappearing before their 1fr → 0fr transition can paint.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the primitive signature is the set's semantic identity.
  const presentedKeys = useMemo(
    () => new Set(presentedKeyValues),
    [presentedKeySignature],
  )
  const retainedKeys = useDwelledActivityKeys(presentedKeys, reducedMotion)
  let visibleOrdinal = 0
  const presentedItems = row.items.map((item, index) => {
    const key = timelineActivityPresentationKey(item)
    const semanticVisible = expanded || collapsedKeys.has(key)
    const mounted = semanticVisible || retainedKeys.has(key)
    const ordinal = semanticVisible ? visibleOrdinal++ : -1
    return { item, index, key, semanticVisible, mounted, ordinal }
  })

  // Consecutive observes fold into one "Observing N functions" row whose
  // second line names them all; one observe on its own stays itself.
  const presentedSegments: (typeof presentedItems)[] = []
  for (const entry of presentedItems) {
    const previous = presentedSegments.at(-1)
    const observe =
      entry.item.kind === 'function-call' && isObserveCall(entry.item.message)
    const previousObserve =
      previous?.[0].item.kind === 'function-call' &&
      isObserveCall(previous[0].item.message)
    if (previous && observe && previousObserve) previous.push(entry)
    else presentedSegments.push([entry])
  }
  const renderActivity = ({
    item,
    index,
    key,
  }: (typeof presentedItems)[number]) => {
    const message = item.message
    const notification =
      item.kind === 'observer-activity' ? item.notification : undefined
    return (
      <LiveTimelineRow
        // An item that absorbed its observer notification represents two
        // transcript entries; the row carries both ids.
        messageRow={
          notification ? `${message.id} ${notification.id}` : message.id
        }
        animate={!reducedMotion && livePhaseChildKeys.has(key)}
        staggerIndex={index}
      >
        <Message
          message={message}
          agentName={agentName}
          observerNotification={notification}
          registration={
            registrations.get(message.id) ??
            (notification ? registrations.get(notification.id) : undefined)
          }
          defaultOpenCalls={defaultOpenCalls}
          waitingOnPerson={awaitingQuestionIds?.has(message.id) ?? false}
          onLoadDetails={
            item.kind === 'function-call'
              ? () => requestEntries([item.message], true)
              : undefined
          }
          onResolveApproval={onResolveApproval}
          onAlwaysAllow={onAlwaysAllow}
          onResolveFilesystemAccess={onResolveFilesystemAccess}
          onManageFilesystemAccess={onManageFilesystemAccess}
          workingDir={workingDir}
        />
      </LiveTimelineRow>
    )
  }

  if (rollsUp && !expanded) {
    const label = `${row.items.length} observer ${noun}`
    // Which observers the run came from, most recent first: two names, then
    // a count, so a run from several observers says so.
    const names: string[] = []
    for (let i = row.items.length - 1; i >= 0; i--) {
      const fired = row.items[i].message
      const name =
        fired.role === 'system' && fired.observer
          ? observerDisplayName({
              action: fired.observer.action,
              label: fired.observer.label,
              functionId: fired.observer.function_id,
            }) || undefined
          : undefined
      if (name && !names.includes(name)) names.push(name)
    }
    const sources =
      names.length > 2
        ? `${names.slice(0, 2).join(', ')} +${names.length - 2}`
        : names.join(', ')
    return (
      <section ref={sectionRef} data-observer-rollup="">
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="quiet"
                onClick={onShowObservers}
                aria-label={`${label}${sources ? ` from ${sources}` : ''} · show in Observers`}
                className="-ml-3 max-w-full"
              >
                <ObserverIcon
                  aria-hidden
                  className="size-4 shrink-0 fill-warn"
                />
                <span className="font-medium text-ink tabular-nums">
                  {row.items.length}
                </span>
                <span>{noun}</span>
                {sources ? (
                  <span className="min-w-0 truncate" data-observer-sources="">
                    · {sources}
                  </span>
                ) : null}
              </Button>
            }
          />
          <TooltipContent side="bottom">Show in Observers</TooltipContent>
        </Tooltip>
      </section>
    )
  }

  return (
    <section
      ref={sectionRef}
      onClickCapture={(event) => {
        // Opening or using a call is a choice to keep this batch open, or the
        // fold would discard it. Answering an approval is not: that is the
        // batch moving along, and it can fold like any other.
        const target = event.target as Element
        if (
          target.closest('.chat-activity-item') &&
          !target.closest('[data-approval-actions]')
        ) {
          expandedGroups.set(groupKey, expanded)
        }
      }}
      className="chat-tool-group"
      data-function-call-group=""
      data-function-call-count={row.items.length}
      data-mounted-settled={mountedSettled ? '' : undefined}
      data-expanded={expanded}
      data-kept={kept ? '' : undefined}
      data-can-collapse={canCollapse}
      data-live={live}
    >
      <Pressable
        aria-expanded={expanded}
        aria-disabled={!canCollapse || undefined}
        aria-label={`${observedOnly ? 'Observed' : 'Agent called'} ${row.items.length} ${noun} · ${expanded ? 'show latest' : 'show all'}`}
        aria-controls={contentId}
        onClick={canCollapse ? toggleExpanded : undefined}
        tabIndex={canCollapse ? undefined : -1}
        className="chat-tool-group__head"
      >
        <TimelineActivityTrail
          kind={observedOnly ? 'observer-fired' : 'function'}
        />
        <span className="chat-tool-group__label">
          <span className="chat-call-disclosure-label">
            <span data-active={live} aria-hidden={!live}>
              {observedOnly ? 'Observing' : 'Calling'}
            </span>
            <span data-active={!live} aria-hidden={live}>
              {observedOnly ? 'Observed' : 'Called'}
            </span>
          </span>
          <AnimatedCount
            value={row.items.length}
            reducedMotion={reducedMotion}
          />
          {/* iii has functions, not "tools": the batch says what it called. */}
          <span>{noun}</span>
        </span>
        {failedCount > 0 ? (
          <span
            className="chat-tool-group__failed"
            data-failed-count={failedCount}
          >
            {failedCount} failed
          </span>
        ) : null}
        <ChevronDown
          aria-hidden="true"
          className="chat-tool-group__chevron size-4"
        />
      </Pressable>
      <div
        ref={listRef}
        id={contentId}
        className="chat-tool-group__list"
        onScroll={toolList.onScroll}
        data-function-call-group-calls=""
      >
        {presentedSegments.map((segment) => {
          const first = segment[0]
          const semanticVisible = segment.some((entry) => entry.semanticVisible)
          const mounted = segment.some((entry) => entry.mounted)
          const ordinal =
            segment.find((entry) => entry.semanticVisible)?.ordinal ?? -1
          return (
            // A run keeps its first member's key, so a lone observe that a
            // second one joins becomes the run without remounting its slot.
            <div
              key={first.key}
              className="chat-activity-item"
              data-visible={semanticVisible}
              data-mounted={mounted}
              data-stacked={ordinal > 0}
              data-archiving={mounted && !semanticVisible}
              aria-hidden={!semanticVisible}
              inert={!semanticVisible ? true : undefined}
            >
              <div className="chat-activity-item-inner">
                {!mounted ? null : segment.length === 1 ? (
                  renderActivity(first)
                ) : (
                  <ObserveRunCard
                    calls={segment.map(
                      (entry) => entry.item.message as FunctionCallMessage,
                    )}
                    defaultOpen={defaultOpenCalls}
                    forceOpen={segment.some(
                      ({ item }) =>
                        ownsFocusTarget(item) ||
                        (item.kind === 'function-call' &&
                          item.message.pendingApproval === true),
                    )}
                    onOpen={() =>
                      requestEntries(
                        segment.map(
                          (entry) => entry.item.message as FunctionCallMessage,
                        ),
                        true,
                      )
                    }
                  >
                    {segment.map((entry) => (
                      <Fragment key={entry.key}>
                        {renderActivity(entry)}
                      </Fragment>
                    ))}
                  </ObserveRunCard>
                )}
              </div>
            </div>
          )
        })}
      </div>
    </section>
  )
}

/** The call count rolls to its next value instead of being replaced. */
function AnimatedCount({
  value,
  reducedMotion,
}: {
  value: number
  reducedMotion: boolean
}) {
  return (
    <span className="chat-tool-group__count">
      <AnimatePresence initial={false} mode="popLayout">
        <motion.span
          key={value}
          initial={
            reducedMotion ? false : { y: 8, opacity: 0, filter: 'blur(2px)' }
          }
          animate={{ y: 0, opacity: 1, filter: 'blur(0px)' }}
          exit={
            reducedMotion
              ? undefined
              : { y: -8, opacity: 0, filter: 'blur(2px)' }
          }
          transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
        >
          {value}
        </motion.span>
      </AnimatePresence>
    </span>
  )
}

type ChatCtx = ReturnType<typeof useConversationsCtxOptional>

/**
 * Map harness presence + the model catalog (from ConversationsContext) onto an
 * `EmptyState` variant. Loading flags hold the `ready` hero so the first paint
 * never flashes an install/configure prompt before the probes resolve.
 */
export function resolveEmptyState(
  ctx: ChatCtx,
  density: 'route' | 'dock',
  onConfigureProvider?: () => void,
  directory?: Pick<
    EmptyStateProps,
    | 'workingDir'
    | 'onWorkingDirChange'
    | 'workingDirError'
    | 'defaultWorkingDir'
    | 'worktreePicker'
  >,
  ownModelList = false,
): EmptyStateProps {
  if (!ctx) return { variant: 'ready', density, ...directory }

  const { harnessStatus, modelOptions, catalogLoading } = ctx
  const base: EmptyStateProps = {
    variant: 'ready',
    density,
    errorMessage: harnessStatus.error,
    action: harnessStatus.action ?? undefined,
    onInstallHarness: harnessStatus.install,
    onStartHarness: harnessStatus.start,
    onUpdateHarness: harnessStatus.updateAndStart,
    onRetryInstall: harnessStatus.retry,
    installNote: harnessStatus.note,
    onConfigureProvider,
    ...directory,
  }

  if (harnessStatus.error) return { ...base, variant: 'install-failed' }
  if (harnessStatus.installing) return { ...base, variant: 'installing' }
  if (harnessStatus.loading) return base
  // Declared in compose but down: an add would change nothing, so offer a
  // start (or an update and start) instead.
  if (harnessStatus.stopped) return { ...base, variant: 'harness-stopped' }
  if (!harnessStatus.present) return { ...base, variant: 'no-harness' }
  // iii's catalog says nothing about a chat that runs on another harness.
  if (ownModelList || catalogLoading) return base
  if (modelOptions.length === 0) return { ...base, variant: 'no-provider' }
  return base
}
