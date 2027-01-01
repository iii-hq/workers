import {
  Ban,
  BookOpen,
  Check,
  ChevronRight,
  CircleAlert,
  CircleStop,
  Clock,
  Copy,
  FileWarning,
  FolderInput,
  Gauge,
  History,
  Hourglass,
  Info,
  KeyRound,
  type LucideIcon,
  RotateCcw,
  ServerCrash,
  Settings2,
  TriangleAlert,
  Unplug,
  UserX,
  Wallet,
} from '@iii-workers/icons'
import { Fragment, type ReactNode, useContext, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Chip, type ChipTone } from '@/components/ui/Chip'
import { parseAccountsError } from '@/lib/backend/claude-accounts'
import { copyTextToClipboard } from '@/lib/clipboard'
import { LockedAccountContext } from '@/lib/limit-card'
import { rememberedProvider } from '@/lib/models-catalog'
import { skillUpdateSummary } from '@/lib/skill-update'
import {
  classifyTurnFailure,
  type TurnFailureCategory,
  type TurnFailureOwner,
} from '@/lib/turn-failure'
import { cn } from '@/lib/utils'
import type {
  SkillCatalogUpdate,
  SystemMessage,
  SystemNoticeTechnicalDetails,
  WorkingDirScope,
} from '@/types/chat'
import { CopyMessageButton } from './CopyMessageButton'
import { useMessageActions } from './MessageMenu'
import { ModelNoteMarker } from './ModelNoteMarker'
import { formatProviderLabel } from './model-picker-presentation'
import { NoteRow } from './NoteRow'
import { endSentence, sentenceStart, splitNotice } from './system-notice-copy'

/**
 * Every `role: 'system'` entry that is not a compaction marker or an
 * observer fire. Three presentations, chosen by `kind`:
 *
 * - `working-dir` — a session scope change, as a quiet row (`NoteRow`): the
 *  folder's name, and the before and after behind it.
 * - `skills` — the harness re-sent the model its skill index. The same row:
 *  how many skills it holds, the list itself behind it. The model needs the
 *  whole block; a reader does not.
 * - `turn-failure` — a turn the provider or iii could not finish: the
 *  diagnosis card, which leads with WHO has to act (a chip and one plain
 *  sentence) before what happened and what to do.
 * - `model-note` — text the harness or a hook showed the model: the
 *  quietest activity row, what it said behind the disclosure (see
 *   `ModelNoteMarker`).
 * - everything else — an operational status: a quiet line when it only
 *  informs, a tinted card when something went wrong or waits on the person.
 */
export function SystemNotice({ message }: { message: SystemMessage }) {
  if (message.kind === 'working-dir' && message.scope) {
    return <WorkingDirMarker message={message} scope={message.scope} />
  }
  if (message.kind === 'skills' && message.skills) {
    return <SkillsMarker message={message} update={message.skills} />
  }
  if (message.kind === 'turn-failure') {
    return <TurnFailureCard message={message} />
  }
  if (message.kind === 'model-note' && message.note) {
    return <ModelNoteMarker message={message} note={message.note} />
  }
  return <InlineNotice message={message} />
}

/* ───────────────────────── one-line notices ────────────────────────── */

type NoticeTone = NonNullable<SystemMessage['tone']>

const CARD_TONE: Record<
  Exclude<NoticeTone, 'info'>,
  { look: string; Icon: LucideIcon; icon: string }
> = {
  warn: {
    look: 'border-attention-edge bg-attention-surface',
    Icon: TriangleAlert,
    icon: 'text-attention',
  },
  error: {
    look: 'border-alert/30 bg-alert-muted',
    Icon: CircleAlert,
    icon: 'text-alert',
  },
}

