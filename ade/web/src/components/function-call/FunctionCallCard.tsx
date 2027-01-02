import { callState } from '@iii-dev/console-ui/row-words'
import {
  Check,
  ChevronDown,
  CircleAlert,
  Copy,
  Loader2,
} from '@iii-workers/icons'
import {
  type ReactNode,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { DrawnCheck } from '@/components/chat/ChatGlyphs'
import { CopyMessageButton } from '@/components/chat/CopyMessageButton'
import { ResultPictures } from '@/components/chat/MessagePicture'
import { SandboxErrorView } from '@/components/chat/sandbox/ErrorView'
import { parseSandboxErrorDisplay } from '@/components/chat/sandbox/parsers'
import { TimelineActivityTrail } from '@/components/chat/TimelineActivityTrail'
import {
  RowTitle,
  useRowTargetOpener,
} from '@/components/function-call/RowTitle'
import {
  firstNonNull,
  firstRendered,
  rawRedactor,
  rowSummaryOf,
  useFunctionCallRenderers,
} from '@/components/function-call/renderer-registry'
import {
  errorSubtitle,
  formatRowDuration,
  resultSummary,
  unreadOutput,
} from '@/components/function-call/row-summary'
import {
  ChromiumMissingAction,
  isChromiumMissingCall,
} from '@/components/onboarding/ChromiumMissingAction'
import { AlwaysAllowButton } from '@/components/permissions/AlwaysAllowButton'
import {
  type FilesystemAccessAction,
  FilesystemAccessPrompt,
} from '@/components/permissions/FilesystemAccessPrompt'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
} from '@/components/ui/CollapsibleCard'
import { Pressable } from '@/components/ui/Pressable'
import { Skeleton } from '@/components/ui/Skeleton'
import { StatusDot } from '@/components/ui/StatusDot'
import { useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'
import { useFunctionTitle } from '@/lib/function-titles'
import { briefOutput } from '@/lib/sessions/brief-rows'
import { JsonHighlight } from '@/lib/syntax'
import { cn } from '@/lib/utils'
import { withoutSecrets } from '@/lib/without-secrets'
import type { FunctionCallMessage as FunctionCallMessageType } from '@/types/chat'
import type { FunctionCallRowSummary } from '@/types/injectable-ui'
import {
  OBSERVE_FUNCTION_ID,
  type ObserveRowTitle,
  observeRowTitle,
} from './observe-title'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/**
 * FunctionCallCard — the canonical rendering of one iii function call:
 * one row of a function call group (ƒ marker, title, settled facts, status glyph,
 * chevron) that opens to the per-family view or the request/response
 * panes, the function identity strip, and the optional approval bar.
 *
 * Location-agnostic by design: it is props-only (no chat store, no session
 * context). Chat renders it from live session messages; TracesV2 renders it
 * in the span info tab by synthesizing a `FunctionCallMessage` from an OTel
 * span (`packages/traces-ui/src/lib/functionCallFromSpan.ts`); any other surface can
 * do the same — `FunctionCallMessage` (types/chat.ts) is a plain data shape
 * whose base is just `{ id, createdAt }`.
 */
interface FunctionCallCardProps {
  message: FunctionCallMessageType
  defaultOpen?: boolean
  /** The call settled but its card waits on the person (an open question):
   *  the row shows the waiting dot and says so, not a done check. */
  waitingOnPerson?: boolean
  /**
   * Hydrate historical arguments/results when an unloaded card opens. May
   * resolve to whether the read succeeded; `false` swaps the skeleton for a
   * retry row instead of leaving the card loading forever.
   */
  onLoadDetails?: () => Promise<boolean> | undefined
  /**
   * Approve handler. May be sync or async; the component shows a
   * `submitting…` state while the promise resolves and a red error row
   * if it rejects. Wire the actual `approval::resolve` call here.
   */
  onApprove?: () => void | Promise<void>
  onDeny?: () => void | Promise<void>
  /**
   * Approve + add to per-conversation always-allow list. When provided,
   * an "always allow" button renders next to approve/deny. Destructive
   * function ids gate on a confirmation modal inside the button.
   */
  onAlwaysAllow?: () => void | Promise<void>
  /**
   * Resolve a filesystem-access grant request (see `message.filesystemAccess`).
   * When set alongside `message.filesystemAccess`, replaces the standard
   * approve/deny/always row with `FilesystemAccessPrompt`.
   */
  onResolveFilesystemAccess?: (
    action: FilesystemAccessAction,
  ) => void | Promise<void>
  /** Opens the filesystem-access management dialog (§5 of the spec). */
  onManageFilesystemAccess?: () => void
  /** Conversation's session workspace — shown as "always allowed" context. */
  workingDir?: string | null
}

/**
 * The error panel the first-party families draw for their own failures, for
 * a settled call no renderer drew. Only an `{ error }` envelope (how a failed
 * call settles) reaches the parser: a success value that merely looks like a
 * denial, flat or inside `{ content, details }`, must not read as one.
 */
function unhandledErrorView(output: unknown): ReactNode | null {
  if (!isErrorOutput(output)) return null
  const display = parseSandboxErrorDisplay(output)
  return display ? <SandboxErrorView display={display} /> : null
}

/**
 * Soft failures ride on `fcall-end.output` as `{ error: { kind, ... } }`
 * (see PLAYGROUND.md "Error semantics"). The shape isn't typed beyond
 * `unknown`, so this guard stays narrow on purpose.
 */
export function isErrorOutput(v: unknown): boolean {
  return (
    !!v &&
    typeof v === 'object' &&
    !Array.isArray(v) &&
    'error' in (v as Record<string, unknown>)
  )
}

/**
 * A call that was refused and never executed: by a person at the approval
 * gate, by a rule, or by the chat's own policy. The reason rides in the
 * result's `details`, which `functionResultOutput` preserves under
 * `error.details` on both the live pairing and the reload path — so this is
 * detectable from the output alone, unlike a genuine run error.
 */
export function isDeniedOutput(v: unknown): boolean {
  return callState({ output: v }) === 'declined'
}

function formatJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

/**
 * Parse a string that IS a JSON object/array — a double-encoded payload
 * (e.g. a model passing `payload` as a stringified object). Scalars stay
 * strings on purpose; only structure benefits from re-rendering.
 */
export function parseEmbeddedJson(s: string): unknown | undefined {
  const t = s.trim()
  if (!t.startsWith('{') && !t.startsWith('[')) return undefined
  try {
    return JSON.parse(t) as unknown
  } catch {
    return undefined
  }
}

/**
 * The iii function-result envelope: `{ content: [{type:"text", text}...],
 * details? }`. Rendered raw, `content[].text` shows as an escaped one-line
 * JSON string that usually duplicates `details` — so the pane unwraps it:
 * texts render as text (or parsed JSON), details as its own section.
 * Returns null for anything else (extra keys, non-text blocks) so unknown
 * shapes keep the truthful raw rendering.
 */
export function resultEnvelope(
  v: unknown,
): { texts: string[]; details: unknown } | null {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return null
  const o = v as Record<string, unknown>
  if (!Array.isArray(o.content)) return null
  if (Object.keys(o).some((k) => k !== 'content' && k !== 'details'))
    return null
  const texts: string[] = []
  for (const block of o.content) {
    if (!block || typeof block !== 'object') return null
    const b = block as Record<string, unknown>
    if (b.type !== 'text' || typeof b.text !== 'string') return null
    texts.push(b.text)
  }
  if (texts.length === 0 && isEmptyValue(o.details)) return null
  return { texts, details: o.details }
}

type Primitive = string | number | boolean | null

function isPrimitive(v: unknown): v is Primitive {
  return (
    v === null ||
    typeof v === 'string' ||
    typeof v === 'number' ||
    typeof v === 'boolean'
  )
}

/**
 * `null`, `undefined`, `""`, `[]`, and `{}` count as empty so we can render a
 * compact "· empty" header instead of a noisy `{}` JSON block. `null` is
 * intentionally treated as empty (the user-facing concept is "no input"); the
 * primitive `null` rendering would otherwise show the literal text "null".
 */
function isEmptyValue(v: unknown): boolean {
  if (v === null || v === undefined) return true
  if (typeof v === 'string') return v.length === 0
  if (Array.isArray(v)) return v.length === 0
  if (typeof v === 'object') {
    return Object.keys(v as Record<string, unknown>).length === 0
  }
  return false
}

function singlePrimitiveField(
  v: unknown,
): { key: string; value: Primitive } | null {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return null
  const entries = Object.entries(v as Record<string, unknown>)
  if (entries.length !== 1) return null
  const [key, value] = entries[0]
  if (!isPrimitive(value)) return null
  return { key, value }
}

function formatPrimitive(v: Primitive): string {
  if (v === null) return 'null'
  return String(v)
}

/**
 * Branch the function-id label across the renderer registry — injected
 * renderers first, then the first-party families. The default
 * (unbranded) span keeps unknown ids readable.
 */
function FunctionIdLabel({ functionId }: { functionId: string }) {
  const renderers = useFunctionCallRenderers()
  for (const renderer of renderers) {
    const Label = renderer.FunctionIdLabel
    if (Label && renderer.isMatch(functionId)) {
      return <Label functionId={functionId} />
    }
  }
  return <span className="text-ink">{functionId}</span>
}

/** `unanswered`: the turn ended without a result for the call. It wears no
 *  glyph, since nobody knows whether it ran. */
export type FunctionCallStatus =
  | 'pending'
  | 'running'
  | 'error'
  | 'done'
  | 'unanswered'

interface RendererLayer {
  key: string
  node: ReactNode
}

interface RendererSwapState {
  outgoing: RendererLayer | null
  target: 'terminal' | 'display'
}

/**
 * A worker may expose a full running terminal and a compact settled display.
 * Keep the outgoing presentation for one state-swap while the incoming node
 * mounts in the same host-owned slot. Renderers that keep the same
 * presentation key (FileChangesCard, for example) reconcile normally and
 * preserve their local state instead of being remounted.
 */
function FunctionRendererPresence({
  children,
  presentation,
}: {
  children: ReactNode
  presentation: 'terminal' | 'display'
}) {
  const reducedMotion = useMediaQuery('(prefers-reduced-motion: reduce)')
  const committedLayerRef = useRef<RendererLayer>({
    key: presentation,
    node: children,
  })
  const [swapState, setSwapState] = useState<RendererSwapState>(() => ({
    outgoing: null,
    target: presentation,
  }))
  let renderedSwapState = swapState

  // React explicitly supports adjusting a component's own state during
  // render. Unlike mutating refs here, this update is discarded if a
  // concurrent render is abandoned; committedLayerRef always describes the
  // presentation users actually saw.
  if (swapState.target !== presentation) {
    renderedSwapState = {
      target: presentation,
      outgoing: reducedMotion ? null : committedLayerRef.current,
    }
    setSwapState(renderedSwapState)
  }

  useLayoutEffect(() => {
    committedLayerRef.current = { key: presentation, node: children }
  }, [children, presentation])

  useEffect(() => {
    if (!renderedSwapState.outgoing) return
    const swapDuration = Number.parseFloat(
      getComputedStyle(document.documentElement).getPropertyValue(
        '--duration-quick',
      ),
    )
    const timer = window.setTimeout(
      () =>
        setSwapState((current) =>
          current.target === presentation
            ? { ...current, outgoing: null }
            : current,
        ),
      reducedMotion ? 0 : Number.isFinite(swapDuration) ? swapDuration : 150,
    )
    return () => window.clearTimeout(timer)
  }, [presentation, reducedMotion, renderedSwapState.outgoing])

  return (
    <div
      className="function-renderer-presence"
      data-transitioning={Boolean(renderedSwapState.outgoing)}
    >
      {renderedSwapState.outgoing ? (
        <div
          key={renderedSwapState.outgoing.key}
          className="function-renderer-presence__layer"
          data-layer="outgoing"
          aria-hidden="true"
          inert
        >
          {renderedSwapState.outgoing.node}
        </div>
      ) : null}
      <div
        key={presentation}
        className="function-renderer-presence__layer"
        data-layer="current"
      >
        {children}
      </div>
    </div>
  )
}

/**
 * All status glyphs occupy one persistent slot. A state attribute changes
 * which layer is visible, giving CSS both the outgoing and incoming glyphs
 * for the spinner -> check/error handoff without delaying the real state.
 */
export function FunctionCallStatusIcon({
  status,
  waiting = false,
}: {
  status: FunctionCallStatus
  /** A settled call whose card still waits on the person wears the
   *  waiting dot, not the check. */
  waiting?: boolean
}) {
  return (
    <span
      aria-hidden="true"
      className="activity-status-icon chat-tool-row__status"
      data-status={waiting && status === 'done' ? 'pending' : status}
    >
      <span data-activity-status-layer="pending">
        <StatusDot tone="warn" />
      </span>
      <span data-activity-status-layer="running">
        <Loader2
          strokeWidth={2}
          className={cn(
            'size-4 text-ink-faint motion-reduce:animate-none',
            status === 'running' && 'animate-spin',
          )}
        />
      </span>
      <span data-activity-status-layer="error">
        <CircleAlert strokeWidth={2} className="size-4 text-alert" />
      </span>
      <span data-activity-status-layer="done">
        <DrawnCheck active={status === 'done'} className="size-4 text-ok" />
      </span>
    </span>
  )
}

interface FunctionCallRowTextProps {
  description?: string
  /** Replaces the title for a call iii names itself (`harness::observe`). */
  title?: ObserveRowTitle | null
  functionId: string
  status: FunctionCallStatus
  /** What follows the title, and whether it is drawn mono. */
  line: string | null
  mono: boolean
  /** A claiming renderer's `rowSummary` title; it wins over the description. */
  summaryTitle?: string
  /** The thing that title names, when this row can open it. */
  link?: FunctionCallRowSummary['link']
  onOpenLink?: (() => void | Promise<void>) | null
  /** The link could not be opened, and `line` says why. */
  linkFailed: boolean
  onOpening: () => (failure: string) => void
  /** Names the row's toggle where the text is not inside it. */
  textId?: string
  unresolvedTarget: boolean
}

/**
 * The row's title and what may follow it on the line. The title is what the
 * worker says happened (`rowSummary`), else the agent's short description, else
 * the function's published title, else its id. A worker's words are followed by
 * the description, and a call that waits for approval says both, the agent's
 * words marked as the agent's. A failure's reason fades in beside a title
 * already on screen.
 */
function FunctionCallRowText({
  description,
  title,
  functionId,
  status,
  line,
  mono,
  summaryTitle,
  link,
  onOpenLink = null,
  linkFailed,
  onOpening,
  textId,
  unresolvedTarget,
}: FunctionCallRowTextProps) {
  const functionTitle = useFunctionTitle(
    functionId,
    // A call that waits is approved by its id, not by what its worker calls it.
    status !== 'pending' &&
      !title &&
      functionId !== OBSERVE_FUNCTION_ID &&
      !summaryTitle &&
      !description &&
      !unresolvedTarget,
  )
  const worded = !title && functionId !== OBSERVE_FUNCTION_ID && !!summaryTitle
  const agentWords = title
    ? !('functionId' in title)
    : functionId !== OBSERVE_FUNCTION_ID && !worded && !!description
  // The row cuts a long summary title (often a whole command): hover shows it.
  // Under a function's own title it shows which function that is.
  const summaryShown = worded
    ? summaryTitle
    : functionTitle
      ? functionId
      : undefined
  // Why it failed or what it waits for: that is never pushed off the line.
  const reason =
    line !== null && (linkFailed || (status !== 'done' && status !== 'running'))
  return (
    <div
      className="chat-tool-row__text"
      id={textId}
      data-reason={reason || undefined}
    >
      <div className="chat-tool-row__title">
        <span
          className={cn(status === 'running' && 'function-call-shimmer')}
          title={summaryShown || undefined}
        >
          {status === 'pending' && agentWords ? (
            <span className="text-ink-faint">Agent says: </span>
          ) : null}
          {title && 'functionId' in title ? (
            <>
              Observing{' '}
              <span data-observe-target={title.functionId}>
                <FunctionIdLabel functionId={title.functionId} />
              </span>
            </>
          ) : title && 'intent' in title ? (
            `Observing ${title.intent}`
          ) : title ? (
            title.text
          ) : functionId === OBSERVE_FUNCTION_ID ? (
            // Nothing to name yet: still an observe, never the agent's prose.
            status === 'running' ? (
              'Observing…'
            ) : (
              'Observing a function'
            )
          ) : summaryTitle && link ? (
            <RowTitle
              title={summaryTitle}
              link={link}
              onOpen={onOpenLink}
              onOpening={onOpening}
            />
          ) : summaryTitle ? (
            summaryTitle
          ) : description ? (
            description
          ) : status === 'running' && unresolvedTarget ? (
            <span className="text-ink-faint">…</span>
          ) : functionTitle ? (
            functionTitle
          ) : (
            <FunctionIdLabel functionId={functionId} />
          )}
        </span>
      </div>
      <div
        className="chat-tool-row__subtitle"
        data-visible={line !== null}
        aria-hidden={line === null}
      >
        <span
          data-mono={mono || undefined}
          title={line ?? undefined}
          role={linkFailed ? 'alert' : undefined}
        >
          {line}
        </span>
      </div>
    </div>
  )
}

/** `4 results · 1.2s` once a call has settled; nothing while it runs. A
 *  question still open says `1 question · waiting for you` instead. */
function FunctionCallRowMeta({
  durationMs,
  output,
  status,
  waiting = false,
}: {
  durationMs?: number
  output: unknown
  status: FunctionCallStatus
  waiting?: boolean
}) {
  if (status !== 'done' && status !== 'error') return null
  const parts = [
    status === 'done' ? resultSummary(output) : null,
    waiting && status === 'done'
      ? 'waiting for you'
      : typeof durationMs === 'number'
        ? formatRowDuration(durationMs)
        : null,
  ].filter((part): part is string => part !== null)
  if (parts.length === 0) return null
  return <span className="chat-tool-row__meta">{parts.join(' · ')}</span>
}

/**
 * The strip under an opened call: the concrete function identity (the row
 * title is usually the agent's description) with a copy affordance, and,
 * when a worker's own view stands in for the payload, a toggle that opens
 * the raw request and response. The raw panes stay mounted behind a
 * zero-height track so the toggle animates and nothing re-renders.
 *
 * While the call waits for approval the strip stands under the title, open or
 * collapsed. It then writes the whole id out, which a worker's label may
 * shorten, and there is no response to show. A request with values its worker
 * hides (`hidden`) is only in the page while a person has it open.
 */
function FunctionCallRowFooter({
  functionId,
  pending = false,
  raw,
}: {
  functionId: string
  pending?: boolean
  raw?: {
    input: unknown
    output: unknown
    requestHint?: string
    hidden?: boolean
  }
}) {
  const [showRaw, setShowRaw] = useState(false)
  const rawId = useId()
  return (
    <div className="chat-tool-row__foot" data-function-call-footer="">
      <div className="chat-tool-row__foot-bar">
        <span className="chat-tool-row__fn">
          <span className="text-accent-ink italic font-semibold">ƒ</span>{' '}
          {pending ? (
            <span className="text-ink">{functionId}</span>
          ) : (
            <FunctionIdLabel functionId={functionId} />
          )}
        </span>
        <CopyMessageButton
          text={functionId}
          label="copy function id"
          className="chat-tool-row__fn-copy shrink-0"
        />
        {raw ? (
          <Pressable
            aria-expanded={showRaw}
            aria-controls={rawId}
            onClick={() => setShowRaw((value) => !value)}
            className="chat-tool-row__raw-toggle"
            data-message-action="toggle-raw"
          >
            {showRaw
              ? 'Hide raw'
              : raw.hidden
                ? 'Show raw with hidden values'
                : 'Show raw'}
          </Pressable>
        ) : null}
      </div>
      {raw ? (
        <div
          id={rawId}
          className="chat-tool-row__raw"
          data-visible={showRaw}
          aria-hidden={!showRaw}
          inert={showRaw ? undefined : true}
        >
          <div className="chat-tool-row__raw-inner">
            {raw.hidden && !showRaw ? null : (
              <ValuePane
                label="request"
                value={raw.input}
                hint={raw.requestHint}
                waiting={pending}
              />
            )}
            {pending ? null : (
              <ValuePane label="response" value={raw.output} stacked />
            )}
          </div>
        </div>
      ) : null}
    </div>
  )
}

/**
 * What the agent wrote for a waiting call, where the approval gate holds
 * another request. It is a click away, and not in the page before that: it can
 * have values the gate masks and the worker hides (`hidden`).
 */
function WrittenInput({ value, hidden }: { value: unknown; hidden?: boolean }) {
  const [shown, setShown] = useState(false)
  return (
    <>
      <div className="chat-tool-row__foot-bar">
        <Pressable
          aria-expanded={shown}
          onClick={() => setShown((v) => !v)}
          className="chat-tool-row__raw-toggle"
          data-message-action="toggle-written"
        >
          {shown
            ? 'Hide what the agent wrote'
            : `Show what the agent wrote${hidden ? ' with hidden values' : ''}`}
        </Pressable>
      </div>
      {shown ? (
        <ValuePane
          label="what the agent wrote"
          value={value}
          hint="may differ from the request that will run"
          waiting
          stacked
        />
      ) : null}
    </>
  )
}

/**
 * One-line `key: value` digest of the request args for a settled row with
 * no description — what separates three calls to the same function without
 * expanding them. Long strings truncate, nested values collapse to `[N]` /
 * `{…}`. A credential goes before the cut and the quoting, which would hide
 * where it ends; an argument's own name can say that its value is one.
 */
function argsPreview(input: unknown): string | null {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return null
  const entries = Object.entries(input as Record<string, unknown>).filter(
    ([k]) => k !== '_streaming',
  )
  if (entries.length === 0) return null
  const fmt = (k: string, v: unknown): string => {
    if (typeof v === 'string') {
      const text = withoutSecrets(v, k)
      return JSON.stringify(text.length > 40 ? `${text.slice(0, 40)}…` : text)
    }
    if (v === null || typeof v === 'number' || typeof v === 'boolean')
      return withoutSecrets(String(v), k)
    if (Array.isArray(v)) return `[${v.length}]`
    return '{…}'
  }
  return entries.map(([k, v]) => `${k}: ${fmt(k, v)}`).join(', ')
}

export function FunctionCallCard({
  message: call,
  defaultOpen,
  waitingOnPerson = false,
  onLoadDetails,
  onApprove,
  onDeny,
  onAlwaysAllow,
  onResolveFilesystemAccess,
  onManageFilesystemAccess,
  workingDir,
}: FunctionCallCardProps) {
  const pending = !!call.pendingApproval
  const running = !!call.running
  // A preview and an approval only have a request.
  const message =
    (pending || running) && call.brief ? { ...call, brief: undefined } : call
  // A placeholder from a paged transcript read: the header knows the function
  // and the description, the arguments and result are still on the server.
  // No renderer is consulted — there is nothing to render yet — and the body
  // is a skeleton until the caller fetches the whole entry.
  const unloaded = !!message.unloaded && !pending && !running
  // Registry-dispatched custom panes: injected renderers first, then the
  // first-party families, then the JSON fallback below. First non-null
  // wins; null falls through.
  const renderers = useFunctionCallRenderers()
  // The raw request/response as this card is allowed to show them. An
  // injected renderer that claims this function id may declare `redactRaw`
  // (a runtime id is a capability, so sandbox-code-runner does) — apply it
  // ONCE here, then use `rawInput`/`rawOutput` everywhere below: every pane
  // derives both its body and its copy text from the value it is handed, so
  // redacting at the source covers the clipboard too. Card LOGIC keeps
  // reading `message.*` — redaction is a display concern, not a semantic one.
  // The one exception is a waiting call ("Show raw", `raw` below, and "Show
  // what the agent wrote"): a person decides on the whole request, so a click
  // shows what was hidden.
  // Memoized because `redactRaw` deep-walks the payload and this runs for
  // every card of a claimed function id, collapsed ones included.
  const { rawInput, rawOutput, rowOutput, hidden, writtenHidden } =
    useMemo(() => {
      const redact = rawRedactor(renderers, message.functionId)
      const shown = redact ?? ((value: unknown) => value)
      const rawOutput = shown(message.output)
      const hides = (value: unknown) =>
        pending && !!redact && formatJson(redact(value)) !== formatJson(value)
      return {
        rawInput: shown(message.input),
        rawOutput,
        rowOutput: message.brief
          ? shown(briefOutput(message.brief))
          : rawOutput,
        hidden: hides(message.input),
        writtenHidden: hides(message.writtenInput),
      }
    }, [
      renderers,
      message.functionId,
      message.input,
      message.output,
      message.brief,
      message.writtenInput,
      pending,
    ])
  // A `content` list is how a result comes. A request that has one is shown as
  // it is sent, without a worker's words or preview.
  const requestLikeResult =
    pending &&
    Array.isArray((message.input as { content?: unknown } | null)?.content)
  // The collapsed row's words from the claiming renderer, read from the same
  // redacted values as the args digest. A placeholder with no input yet keeps
  // the host's row; one that only lacks its result has its words already.
  const summary = useMemo(
    () =>
      requestLikeResult || (unloaded && rawInput === undefined)
        ? null
        : rowSummaryOf(renderers, {
            ...message,
            input: rawInput,
            output:
              unloaded && !message.brief
                ? unreadOutput(message.failed)
                : rowOutput,
          }),
    [renderers, message, rawInput, rowOutput, unloaded, requestLikeResult],
  )
  // Raw in-flight arguments tail (`_streaming`, injected beside the harness's
  // incrementally reconstructed fields) — rendered as a live pane.
  const streamingTail =
    running &&
    rawInput &&
    typeof rawInput === 'object' &&
    typeof (rawInput as { _streaming?: unknown })._streaming === 'string'
      ? (rawInput as { _streaming: string })._streaming
      : undefined
  const filesystemAccess = pending ? message.filesystemAccess : undefined
  const [open, setOpen] = useState(!!defaultOpen || pending)
  const [loadFailed, setLoadFailed] = useState(false)
  // Once per open, not per parent render (the parent hands over a fresh
  // callback each render) and not per id: a hydration that lands the call
  // but not its result re-derives the block id, and that is not a retry.
  // Closing the card clears the latch, so reopening is a retry; so is the
  // failure row's button. The same path hydrates default-open cards too.
  // The latch is the request itself, so only the read this open is still
  // waiting on may report its failure.
  const requestedDetailsRef = useRef<symbol | null>(null)
  const loadDetails = () => {
    if (!onLoadDetails) return
    const request = Symbol('load-details')
    requestedDetailsRef.current = request
    setLoadFailed(false)
    Promise.resolve(onLoadDetails())
      .catch(() => false)
      .then((ok) => {
        if (ok === false && requestedDetailsRef.current === request)
          setLoadFailed(true)
      })
  }
  // biome-ignore lint/correctness/useExhaustiveDependencies: `loadDetails` reads the current callback; the latch decides whether it runs.
  useEffect(() => {
    if (!open || !unloaded) {
      requestedDetailsRef.current = null
      setLoadFailed(false)
      return
    }
    if (requestedDetailsRef.current) return
    loadDetails()
  }, [open, unloaded, onLoadDetails])
  // Closed calls read as one line of the group. Opening one reveals the
  // payload underneath; pending approvals open themselves because they
  // require action.
  const expandedSurface = open || pending
  // Kept for one hold: a call held again starts with live buttons, and a late
  // answer to the hold before leaves them alone.
  const [answer, setAnswer] = useState<{
    pendingAt?: number
    submitting?: 'approve' | 'deny' | 'always_allow'
    error?: string
  }>({})
  const { submitting, error: submitError } =
    answer.pendingAt === message.pendingAt ? answer : {}

  const customPreview =
    unloaded || requestLikeResult
      ? null
      : firstNonNull(renderers, (r) =>
          r.isMatch(message.functionId)
            ? (r.tryRenderPreview?.(message) ?? null)
            : null,
        )
  // A preview is an element before its component runs, so one that cannot
  // read the request shows only in the DOM: no words, or the crash chip.
  // shortcut: read when the card renders and by its text alone, so a preview
  // that empties itself later, or has only text nobody sees, leaves the
  // function id and "Show raw"; observe the node if one does.
  const previewRef = useRef<HTMLDivElement>(null)
  const [previewDrawn, setPreviewDrawn] = useState(true)
  useLayoutEffect(() => {
    const preview = previewRef.current
    if (!preview) return
    setPreviewDrawn(
      !!preview.textContent?.trim() &&
        !preview.querySelector('[data-ext-error]'),
    )
  })
  const terminalRender =
    !pending && !unloaded
      ? firstRendered(renderers, (r) =>
          r.isMatch(message.functionId)
            ? running
              ? (r.tryRenderRunning ?? r.tryRender)(message)
              : r.tryRender(message)
            : null,
        )
      : null
  // `rawOutput`: the panel shows the payload, so a claiming renderer's
  // `redactRaw` covers it like the raw panes.
  const customTerminal =
    terminalRender?.node ??
    (!pending && !running && !unloaded ? unhandledErrorView(rawOutput) : null)
  const hasCustomTerminal = customTerminal != null
  const displayCustomTerminal =
    !pending &&
    hasCustomTerminal &&
    terminalRender?.renderer.metadata?.display === true
  const customDisplay = displayCustomTerminal
    ? (terminalRender?.renderer.tryRenderDisplay?.(message) ?? null)
    : null
  const displayAction = terminalRender?.renderer.metadata?.displayAction
  const expandableCustomDisplay =
    displayCustomTerminal && displayAction === 'expand'
  // The top request pane renders only while the call is in flight and no
  // richer view covers it; the settled (done) branch below renders its own
  // request/response panes, so showing it there would duplicate the pane.
  const showRequestPaneAbove = pending
    ? !customPreview || !previewDrawn || !!message.inputExcerpt
    : running
      ? !hasCustomTerminal && streamingTail === undefined
      : false
  // A narrow card cuts the end of a hint, so what is missing comes first.
  const requestHint = message.inputExcerpt
    ? 'long values may be cut, secrets masked by the approval gate'
    : undefined
  const raw = {
    input: pending ? message.input : rawInput,
    output: rawOutput,
    requestHint,
    hidden,
  }

  const runResolve = async (kind: 'approve' | 'deny' | 'always_allow') => {
    const handler =
      kind === 'approve' ? onApprove : kind === 'deny' ? onDeny : onAlwaysAllow
    if (!handler || submitting) return
    const { pendingAt } = message
    setAnswer({ pendingAt, submitting: kind })
    try {
      await handler()
      // Leave `submitting` set; the message patches once the resurrected
      // execution emits real events (pendingApproval flips off, output
      // arrives), at which point this whole pending block stops rendering.
    } catch (err) {
      const error = err instanceof Error ? err.message : String(err)
      setAnswer((current) =>
        current.pendingAt === pendingAt ? { pendingAt, error } : current,
      )
    }
  }

  useEffect(() => {
    if (pending) setOpen(true)
  }, [pending])

  const errored = !pending && !running && isErrorOutput(message.output)
  // A browser call that failed for want of Chromium offers the fix inline.
  const chromiumMissing =
    errored && isChromiumMissingCall(message.functionId, message.output)
  // `rawInput`, not `message.input`: the collapsed row digests the request
  // args inline, so it is a display exit like the raw pane and the clipboard —
  // a claimed card's `redactRaw` has to cover it or a secret shows up in the
  // one line that renders without anyone expanding the card.
  // Only a settled row with no summary draws it.
  const preview = pending || running || summary ? null : argsPreview(rawInput)
  // A row is on screen without anyone opening it, so it leaves credentials
  // out. What waits for approval stays whole, as the opened call does.
  const shown = (text: string) =>
    pending || open ? text : withoutSecrets(text)
  const description = shown(message.description?.trim() ?? '') || undefined
  // `message.input`, not `rawInput`: the observed function id is the title's
  // meaning, not a payload exit (and a redactor would not hide a function id).
  const observeTitle =
    message.functionId === OBSERVE_FUNCTION_ID
      ? observeRowTitle(message.input, description)
      : undefined
  const status: FunctionCallStatus = pending
    ? 'pending'
    : running
      ? 'running'
      : errored || summary?.failed || (unloaded && message.failed)
        ? 'error'
        : (unloaded ? !message.resultEntryId : message.output === undefined)
          ? 'unanswered'
          : 'done'
  // What follows the title: what the row needs from the reader, or why
  // it failed. A gate denial reads as a denial, not as a failed execution.
  // A renderer's summary line replaces the error digest, never a denial. One
  // without a line keeps the digest: a failed row always says why.
  const denied = errored && isDeniedOutput(message.output)
  const subtitle = pending
    ? filesystemAccess
      ? 'Needs filesystem access to run'
      : 'Waiting for your approval'
    : errored && (denied || !summary?.subtitle)
      ? shown(errorSubtitle(rawOutput) ?? '') || null
      : // A sub-agent's call held here has its result in the sub-agent's own
        // chat, and a placeholder has not been read.
        status === 'unanswered' &&
          !unloaded &&
          message.pendingApproval !== false &&
          !summary?.subtitle
        ? 'No result: the turn ended first'
        : null
  const summaryTitle = summary ? shown(summary.title) : undefined
  const summaryLine =
    !pending && !denied && summary?.subtitle ? shown(summary.subtitle) : null
  const collapsedActivityKind =
    !expandedSurface && message.functionId === OBSERVE_FUNCTION_ID
      ? 'observer-registration'
      : 'function'
  // The identity strip names the concrete function. While an agent_call
  // wrapper's target is still streaming there is nothing concrete to name.
  // A waiting call has its strip under the title instead.
  const showFooter = !pending && !(running && message.unresolvedTarget)
  const openLink = useRowTargetOpener(summary?.link?.to)
  // Only a link that leads somewhere takes the title out of the row's toggle.
  // The expandable display's header is one button, so nothing in it links.
  const link =
    !expandableCustomDisplay &&
    observeTitle === undefined &&
    summary?.link &&
    // Not one whose words or address hold what a closed row leaves out: the
    // browser shows the address on hover.
    summaryTitle?.includes(summary.link.text) &&
    !(
      'url' in summary.link.to &&
      shown(summary.link.to.url) !== summary.link.to.url
    ) &&
    !('file' in summary.link.to && message.calledNamespace) &&
    (openLink || 'url' in summary.link.to)
      ? summary.link
      : undefined
  // What follows the title lives here, not in the row's text: the toggle that
  // covers a linked row shows the whole of it on hover.
  // The last click on the thing the row names. Once the row names another, or
  // the thing was clicked again, a failure that comes late is nobody's. The
  // name may become plain text while its failure stands: no click clears it
  // there, so it gives way to what the call itself has to say.
  const target = summary?.link && JSON.stringify(summary.link.to)
  const [opening, setOpening] = useState<{
    target: string | undefined
    failure: string | null
  } | null>(null)
  if (opening && opening.target !== target) setOpening(null)
  const linkError =
    opening?.target === target && (link || subtitle === null)
      ? (opening?.failure ?? null)
      : null
  // A worker's words are followed by the agent's description.
  const intent =
    message.functionId !== OBSERVE_FUNCTION_ID &&
    summaryTitle &&
    description !== summaryTitle
      ? (description ?? null)
      : null
  // An observe row's title already says what it watches; the args digest
  // under it would only repeat the function id.
  const digest =
    !summary && !description && !observeTitle && !pending && !running
      ? preview
      : null
  const line =
    linkError ??
    (pending && subtitle && intent
      ? `${subtitle} · Agent says: ${intent}`
      : subtitle) ??
    summaryLine ??
    intent ??
    digest
  const mono =
    linkError === null &&
    subtitle === null &&
    line !== null &&
    (summaryLine !== null || intent === null)
  const textId = useId()
  const rowText = (
    <FunctionCallRowText
      description={description}
      title={observeTitle}
      functionId={message.functionId}
      status={status}
      line={line}
      mono={mono}
      summaryTitle={summaryTitle}
      link={link}
      onOpenLink={openLink}
      linkFailed={linkError !== null}
      onOpening={() => {
        const started = { target, failure: null }
        setOpening(started)
        return (failure) =>
          setOpening((now) => (now === started ? { target, failure } : now))
      }}
      textId={link ? textId : undefined}
      unresolvedTarget={!!message.unresolvedTarget}
    />
  )
  const rowMeta = (
    <FunctionCallRowMeta
      durationMs={message.durationMs}
      output={rowOutput}
      status={status}
      waiting={waitingOnPerson}
    />
  )
  const statusIcon = (
    <FunctionCallStatusIcon status={status} waiting={waitingOnPerson} />
  )

  if (expandableCustomDisplay) {
    const detailsOpen = running || open

    return (
      <section
        className="function-call-surface chat-tool-row"
        data-message-id={message.id}
        data-message-role="function-call"
        data-function-id={message.functionId}
        data-expanded={detailsOpen}
        data-function-status={status}
      >
        <CollapsibleCard
          open={detailsOpen}
          onOpenChange={setOpen}
          disabled={running}
          className="@container function-call-active-collapsible chat-tool-row__collapsible"
        >
          <CollapsibleCardTrigger
            className="p-3 select-none"
            aria-label={`${detailsOpen ? 'Hide' : 'Show'} details for ${message.functionId}`}
          >
            <FunctionRendererPresence
              presentation={customDisplay != null ? 'display' : 'terminal'}
            >
              {customDisplay ?? (
                <div className="flex min-w-0 items-center gap-2.5">
                  <TimelineActivityTrail kind="function" />
                  {rowText}
                  {rowMeta}
                  {statusIcon}
                </div>
              )}
            </FunctionRendererPresence>
          </CollapsibleCardTrigger>
          <CollapsibleCardContent>
            <div className="chat-tool-row__body">
              {!running ? (
                <ResultPictures
                  output={message.output}
                  sessionId={message.sessionId}
                />
              ) : null}
              <div data-function-renderer-details-slot="" className="p-3">
                {customTerminal}
              </div>
              <FunctionCallRowFooter
                functionId={message.functionId}
                raw={raw}
              />
            </div>
          </CollapsibleCardContent>
        </CollapsibleCard>
        {chromiumMissing ? <ChromiumMissingAction /> : null}
      </section>
    )
  }

  return (
    <section
      className="function-call-surface chat-tool-row"
      data-message-id={message.id}
      data-message-role="function-call"
      data-function-id={message.functionId}
      data-expanded={expandedSurface}
      {...(unloaded ? { 'data-unloaded': '' } : {})}
      aria-label={
        pending
          ? `action required for ${message.functionId}${message.namespace ? ` in namespace ${message.namespace}` : ''}`
          : undefined
      }
      tabIndex={pending ? -1 : undefined}
      data-function-status={status}
    >
      {/* The row is one labeled toggle carrying the title, the settled
 facts and the status glyph; the trailing chevron is a pointer-only
 duplicate target so clicking anywhere on the line still toggles. */}
      <div className="chat-tool-row__head group/fchdr">
        {link ? (
          // A button cannot hold a link: the toggle lies under the row's
          // text, across the whole line, and the link lies on top of it.
          <div className="chat-tool-row__main" data-linked="">
            <Pressable
              data-message-action="toggle"
              onClick={() => setOpen((v) => !v)}
              aria-expanded={open}
              aria-labelledby={textId}
              // It covers the text, so the whole of it shows from here.
              title={[summaryTitle, line].filter(Boolean).join('\n')}
              className="chat-tool-row__toggle"
            />
            <TimelineActivityTrail kind={collapsedActivityKind} />
            {rowText}
            {rowMeta}
            {statusIcon}
          </div>
        ) : (
          <Pressable
            data-message-action="toggle"
            onClick={() => setOpen((v) => !v)}
            aria-expanded={open}
            className="chat-tool-row__main"
          >
            <TimelineActivityTrail kind={collapsedActivityKind} />
            {rowText}
            {rowMeta}
            {statusIcon}
          </Pressable>
        )}
        <Pressable
          data-message-action="toggle-caret"
          aria-hidden="true"
          tabIndex={-1}
          onClick={() => setOpen((v) => !v)}
          className="chat-tool-row__caret"
        >
          <ChevronDown className="chat-tool-row__chevron size-4" />
        </Pressable>
      </div>

      {pending ? (
        <FunctionCallRowFooter
          functionId={message.functionId}
          pending
          raw={open && showRequestPaneAbove && !hidden ? undefined : raw}
        />
      ) : null}

      {open && unloaded ? (
        <div className="chat-tool-row__body">
          {loadFailed ? (
            <div
              role="alert"
              className="flex items-center gap-2 px-3 py-3 font-inter text-body text-warn"
              data-function-call-load-failed=""
            >
              <span>Could not load call details.</span>
              <Button
                variant="link"
                size="sm"
                data-message-action="retry-load"
                onClick={loadDetails}
              >
                Retry
              </Button>
            </div>
          ) : (
            <div
              role="status"
              className="flex flex-col gap-2 px-3 py-3"
              data-function-call-skeleton=""
              aria-busy="true"
              aria-label="loading call details"
            >
              <Skeleton className="h-3 w-2/3" />
              <Skeleton className="h-3 w-1/2" />
              <Skeleton className="h-3 w-5/6" />
            </div>
          )}
          <FunctionCallRowFooter functionId={message.functionId} />
        </div>
      ) : open && !displayCustomTerminal ? (
        <div className="chat-tool-row__body">
          {pending && customPreview ? (
            <div
              ref={previewRef}
              className={cn(previewDrawn && 'border-b border-edge')}
            >
              {customPreview}
            </div>
          ) : null}
          {showRequestPaneAbove ? (
            <ValuePane
              label="request"
              value={rawInput}
              hint={[hidden && 'some values hidden by the worker', requestHint]
                .filter(Boolean)
                .join('; ')}
              waiting={pending}
            />
          ) : null}
          {pending && message.writtenInput !== undefined ? (
            <WrittenInput value={message.writtenInput} hidden={writtenHidden} />
          ) : null}
          {running && !pending ? (
            streamingTail !== undefined ? (
              <StreamingArgsPane text={streamingTail} />
            ) : hasCustomTerminal ? (
              <div data-function-terminal="">{customTerminal}</div>
            ) : (
              <ValuePane label="response" value={rawOutput} stacked />
            )
          ) : null}
          {!pending && !running ? (
            <ResultPictures
              output={message.output}
              sessionId={message.sessionId}
            />
          ) : null}
          {!pending && !running ? (
            hasCustomTerminal ? (
              <div data-function-terminal="">{customTerminal}</div>
            ) : (
              <>
                <ValuePane
                  label="request"
                  value={rawInput}
                  hint={requestHint}
                />
                <ValuePane label="response" value={rawOutput} stacked />
              </>
            )
          ) : null}
          {showFooter ? (
            <FunctionCallRowFooter
              functionId={message.functionId}
              raw={!running && hasCustomTerminal ? raw : undefined}
            />
          ) : null}
        </div>
      ) : null}

      {displayCustomTerminal ? (
        <div
          className={cn('function-call-display-slot', !open && 'pt-1')}
          data-function-display-slot=""
          data-state={status}
        >
          <FunctionRendererPresence
            presentation={customDisplay != null ? 'display' : 'terminal'}
          >
            {customDisplay ?? customTerminal}
          </FunctionRendererPresence>
        </div>
      ) : null}
      {/* A worker's display card is the row's content; the identity strip
 and raw payload follow it rather than sitting between the header
 and the card. */}
      {open && displayCustomTerminal && showFooter ? (
        <div className="chat-tool-row__body">
          <FunctionCallRowFooter functionId={message.functionId} raw={raw} />
        </div>
      ) : null}

      {pending && filesystemAccess ? (
        <FilesystemAccessPrompt
          // A held call can be re-parked with a fresh access request (same
          // function_call_id) — remount so submitting/confirm state from the
          // previous round never wedges the buttons or answers this one.
          key={`${message.pendingAt} ${filesystemAccess.requestedRoot} ${filesystemAccess.attemptedPath ?? ''}`}
          requestedRoot={filesystemAccess.requestedRoot}
          workingDir={workingDir}
          namespace={message.namespace}
          onceOnly={filesystemAccess.onceOnly}
          onResolve={(action) => onResolveFilesystemAccess?.(action)}
          onManage={onManageFilesystemAccess}
          disabled={!onResolveFilesystemAccess}
        />
      ) : pending ? (
        <div className="flex flex-col gap-2 border-t border-edge px-3 py-2.5">
          <p className="font-inter text-body text-ink-faint">
            {message.namespace
              ? `Execution is paused until you approve or deny this call in namespace ${message.namespace}.`
              : 'Execution is paused until you approve or deny this call.'}
            {onAlwaysAllow ? (
              <>
                {' Approve always also allows every later call of '}
                <span className="font-geist-mono text-xs wrap-anywhere text-ink">
                  {message.functionId}
                </span>
                {message.namespace
                  ? ` in namespace ${message.namespace}`
                  : null}
                {' in the chat that made it.'}
              </>
            ) : null}
          </p>
          <div
            className="flex flex-wrap items-center gap-2"
            data-approval-actions=""
          >
            <Button
              data-message-action="approve"
              onClick={() => void runResolve('approve')}
              disabled={!onApprove || !!submitting}
            >
              {submitting === 'approve' ? 'approving…' : 'approve'}
            </Button>
            <Button
              variant="secondary"
              data-message-action="deny"
              onClick={() => void runResolve('deny')}
              disabled={!onDeny || !!submitting}
            >
              {submitting === 'deny' ? 'denying…' : 'deny'}
            </Button>
            {onAlwaysAllow ? (
              <AlwaysAllowButton
                // An open confirmation is for the request it was opened on.
                key={message.pendingAt}
                functionId={message.functionId}
                namespace={message.namespace}
                onConfirm={() => void runResolve('always_allow')}
                disabled={!!submitting}
                submitting={submitting === 'always_allow'}
              />
            ) : null}
            {submitting ? (
              <span className="font-inter text-body text-ink-faint">
                waiting for the agent to resume…
              </span>
            ) : null}
          </div>
          {submitError ? (
            <div className="font-inter text-body text-warn">{submitError}</div>
          ) : null}
        </div>
      ) : null}
      {chromiumMissing ? <ChromiumMissingAction /> : null}
    </section>
  )
}

interface ValuePaneProps {
  label: string
  value: unknown
  /** A pane that follows another in the same column: no top margin, so the
 two sit one pane-gap apart instead of two. */
  stacked?: boolean
  /** Said beside the label. */
  hint?: string
  /** A person decides on the value: long lines wrap, so no part lies off to
 the side, and a JSON text stays as it is sent. */
  waiting?: boolean
}

/* Pane chrome — the same recipe as the traces page's payload panes: Inter
 labels on a hairline-framed card, the body on the editor code theme
   (`.code-theme-editor`, index.css: Geist Mono at 13px, loose leading, the
 Vesper / min-light token palette). Machine values (line counts, ids) stay
 in Geist Mono. */
const PANE_LABEL_CLS = 'font-inter text-xs font-medium text-ink'
const PANE_HINT_CLS = 'font-inter text-meta font-normal text-ink-faint'
const PANE_FRAME_CLS =
  'code-theme-editor min-w-0 overflow-hidden rounded-lg border border-edge bg-(--code-surface) mx-2.5 mb-2.5'
const PANE_FRAME_TOP_CLS = 'mt-2.5'
const PANE_HEADER_CLS =
  'flex h-8 items-center gap-2 border-b border-edge pr-1 pl-3'
const PANE_BODY_PAD_CLS = 'px-4 py-3'

/** `request` → `Request` for display; the data attribute keeps the raw id. */
function titleCase(label: string): string {
  return label.charAt(0).toUpperCase() + label.slice(1)
}

/* Copy → copied is an infrequent state swap: both icons stay in one grid
 cell and cross-fade (scale 0.25→1, blur 4→0, 300ms on the standard
 curve); reduced motion leaves only the opacity fade. */
const COPY_ICON_LAYER_CLS =
  '[grid-area:1/1] transition-[opacity,filter,scale] duration-300 ease-[cubic-bezier(0.2,0,0,1)] motion-reduce:scale-100 motion-reduce:blur-[0px]'
const COPY_ICON_SHOWN_CLS = 'scale-100 opacity-100 blur-[0px]'
const COPY_ICON_HIDDEN_CLS = 'scale-[0.25] opacity-0 blur-[4px]'

function PaneCopyButton({ label, text }: { label: string; text: string }) {
  const [copied, setCopied] = useState(false)
  const copy = () => {
    void copyTextToClipboard(text).then((ok) => {
      if (!ok) return
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1200)
    })
  }
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="quiet"
            size="icon-xs"
            onClick={copy}
            aria-label={copied ? 'copied' : `copy ${label}`}
          >
            <span className="grid place-items-center">
              <span
                className={cn(
                  COPY_ICON_LAYER_CLS,
                  copied ? COPY_ICON_SHOWN_CLS : COPY_ICON_HIDDEN_CLS,
                )}
              >
                <Check className="size-4 text-ok" aria-hidden />
              </span>
              <span
                className={cn(
                  COPY_ICON_LAYER_CLS,
                  copied ? COPY_ICON_HIDDEN_CLS : COPY_ICON_SHOWN_CLS,
                )}
              >
                <Copy className="size-4" aria-hidden />
              </span>
            </span>
          </Button>
        }
      />
      <TooltipContent side="bottom">
        {copied ? 'Copied' : 'Copy'}
      </TooltipContent>
    </Tooltip>
  )
}