function InlineNotice({ message }: { message: SystemMessage }) {
  const tone: NoticeTone = message.tone ?? 'info'
  const { headline, detail } = splitNotice(message.content)
  const rows = technicalRows(message.technicalDetails)
  const actions = message.nextActions?.filter((a) => a.trim().length > 0) ?? []
  const more = (
    <>
      {actions.length > 0 ? <NextActions actions={actions} /> : null}
      {rows.length > 0 ? <TechnicalDetails rows={rows} /> : null}
    </>
  )
  if (tone === 'info') {
    const Icon = /^(interrupted|stopped)\b/i.test(headline) ? CircleStop : Info
    return (
      <article
        data-message-role="system-notice"
        data-message-tone={tone}
        className="flex min-w-0 items-start gap-2.5 font-sans text-sm text-ink-faint"
      >
        <Icon aria-hidden className="mt-0.5 size-4 shrink-0" />
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <p className="text-pretty wrap-break-word">
            <span data-message-summary>
              {detail ? endSentence(headline) : headline}
            </span>
            {detail ? (
              <span data-message-detail> {sentenceStart(detail)}</span>
            ) : null}
          </p>
          {more}
        </div>
      </article>
    )
  }
  const { look, Icon, icon } = CARD_TONE[tone]
  return (
    <article
      data-message-role="system-notice"
      data-message-tone={tone}
      className={cn(
        'flex w-full min-w-0 items-start gap-3 rounded-xl border px-4 py-3',
        look,
      )}
    >
      <Icon aria-hidden className={cn('mt-0.5 size-4.5 shrink-0', icon)} />
      <div className="flex min-w-0 flex-1 flex-col gap-1 font-sans text-sm text-ink-faint">
        <div
          data-message-summary
          className="chat-notice__title text-pretty wrap-break-word text-ink"
        >
          {headline}
        </div>
        {detail ? (
          <div data-message-detail className="text-pretty wrap-break-word">
            {sentenceStart(detail)}
          </div>
        ) : null}
        {more}
      </div>
    </article>
  )
}

/* ─────────────────────────── failed turns ──────────────────────────── */

const CATEGORY_ICON: Record<TurnFailureCategory, LucideIcon> = {
  auth: KeyRound,
  'usage-limit': Hourglass,
  account: UserX,
  billing: Wallet,
  configuration: Settings2,
  context: Gauge,
  'rate-limit': Hourglass,
  connection: Unplug,
  rejected: Ban,
  send: Unplug,
  preparing: Clock,
  internal: ServerCrash,
  unknown: CircleAlert,
}

/**
 * What running the turn again can't help: a message that never left (it is
 * back in the composer), a chat still being prepared, one that is full, and
 * an account at its limit, which has its own card above the composer.
 */
const NO_RETRY: ReadonlySet<TurnFailureCategory> = new Set([
  'send',
  'preparing',
  'context',
  'usage-limit',
  'account',
])

const OWNER_CHIP: Record<TurnFailureOwner, ChipTone> = {
  user: 'warning',
  environment: 'neutral',
  iii: 'danger',
}

function TurnFailureCard({ message }: { message: SystemMessage }) {
  const titleId = useId()
  const details = message.technicalDetails
  const known = details?.provider
    ? rememberedProvider(details.provider)
    : undefined
  const lockedAccount = useContext(LockedAccountContext)
  const presentation = classifyTurnFailure(message, {
    lockedAccount,
    providerHint: known?.context_overflow_hint,
    providerName: details?.provider
      ? (known?.display_name ??
        formatProviderLabel(details.provider) ??
        undefined)
      : undefined,
  })
  const failure = message.failure
  const Icon = CATEGORY_ICON[presentation.category]
  // A transient failure is amber (it will pass); anything someone has to fix
  // — the user's account or iii itself — is red.
  const severity: 'warn' | 'alert' =
    presentation.owner === 'environment' ? 'warn' : 'alert'
  // What the harness said in its own words sits with the raw error: the card
  // leads with the plain-language title and sentence.
  const summary = failure?.summary ?? splitNotice(message.content).headline
  const rows: TechnicalRow[] = [
    ...(summary ? [['Message', summary] as TechnicalRow] : []),
    ...technicalRows(details),
  ]
  const attempts = failure?.recoveryAttempted
  const maxAttempts = failure?.recoveryMaxAttempts ?? attempts
  // What else is true about the turn, as short facts under the explanation.
  const facts: Array<{ key: string; Icon: LucideIcon; text: string }> = [
    attempts
      ? {
          key: 'retried',
          Icon: History,
          text: `Already retried automatically ${attempts} of ${maxAttempts} ${
            attempts === 1 && maxAttempts === 1 ? 'time' : 'times'
          }.`,
        }
      : null,
    failure?.partialResultAvailable
      ? {
          key: 'partial',
          Icon: FileWarning,
          text: 'The reply above stopped partway, so it’s incomplete.',
        }
      : null,
    // "Temporary" already says it for network and provider hiccups.
    failure?.retryable && presentation.owner !== 'environment'
      ? {
          key: 'retryable',
          Icon: RotateCcw,
          text: 'Safe to try again once that’s fixed.',
        }
      : null,
  ].filter((fact) => fact !== null)

  const { retry } = useMessageActions()
  const canRetry =
    retry?.failureId === message.id && !NO_RETRY.has(presentation.category)

  return (
    <article
      className="w-full overflow-hidden rounded-xl border border-edge bg-card font-sans"
      data-message-role="turn-failure"
      data-message-tone="error"
      data-failure-category={presentation.category}
      data-failure-owner={presentation.owner}
      aria-labelledby={titleId}
    >
      <div className="flex items-start gap-3 p-3.5">
        {/* The status colour is on the glyph alone: a tinted tile, the chip
            and the panel below all shouting at once made a limit read like
            an outage. */}
        <Icon
          aria-hidden
          className={cn(
            'mt-0.5 size-4.5 shrink-0',
            severity === 'warn' ? 'text-warn' : 'text-alert',
          )}
        />
        <div className="chat-failure__words flex min-w-0 flex-1 flex-col gap-2">
          <header className="flex flex-col gap-1.5">
            <h3
              id={titleId}
              className="text-base leading-5.25 font-semibold text-balance text-ink"
            >
              {presentation.title}
            </h3>
            <div className="flex min-w-0 items-center gap-2">
              <Chip tone={OWNER_CHIP[presentation.owner]} className="shrink-0">
                {presentation.ownerLabel}
              </Chip>
              {details?.provider || details?.model ? (
                <span className="min-w-0 truncate font-mono text-xs text-ink-faint">
                  {[details.provider, details.model].filter(Boolean).join('/')}
                </span>
              ) : null}
            </div>
          </header>

          <p
            data-failure-ownership
            className="text-pretty wrap-break-word text-ink-faint"
          >
            {presentation.ownership}
          </p>

          {facts.length > 0 ? (
            <ul className="flex flex-col gap-1.5 text-sm text-ink-faint">
              {facts.map(({ key, Icon: FactIcon, text }) => (
                <li
                  key={key}
                  data-failure-fact={key}
                  className="flex min-w-0 items-start gap-2"
                >
                  <FactIcon aria-hidden className="mt-0.5 size-4 shrink-0" />
                  <span className="text-pretty">{text}</span>
                </li>
              ))}
            </ul>
          ) : null}

          <FailureSteps
            actions={presentation.actions}
            note={presentation.providerNote}
          />
          {canRetry && retry ? <TryAgain run={retry.run} /> : null}
        </div>
      </div>

      {rows.length > 0 ? <FailureDetails rows={rows} /> : null}
    </article>
  )
}