const TEXT_PRE_CLS = cn(
  PANE_BODY_PAD_CLS,
  'overflow-x-auto whitespace-pre-wrap break-words',
)

/** Rendered lines above which a pane collapses behind a "show all" footer. */
const CLAMP_LINES = 24
/** Collapsed body height — ~12 code lines at the editor theme's leading,
 enough to identify the payload. */
const CLAMP_MAX_H = 'max-h-[21rem]'
/** Characters above which a pane with wrapped lines collapses too: a long line
 takes many rows. */
const CLAMP_WRAPPED_CHARS = 2400

function countLines(s: string): number {
  let n = 1
  for (let i = 0; i < s.length; i++) if (s[i] === '\n') n++
  return n
}

/**
 * Shared chrome for one request/response pane: label row with hints and a
 * copy affordance, and a body that clamps past CLAMP_LINES behind an explicit
 * "show all · N lines" footer — big payloads stop drowning the chat flow
 * (PRODUCT.md: hide complexity in collapsible detail, not opaque summaries).
 */
function PaneShell({
  label,
  hints,
  copyText,
  lineCount,
  wrap,
  stacked,
  children,
}: {
  label: string
  hints?: string[]
  copyText: string
  lineCount: number
  wrap?: boolean
  stacked?: boolean
  children: React.ReactNode
}) {
  const manyLines = lineCount > CLAMP_LINES
  const clampable =
    manyLines || (wrap === true && copyText.length > CLAMP_WRAPPED_CHARS)
  const [expanded, setExpanded] = useState(false)

  return (
    <div
      className={cn(PANE_FRAME_CLS, !stacked && PANE_FRAME_TOP_CLS)}
      data-function-pane={label}
    >
      <div className={PANE_HEADER_CLS}>
        <span className={cn('min-w-0 flex-1 truncate', PANE_LABEL_CLS)}>
          {titleCase(label)}
          {(hints ?? []).map((hint) => (
            <span key={hint} className={cn('ml-2', PANE_HINT_CLS)}>
              {hint}
            </span>
          ))}
        </span>
        <span className="shrink-0 font-geist-mono text-meta text-ink-faint tabular-nums">
          {lineCount.toLocaleString('en-US')}{' '}
          {lineCount === 1 ? 'line' : 'lines'}
        </span>
        <PaneCopyButton label={label} text={copyText} />
      </div>
      <div
        className={cn(
          clampable && !expanded && `${CLAMP_MAX_H} overflow-hidden`,
        )}
      >
        {children}
      </div>
      {clampable ? (
        <Pressable
          onClick={() => setExpanded((v) => !v)}
          aria-expanded={expanded}
          className={cn(
            PANE_HINT_CLS,
            'w-full cursor-pointer border-t border-edge px-3 py-1.5 text-center text-xs transition-colors hover:text-ink',
          )}
        >
          {expanded
            ? 'Collapse'
            : manyLines
              ? `Show all · ${lineCount} lines`
              : 'Show all'}
        </Pressable>
      ) : null}
    </div>
  )
}

/**
 * Live view of a call's arguments while they stream — the harness rides a
 * bounded raw tail on `_streaming` beside the incrementally parsed fields.
 * Column-reverse pins the newest text to the bottom, terminal-style.
 */
function StreamingArgsPane({ text }: { text: string }) {
  return (
    <div
      className={cn(PANE_FRAME_CLS, PANE_FRAME_TOP_CLS)}
      data-function-pane="request"
    >
      <div className={PANE_HEADER_CLS}>
        <span className={PANE_LABEL_CLS}>
          Request
          <span className={cn('ml-2', PANE_HINT_CLS)}>streaming…</span>
        </span>
      </div>
      <div className="flex max-h-56 flex-col-reverse overflow-y-auto">
        <pre
          className={cn(
            PANE_BODY_PAD_CLS,
            'whitespace-pre-wrap break-all text-(--syntax-comment)',
          )}
        >
          {text}
        </pre>
      </div>
    </div>
  )
}

/**
 * The non-envelope rendering of a value: its body text, the header hints, and
 * whether the body is highlighted JSON. One derivation, shared by the pane's
 * body and by its copy button (`paneCopyText`) — the two can never disagree.
 * `asSent` leaves a JSON text as it is: laid out, it loses a repeated key.
 */
function plainPane(
  value: unknown,
  asSent = false,
): {
  body: string
  hints: string[]
  json: boolean
} {
  const primitive = isPrimitive(value)
  const single = primitive ? null : singlePrimitiveField(value)
  // A string payload that is itself JSON (double-encoded): render the parsed
  // structure instead of an escaped one-liner, and say so in the header.
  const text = single ? single.value : value
  const embedded =
    !asSent && typeof text === 'string' ? parseEmbeddedJson(text) : undefined
  const body =
    embedded !== undefined
      ? formatJson(embedded)
      : primitive
        ? formatPrimitive(value)
        : single
          ? formatPrimitive(single.value)
          : formatJson(value)
  return {
    body,
    hints: [
      ...(single ? [single.key] : []),
      ...(embedded !== undefined ? ['json string'] : []),
    ],
    json: embedded !== undefined || !(primitive || single),
  }
}