/** Runs the failed turn again; what was already written stays above. */
function TryAgain({ run }: { run: () => Promise<void> }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  return (
    <div className="flex flex-col items-start gap-2 pt-1">
      <Button
        data-failure-retry=""
        disabled={busy}
        className="pointer-coarse:h-control-touch"
        onClick={() => {
          setBusy(true)
          setError(null)
          // The turn that starts puts this card's button away.
          run().catch((cause: unknown) => {
            setError(parseAccountsError(cause).message)
            setBusy(false)
          })
        }}
      >
        Try again
      </Button>
      {error ? (
        <p role="alert" className="text-sm wrap-break-word text-alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}

/** The fix, a line each: no heading, no numbering. */
function FailureSteps({ actions, note }: { actions: string[]; note?: string }) {
  if (actions.length === 0 && !note) return null
  return (
    <section
      data-message-next-actions
      className="flex flex-col gap-1 text-pretty text-ink"
    >
      {actions.map((action) => (
        <p key={action} data-step>
          {action}
        </p>
      ))}
      {note ? (
        <p
          data-provider-hint
          className="text-pretty wrap-break-word text-ink-faint"
        >
          {note}
        </p>
      ) : null}
    </section>
  )
}

/** The card's footer: the raw error behind a row, with a copy for a report. */
function FailureDetails({ rows }: { rows: TechnicalRow[] }) {
  return (
    <details
      data-message-technical-details
      className="group border-t border-edge"
    >
      <summary className="flex min-h-control-touch cursor-pointer list-none items-center gap-2 px-3.5 text-sm text-ink-faint select-none hover:text-ink focus-visible:ring-3 focus-visible:outline-none focus-visible:ring-inset focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
        <span className="flex-1">Technical details</span>
        <ChevronRight
          aria-hidden
          className="size-3.5 shrink-0 transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard) group-open:rotate-90"
        />
      </summary>
      <div className="px-3.5 pb-1">
        <TechnicalList rows={rows} />
        <CopyReport rows={rows} />
      </div>
    </details>
  )
}

function TechnicalList({ rows }: { rows: TechnicalRow[] }) {
  return (
    <dl className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] gap-x-3.5 gap-y-2 text-body">
      {rows.map(([label, value]) => (
        <Fragment key={label}>
          <dt className="text-ink-faint">{label}</dt>
          <dd
            data-technical-detail={label.toLowerCase()}
            className="min-w-0 font-mono break-words text-ink select-text"
          >
            {value}
          </dd>
        </Fragment>
      ))}
    </dl>
  )
}

/** The details as text, for whoever gets the report. */
function CopyReport({ rows }: { rows: TechnicalRow[] }) {
  const [copied, setCopied] = useState(false)
  return (
    <Button
      variant="ghost"
      className="-ml-2 px-2 text-body pointer-coarse:h-control-touch"
      aria-label={copied ? 'copied' : 'copy technical details'}
      onClick={() => {
        const text = rows.map(([k, v]) => `${k}: ${v}`).join('\n')
        void copyTextToClipboard(text).then((ok) => {
          if (!ok) return
          setCopied(true)
          window.setTimeout(() => setCopied(false), 1200)
        })
      }}
    >
      {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
      {copied ? 'Copied' : 'Copy for a bug report'}
    </Button>
  )
}

/* ─────────────────────── working directory rows ────────────────────── */

function WorkingDirMarker({
  message,
  scope,
}: {
  message: SystemMessage
  scope: WorkingDirScope
}) {
  const previous = scope.previousPath ?? null
  const copy = workingDirCopy(scope)
  return (
    <article
      className="w-full"
      data-message-role="working-dir"
      data-message-id={message.id}
      data-working-dir-cause={scope.cause}
    >
      <NoteRow
        kind="working-dir"
        name="working directory details"
        title={message.content}
        icon={
          scope.cause === 'unavailable' ? (
            <TriangleAlert className="text-warn" />
          ) : (
            <FolderInput />
          )
        }
        label={`Folder ${copy.verb}`}
        detail={copy.path ? <PathTail path={copy.path} /> : null}
      >
        <NoteWords title={copy.title}>{copy.description}</NoteWords>
        <dl className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-center gap-x-3.5 gap-y-1 text-body">
          {scope.cause !== 'selected' || previous !== null ? (
            <>
              <dt>Before</dt>
              <dd className="min-w-0 font-mono wrap-break-word">
                {previous ?? 'unscoped'}
              </dd>
            </>
          ) : null}
          <dt>Now</dt>
          <dd className="flex min-w-0 items-center gap-1 font-mono text-ink">
            <span className="min-w-0 wrap-break-word">
              {scope.path ?? 'unscoped'}
            </span>
            {scope.path ? (
              <CopyMessageButton text={scope.path} label="copy path" />
            ) : null}
          </dd>
        </dl>
      </NoteRow>
    </article>
  )
}

/** What happened, and what it means for the next message. */
function NoteWords({
  title,
  children,
}: {
  title: string
  children: ReactNode
}) {
  return (
    <div className="flex flex-col gap-0.5">
      <div className="font-medium text-ink">{title}</div>
      <p className="text-pretty wrap-break-word">{children}</p>
    </div>
  )
}

/**
 * A path that keeps its folder name when the row runs out of room: the parent
 * directories truncate from the right, the last segment never shrinks, so a
 * narrow phone still reads `…/workers/harness` rather than `/Us…`.
 */
function PathTail({ path }: { path: string }) {
  const cut = path.lastIndexOf('/')
  const head = cut > 0 ? path.slice(0, cut) : ''
  const tail = cut >= 0 ? path.slice(cut) : path
  return (
    <span
      className="flex min-w-0 items-baseline overflow-hidden font-mono"
      data-working-dir-path={path}
    >
      {/* Only the parent path gives way (down to its ellipsis); the folder
 name never shrinks. Flex would otherwise hand the name a sub-pixel
 share of the shortfall and clip it to `/worke…` while the parent
 still has room. A name too long for a phone clips at the row edge. */}
      {head ? <span className="min-w-4 truncate">{head}</span> : null}
      <span className="shrink-0">{tail}</span>
    </span>
  )
}

function workingDirCopy(scope: WorkingDirScope): {
  /** Compact-row verb after the noun; the path (when any) follows it. */
  verb: string
  path: string | null
  title: string
  description: string
} {
  const previous = scope.previousPath ?? null
  switch (scope.cause) {
    case 'recovered':
      return {
        verb: 'moved to',
        path: scope.path,
        title: 'Working directory moved',
        description: `The saved folder ${previous ?? ''} is no longer available, so from the next message on this session runs in the harness default folder. Pick another folder from the composer if that is not what you want.`,
      }
    case 'unavailable':
      return {
        verb: 'gone',
        path: previous,
        title: 'Working directory unavailable',
        description: `The saved folder ${previous ?? ''} is no longer available and there is no default to fall back to. From the next message on this session runs unscoped; pick a folder from the composer to scope it again.`,
      }
    case 'moved':
      return {
        verb: 'moved to',
        path: scope.path,
        title: 'Working directory moved by the agent',
        description:
          "The agent moved this session's work to this folder; shell and file operations already run there.",
      }
    default:
      return scope.path === null
        ? {
            verb: 'cleared · session unscoped',
            path: null,
            title: 'Working directory cleared',
            description:
              'From the next message on this session runs unscoped: shell and file operations are no longer confined to a folder. Earlier turns keep the scope they ran in.',
          }
        : {
            verb: 'changed to',
            path: scope.path,
            title: 'Working directory changed',
            description:
              'Shell and file operations from the next message on run inside this folder. Earlier turns keep the scope they ran in.',
          }
  }
}

/* ───────────────────────── skill index rows ────────────────────────── */

function SkillsMarker({
  message,
  update,
}: {
  message: SystemMessage
  update: SkillCatalogUpdate
}) {
  const copy = skillsCopy(update)
  return (
    <article
      className="w-full"
      data-message-role="skills"
      data-message-id={message.id}
      data-skills-available={update.available}
      data-skills-count={update.entries.length}
    >
      <NoteRow
        kind="skills"
        name="the skill index"
        title={copy.title}
        icon={
          update.available ? (
            <BookOpen />
          ) : (
            <TriangleAlert className="text-warn" />
          )
        }
        label="Skills"
        detail={<span className="truncate">{skillUpdateSummary(update)}</span>}
      >
        <NoteWords title={copy.title}>{copy.description}</NoteWords>
        {update.entries.length > 0 ? (
          <ul data-skills-list className="flex flex-col gap-2">
            {update.entries.map((entry) => (
              <li key={entry.id} className="flex min-w-0 flex-col">
                <span
                  data-skill-id
                  className="min-w-0 truncate font-mono text-body text-ink"
                  title={entry.id}
                >
                  {entry.id}
                </span>
                {entry.description ? (
                  <span
                    className="line-clamp-2 min-w-0 text-body"
                    title={entry.description}
                  >
                    {entry.description}
                  </span>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
      </NoteRow>
    </article>
  )
}

function skillsCopy(update: SkillCatalogUpdate): {
  title: string
  description: string
} {
  if (!update.available) {
    return {
      title: 'Skill guidance withdrawn',
      description:
        'Skill lookup is no longer reachable from this session, so the agent was told not to rely on any skill listed earlier. Turns before this one keep the index they ran with.',
    }
  }
  if (update.change) {
    const { added, removed } = update.change
    const parts = [
      added.length > 0 ? `${added.length} added` : '',
      removed.length > 0 ? `${removed.length} removed` : '',
    ].filter(Boolean)
    return {
      title: 'Skills changed',
      description: `The skill directory changed (${parts.join(', ')}), so the agent was told which skills joined or left. A skill is read in full only when a task calls for it.`,
    }
  }
  const n = update.entries.length
  return {
    title: 'Skill index updated',
    description: `The skill directory changed, so the agent was handed a fresh index of ${n} ${n === 1 ? 'skill' : 'skills'}. It replaces the earlier list; a skill is read in full only when a task calls for it.`,
  }
}

/* ───────────────────────────── shared bits ─────────────────────────── */

function NextActions({ actions }: { actions: string[] }) {
  return (
    <div data-message-next-actions className="flex min-w-0 flex-col gap-1 pt-1">
      <div className="font-medium text-ink">What you can do</div>
      <ol className="flex list-decimal flex-col gap-1 pl-4 text-pretty">
        {actions.map((action) => (
          <li key={action}>{action}</li>
        ))}
      </ol>
    </div>
  )
}

type TechnicalRow = [label: string, value: string]

const TECHNICAL_LABELS: Array<[keyof SystemNoticeTechnicalDetails, string]> = [
  ['provider', 'Provider'],
  ['model', 'Model'],
  ['code', 'Code'],
  ['class', 'Class'],
  ['detail', 'Detail'],
]

function technicalRows(
  details: SystemNoticeTechnicalDetails | undefined,
): TechnicalRow[] {
  if (!details) return []
  return TECHNICAL_LABELS.flatMap(([key, label]) => {
    const value = details[key]
    return typeof value === 'string' && value.length > 0
      ? [[label, value] as TechnicalRow]
      : []
  })
}

function TechnicalDetails({ rows }: { rows: TechnicalRow[] }) {
  return (
    <details data-message-technical-details className="group">
      <summary className="flex min-h-control-md w-fit cursor-pointer list-none items-center gap-1.5 text-sm text-ink-faint select-none hover:text-ink focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-offset-2 focus-visible:ring-ring/50 pointer-coarse:min-h-control-touch [&::-webkit-details-marker]:hidden">
        <span>Technical details</span>
        <ChevronRight
          aria-hidden
          className="size-3.5 shrink-0 transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard) group-open:rotate-90"
        />
      </summary>
      <div className="pt-1">
        <TechnicalList rows={rows} />
        <CopyReport rows={rows} />
      </div>
    </details>
  )
}