/**
 * The EXACT text a pane's copy button puts on the clipboard for `value`.
 * Both `ValuePane` branches route through this, so the value a pane is handed
 * bounds everything that can leave it — redact the value (see `rawRedactor`)
 * and the clipboard is redacted with it. A pane that renders `· empty` shows
 * no copy button, so its return value is then unused.
 */
export function paneCopyText(value: unknown, asSent = false): string {
  // The envelope pane drops text blocks that merely re-serialize `details`,
  // so its copy is the whole value rather than the deduplicated rendering.
  return resultEnvelope(value)
    ? formatJson(value)
    : plainPane(value, asSent).body
}

function ValuePane({ label, value, stacked, hint, waiting }: ValuePaneProps) {
  const empty = isEmptyValue(value)
  // Only a result comes in the envelope: a request of that shape is shown as
  // it is sent.
  const envelope = empty || label !== 'response' ? null : resultEnvelope(value)

  if (empty) {
    return (
      <div
        className={cn(PANE_FRAME_CLS, !stacked && PANE_FRAME_TOP_CLS)}
        data-function-pane={label}
      >
        <div className={cn(PANE_HEADER_CLS, 'border-b-0')}>
          <span className={PANE_LABEL_CLS}>
            {titleCase(label)}
            <span className={cn('ml-2', PANE_HINT_CLS)}>empty</span>
          </span>
        </div>
      </div>
    )
  }

  if (envelope) {
    const detailsEmpty = isEmptyValue(envelope.details)
    // A text block that re-serializes `details` verbatim is pure duplication
    // (the engine returns both display text and structured details) — drop it.
    const blocks = envelope.texts
      .map((raw) => ({ raw, parsed: parseEmbeddedJson(raw) }))
      .filter(
        (b) =>
          detailsEmpty ||
          b.parsed === undefined ||
          JSON.stringify(b.parsed) !== JSON.stringify(envelope.details),
      )
    const detailsJson = detailsEmpty ? null : formatJson(envelope.details)
    const rendered = blocks.map((b) =>
      b.parsed !== undefined ? formatJson(b.parsed) : b.raw,
    )
    const lineCount =
      rendered.reduce((n, s) => n + countLines(s), 0) +
      (detailsJson ? countLines(detailsJson) + 1 : 0)
    return (
      <PaneShell
        label={label}
        copyText={paneCopyText(value)}
        lineCount={lineCount}
        stacked={stacked}
      >
        {blocks.map((b) =>
          b.parsed !== undefined ? (
            <JsonHighlight
              key={b.raw}
              code={formatJson(b.parsed)}
              className={PANE_BODY_PAD_CLS}
            />
          ) : (
            <pre key={b.raw} className={TEXT_PRE_CLS}>
              <code>{b.raw}</code>
            </pre>
          ),
        )}
        {detailsJson ? (
          <>
            <div className={cn(PANE_HEADER_CLS, 'border-t')}>
              <span className={PANE_LABEL_CLS}>Details</span>
            </div>
            <JsonHighlight code={detailsJson} className={PANE_BODY_PAD_CLS} />
          </>
        ) : null}
      </PaneShell>
    )
  }

  const { body, hints, json } = plainPane(value, waiting)

  return (
    <PaneShell
      label={label}
      hints={hint ? [...hints, hint] : hints}
      copyText={paneCopyText(value, waiting)}
      lineCount={countLines(body)}
      wrap={waiting}
      stacked={stacked}
    >
      {json ? (
        <JsonHighlight
          code={body}
          className={PANE_BODY_PAD_CLS}
          wrap={waiting}
        />
      ) : (
        <pre className={TEXT_PRE_CLS}>
          <code>{body}</code>
        </pre>
      )}
    </PaneShell>
  )
}
