import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Chip,
  ConfirmDialog,
  ErrorBoundary,
  IconButton,
  Panel,
  PanelBody,
  PanelHeader,
  StatusDot,
  StatusPanel,
  type StatusPanelProps,
  Toolbar,
} from '@iii-dev/console-ui'
import {
  ArrowLeft,
  ChevronRight,
  CircleAlert,
  CircleCheck,
  ExternalLink,
  FolderOpen,
  Info,
  Loader2,
  RefreshCw,
  TriangleAlert,
} from '@iii-workers/icons'
import {
  createContext,
  Fragment,
  type ReactNode,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { clock } from './asked'
import { hubOf, useActions, useLocked, useRefreshing, useStale } from './hub'
import {
  drafts,
  envName,
  needsAction,
  plainDetail,
  plainMessage,
  type RowTone,
  setSwitchedFrom,
  type Tone,
  tilde,
  whoName,
} from './model'
import type { PathItem, Route } from './route'
import type { Deploy, Project, Status, WorkerError } from './types'

/** The clock, ticking every `everyMs`; `null` does not tick (the value is the one at mount). */
export function useNow(everyMs: number | null = 1000): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (everyMs === null) return
    const t = setInterval(() => setNow(Date.now()), everyMs)
    return () => clearInterval(t)
  }, [everyMs])
  return now
}

/**
 * A step's header, the same on every Setup and Deploy step: the title and its state chip; on the title's line,
 * right-aligned, the step's one forward action with Cancel or Back (a link) left of it; under the title the sub
 * line, then a faint note (why the action is off, or what it does). There is no copy of the action below. A
 * narrow pane puts the action full width right under the title.
 */
export function StepHeader({
  title,
  chip,
  sub,
  back,
  forward,
  reason,
}: {
  title: ReactNode
  chip?: ReactNode
  sub?: ReactNode
  /** A link left of the forward action: Cancel, Back, or a second way on. */
  back?: ReactNode
  forward?: ReactNode
  reason?: ReactNode
}) {
  return (
    <div className="iii-cloud-stephead">
      <div className="iii-cloud-stephead-title">
        <h2 className="iii-cloud-h">{title}</h2>
        {chip}
      </div>
      {back ? <div className="iii-cloud-stephead-back">{back}</div> : null}
      {forward ? <div className="iii-cloud-stephead-fwd">{forward}</div> : null}
      {sub ? <div className="iii-cloud-stephead-sub">{sub}</div> : null}
      {reason ? <p className="iii-cloud-stephead-reason">{reason}</p> : null}
    </div>
  )
}

/** The link left of a step's forward action (Cancel, Back, Check without saving). */
export function StepLink({
  onClick,
  disabled,
  children,
}: {
  onClick: () => void
  disabled?: boolean
  children: ReactNode
}) {
  return (
    <button type="button" className="iii-cloud-linkbtn iii-cloud-small" disabled={disabled} onClick={onClick}>
      {children}
    </button>
  )
}

const DOT: Record<RowTone, { tone: 'ok' | 'alert' | 'warn' | 'ghost' | 'accent'; pulse?: boolean }> = {
  ok: { tone: 'ok' },
  alert: { tone: 'alert' },
  warn: { tone: 'warn' },
  live: { tone: 'accent', pulse: true },
  edge: { tone: 'ghost' },
}

export function Dot({ tone }: { tone: RowTone | 'ghost' }) {
  const d = tone === 'ghost' ? DOT.edge : DOT[tone]
  // Nothing is there yet (not deployed): a hollow ring (shell.css).
  return <StatusDot tone={d.tone} pulse={d.pulse} data-ring={tone === 'ghost' ? '' : undefined} aria-hidden />
}

/** Spinner for a running check (the shared spin recipe). */
export const Spinner = () => <Loader2 className="iii-ui-spin" aria-hidden />

export const Mono = ({ children }: { children: ReactNode }) => <span className="iii-cloud-mono">{children}</span>

/** A folder path. On a phone it is cut at its start, so the folder's own name stays visible (css `pathcut`). */
export const PathMono = ({ path }: { path: string }) => (
  <span className="iii-cloud-mono iii-cloud-pathcut" title={path}>
    {path}
  </span>
)

/**
 * A file that holds secrets and stays on this machine: an env file with values (`.env`, `.env.local`,
 * `.env.<name>`, but not the templates `.env.example`, `.env.sample`, `.env.template`, `.env.dist`, nor `.envrc`)
 * or a private key (`*.key`, `*.p12`, `*.pfx`, `id_rsa` and the like). `*.pem` is ambiguous (a public CA bundle
 * or a private key), so it counts as an ordinary change.
 */
export const secretLike = (path: string) =>
  // A template or a public key (`.env.production.example`, `id_rsa.pub`) is meant to be committed.
  !/\.(example|sample|template|dist|pub)$/i.test(path) &&
  /(^|\/)(\.env(\.[^/]+)?|[^/]*\.(key|p12|pfx)|id_(rsa|dsa|ecdsa|ed25519)(\.[^/]*)?)$/i.test(path)

/** The uncommitted changes of a folder that are not secret-like: the ones a sentence may count and advise to commit. */
export const uncommittedCount = (files: string[]) => files.filter((f) => !secretLike(f)).length

/** "2 look like secrets and stay on this machine." (a count, never names), or null when none does. */
export function secretsNote(files: string[]): string | null {
  const n = files.filter(secretLike).length
  if (!n) return null
  return `${n} ${n === 1 ? 'looks like a secret and stays' : 'look like secrets and stay'} on this machine.`
}

/** A sentence with each short commit sha (seven hex characters, at least one a digit) set in mono. */
export function monoShas(text: string): ReactNode {
  return text
    .split(/\b((?=[0-9a-f]*\d)[0-9a-f]{7})\b/)
    .map((part, i) => (i % 2 ? <Mono key={part + i}>{part}</Mono> : part))
}

const TINT: Partial<Record<Tone, string>> = { ok: 'ok', alert: 'alert', warn: 'warn' }

/** A state word with its dot on the status tint (`deployState`, `liveOf`): the word stays ink. `ring`: a hollow dot (not deployed). */
export function StatePill({ state, ring }: { state: { label: string; tone: Tone }; ring?: boolean }) {
  return (
    <Chip className="iii-cloud-state" data-tint={TINT[state.tone]} data-ring={ring ? '' : undefined}>
      <Dot tone={state.tone} />
      {state.label}
    </Chip>
  )
}

/** A square mark on the surface (a project's initial, a folder's icon): `lg` is 40, else 32. */
export function Tile({ mark, size, children }: { mark?: string; size?: 'lg'; children?: ReactNode }) {
  return (
    <span className="iii-cloud-tile" data-size={size} data-mark={mark} aria-hidden>
      {children}
    </span>
  )
}

/**
 * One row of a list, the recipe of the Home's side lists, Add a project's lists and the folder browser: a `lead`
 * (a dot, a Tile, an icon), the `name` with its `sub` line under it, what the row `end`s with, and a chevron when
 * it opens something. With `onClick` the whole row is its button; without, `end` may hold its own. `size` is the
 * padding: the Home's 12 (default), Add's lists 14 (`lg`), the folder browser's 8 (`sm`). A hairline divides the
 * rows of a `.iii-cloud-listrows` parent.
 */
export function ListRow({
  lead,
  name,
  sub,
  subTitle,
  end,
  chevron,
  size,
  onClick,
  disabled,
  pending,
}: {
  lead?: ReactNode
  name: ReactNode
  sub?: ReactNode
  /** The whole sentence, on the element that clamps it. */
  subTitle?: string
  end?: ReactNode
  chevron?: boolean
  size?: 'lg' | 'sm'
  onClick?: () => void
  disabled?: boolean
  /** Busy with its own press (a project on its way): stays focusable, `aria-disabled`, and a press does nothing. */
  pending?: boolean
}) {
  const body = (
    <>
      {lead}
      <span className="iii-cloud-listrow-text">
        <span className="iii-cloud-listrow-name">{name}</span>
        {sub ? (
          <span className="iii-cloud-desc iii-cloud-listrow-sub" title={subTitle}>
            {sub}
          </span>
        ) : null}
      </span>
      {end}
      {chevron ? <ChevronRight className="iii-cloud-chev" aria-hidden /> : null}
    </>
  )
  return onClick ? (
    <button
      type="button"
      className="iii-cloud-listrow"
      data-size={size}
      disabled={disabled}
      aria-disabled={pending || undefined}
      onClick={() => {
        if (!pending) onClick()
      }}
    >
      {body}
    </button>
  ) : (
    <div className="iii-cloud-listrow" data-size={size}>
      {body}
    </div>
  )
}

/** A step of a `StepList`: what leads it (a mark, a number), its title and the detail under it; `now` is the one going on. */
export type StepItem = {
  key: string
  lead: ReactNode
  title: ReactNode
  detail?: ReactNode
  state?: 'done' | 'now' | 'next'
}

/** The steps of a way, in order: the agent's window and the review's "What happens next". `lg` is a card's rows. */
export function StepList({ steps, label, size }: { steps: StepItem[]; label?: string; size?: 'lg' }) {
  return (
    <ol className="iii-cloud-steps" aria-label={label} data-size={size}>
      {steps.map((s) => (
        <li key={s.key} data-state={s.state} aria-current={s.state === 'now' ? 'step' : undefined}>
          {s.lead}
          <span className="iii-cloud-steps-text">
            <span>{s.title}</span>
            {s.detail ? <span className="iii-cloud-desc">{s.detail}</span> : null}
          </span>
        </li>
      ))}
    </ol>
  )
}

/**
 * A card with a header: the title (a heading; `onTitle` makes it a link), its `count` beside it, a faint `sub`
 * line after that (a window, a total, "6 found"), a right-hand `note` (faint) and `end` (an action); then the body
 * (`flush`: a list or table fills it). The look of "You", "Your agent", "Deployments", the chart and the lines of
 * Logs. `label` is what a screen reader names the card, when it is not the title (a day's name).
 */
export function SectionCard({
  title,
  label,
  count,
  sub,
  note,
  onTitle,
  end,
  flush,
  className,
  busy,
  children,
}: {
  title: string
  label?: string
  count?: number
  sub?: ReactNode
  note?: ReactNode
  onTitle?: () => void
  end?: ReactNode
  flush?: boolean
  className?: string
  busy?: boolean
  children: ReactNode
}) {
  return (
    <Panel
      className={className ? `iii-cloud-panel ${className}` : 'iii-cloud-panel'}
      role="region"
      aria-label={label ?? title}
      aria-busy={busy || undefined}
    >
      <PanelHeader className="iii-cloud-panel-head">
        <span className="iii-cloud-row">
          <h2>
            {onTitle ? (
              <button type="button" className="iii-cloud-titlelink" onClick={onTitle}>
                {title}
              </button>
            ) : (
              title
            )}
          </h2>
          {count != null ? <span className="iii-cloud-count">{count}</span> : null}
          {sub ? <span className="iii-cloud-desc">{sub}</span> : null}
        </span>
        {note || end ? (
          <span className="iii-cloud-panel-end">
            {note}
            {end}
          </span>
        ) : null}
      </PanelHeader>
      {flush ? children : <PanelBody className="iii-cloud-panel-body">{children}</PanelBody>}
    </Panel>
  )
}

/**
 * One row of a card of facts: a `label`, its value (`children`) with a faint `note` under it, and an `action`
 * at the end, usually "Change" (`onChange`). The confirm screen and the secrets page both read this way.
 */
export function DetailRow({
  label,
  note,
  action,
  onChange,
  changeLabel,
  children,
}: {
  label: string
  note?: ReactNode
  action?: ReactNode
  /** Shorthand for the "Change" action. */
  onChange?: () => void
  /** What a screen reader says for "Change" ("Change folder"). */
  changeLabel?: string
  children: ReactNode
}) {
  return (
    <div className="iii-cloud-detail">
      <span className="iii-cloud-detail-label">{label}</span>
      <span className="iii-cloud-detail-value">
        {children}
        {note ? <span className="iii-cloud-detail-note">{note}</span> : null}
      </span>
      {action ??
        (onChange ? (
          <button
            type="button"
            className="iii-cloud-linkbtn iii-cloud-small"
            aria-label={changeLabel}
            onClick={onChange}
          >
            Change
          </button>
        ) : null)}
    </div>
  )
}

/** The one primary action of a page header ("Deploy to dev", "Continue"): the title's line, full width on a phone. */
export function PageAction({
  onClick,
  disabled,
  children,
}: {
  onClick: () => void
  disabled?: boolean
  children: ReactNode
}) {
  return (
    <Button variant="primary" className="iii-cloud-pageaction" disabled={disabled} onClick={onClick}>
      {children}
    </Button>
  )
}

/** The hidden words a screen reader needs after a link that opens a new tab. */
export const NewTabHint = () => <span className="iii-cloud-sr"> (opens in a new tab)</span>

/** A small secondary button that opens `href` in a new tab (GitHub, iii cloud, the app). */
export function LinkButton({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Button size="sm" variant="secondary" asChild>
      <a href={href} target="_blank" rel="noreferrer">
        {children}
        <ExternalLink aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  )
}

/** A worker error as a panel: plain headline in ink, the fix or explanation as detail, never the code. */
export function ErrorPanel({
  error,
  variant = 'alert',
  action,
}: {
  error: WorkerError
  variant?: 'alert' | 'warn'
  action?: ReactNode
}) {
  return <Notice variant={variant} headline={plainMessage(error)} detail={plainDetail(error)} action={action} />
}

const NOTICE_ICON = { info: <Info />, success: <CircleCheck />, warn: <TriangleAlert />, alert: <CircleAlert /> }

/**
 * Moves focus to the place's heading (an `h1`/`h2` with `tabIndex={-1}`): call it when the element that held focus goes
 * away. Returns whether a heading took it.
 */
export function focusPlaceHeading(): boolean {
  // The place the focus is in (the page may hold more than one); else the first.
  const place =
    document.activeElement?.closest('.iii-cloud-main') ?? document.querySelector('.iii-cloud-main') ?? document
  const h = place.querySelector<HTMLElement>('h1[tabindex="-1"], h2[tabindex="-1"]')
  h?.focus()
  return !!h && document.activeElement === h
}

/**
 * The shared StatusPanel with its icon, announced (`role` alert for the alert variant, status otherwise; a `role` prop
 * wins); the scoped class keeps the headline ink (only the tint and icon carry the status). When it goes away with
 * focus inside, focus moves to the place's heading (`focusPlaceHeading`) instead of the page's start.
 */
export function Notice({ variant = 'info', className, headline, ...rest }: StatusPanelProps) {
  // Layout cleanup runs before the node leaves the page, while focus is still inside it.
  useLayoutEffect(
    () => () => {
      const a = document.activeElement
      if (a?.closest('[role="alert"], [role="status"]')) focusPlaceHeading()
    },
    [],
  )
  return (
    <StatusPanel
      variant={variant}
      icon={NOTICE_ICON[variant]}
      className={className}
      role={variant === 'alert' ? 'alert' : 'status'}
      {...rest}
      headline={<span className="iii-cloud-ink">{headline}</span>}
    />
  )
}

/**
 * A secondary small button for a retry: pressing it shows a spinner and `aria-busy` until `onRetry` settles, so the
 * press is seen to do something. `aria-disabled` (not `disabled`) keeps focus on it.
 */
export function RetryButton({ label, onRetry }: { label: string; onRetry: () => Promise<unknown> | undefined }) {
  const [busy, setBusy] = useState(false)
  return (
    <Button
      variant="secondary"
      size="sm"
      aria-busy={busy || undefined}
      aria-disabled={busy || undefined}
      onClick={() => {
        if (busy) return
        setBusy(true)
        void Promise.resolve(onRetry()).finally(() => setBusy(false))
      }}
    >
      {busy ? <Spinner /> : null}
      {label}
    </Button>
  )
}

/** One panel of the page: when it throws, it says so in plain words and the rest of the page keeps working. */
export function Guard({
  what,
  resetOn,
  host,
  children,
}: {
  what: string
  resetOn?: string
  /** With the host, "Try again" also reads the shared feeds again: a crash from a bad answer can recover. */
  host?: Host
  children: ReactNode
}) {
  // "Try again" mounts the panel anew: a new key resets the boundary.
  const [attempt, setAttempt] = useState(0)
  // A panel that broke is tried again when `resetOn` (the route) changes: moving places is a new start. A panel that
  // works is left alone, so its state survives the move.
  const broke = useRef(false)
  const first = useRef(true)
  useEffect(() => {
    if (first.current) first.current = false
    else if (broke.current) {
      broke.current = false
      setAttempt((n) => n + 1)
    }
  }, [resetOn])
  return (
    <ErrorBoundary
      key={attempt}
      fallback={() => {
        broke.current = true
        return (
          <Notice
            variant="alert"
            headline={`${what} can't be shown`}
            detail="The rest of the page still works."
            action={
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  broke.current = false
                  if (host) void hubOf(host).refresh(true)
                  setAttempt(attempt + 1)
                }}
              >
                Try again
              </Button>
            }
          />
        )
      }}
    >
      {children}
    </ErrorBoundary>
  )
}

/** Where a cloud read stands: an answer is `ok` (an empty one too), no answer yet is `reading`, a refusal `failed`. */
export type ReadState = 'ok' | 'reading' | 'failed'
export const readOf = (c: { data: unknown; error: unknown }): ReadState =>
  c.data ? 'ok' : c.error ? 'failed' : 'reading'
/**
 * The words for a read that has not answered, in place of the fact it would have given ("Nothing new to deploy",
 * "Not deployed yet", a hidden panel): never an empty answer. `what` is a lower-case noun phrase.
 */
export function Unread({
  what,
  state,
  retry,
  note,
}: {
  what: string
  state: Exclude<ReadState, 'ok'>
  retry?: () => void
  note?: string
}) {
  return (
    <p className="iii-cloud-desc iii-cloud-unread" role="status">
      {state === 'reading' ? (
        `Reading ${what}…`
      ) : (
        <>
          {`${what.charAt(0).toUpperCase()}${what.slice(1)} couldn't be read${note ? `. ${note}` : ''} · `}
          {retry ? (
            <button type="button" className="iii-cloud-linkbtn" onClick={retry}>
              Try again
            </button>
          ) : (
            'Try again in a moment'
          )}
        </>
      )}
    </p>
  )
}

/**
 * A deployment of any project on this machine waits for the person (iii cloud holds it for approval) and the
 * screen does not already show it. Shown means only: the deploy screen that follows that very deployment, and
 * that environment's own page (not its check view, its secrets, or another deployment's record).
 */
export function waitingElsewhere(s: Status, r?: Route): boolean {
  const home = r?.at === 'env' && !r.deploy ? r.env || s.project?.environment?.id : null
  return moving(s).some(
    (m) =>
      needsAction(m.deploy) &&
      !(r?.at === 'deploy' && r.deploy === m.deploy.id) &&
      // Its own record is where it is already said.
      !(r?.at === 'env' && r.deploy === m.deploy.id) &&
      !(!m.other && home && m.deploy.environment_id === home),
  )
}

/** A phone's primary action, at the bottom of the pane. */
export function ActionBar({ narrow, action, note }: { narrow: boolean; action?: ReactNode; note?: ReactNode }) {
  if (!narrow || !action) return null
  return (
    <div className="iii-cloud-cs-bar">
      {action}
      {note ? <span className="iii-cloud-cs-barnote">{note}</span> : null}
    </div>
  )
}

/**
 * A place's title row (Overview, Deployments, Check, Logs; all but the overview add `iii-cloud-placetitle`, which names a
 * place the top bar does not): the title, the line under it (`line`, with the state
 * beside it), anything else under that (`below`), and its links and actions at the end (`children`).
 */
export function PlaceTitle({
  title,
  line,
  lineClass,
  className,
  below,
  children,
}: {
  title: ReactNode
  line: ReactNode
  lineClass?: string
  className?: string
  below?: ReactNode
  children?: ReactNode
}) {
  return (
    <div className={className ? `iii-cloud-ovhead ${className}` : 'iii-cloud-ovhead'}>
      <div className="iii-cloud-ovhead-text">
        <h2 className="iii-cloud-ovtitle">{title}</h2>
        <span className={lineClass ? `iii-cloud-ovhead-line ${lineClass}` : 'iii-cloud-ovhead-line'}>{line}</span>
        {below}
      </div>
      {children}
    </div>
  )
}

/** A link back to the screen before: an arrow and where it goes ("Back to Projects", "Deployments"). */
export function BackLink({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" className="iii-cloud-backlink" onClick={onClick}>
      <ArrowLeft aria-hidden />
      {children}
    </button>
  )
}

/** True inside the project's shell on a wide pane: its top bar says where the page is, so a path bar is only the page's title. */
export const InShell = createContext(false)

/**
 * The one path bar at the top of every area's PageMain: the ancestors as links, " / ", the place itself as
 * the page's heading. Narrow: a back button to the parent (the last ancestor that goes somewhere) and the
 * place only. `children` follow the name (a chip, the address); `end` holds "as of", Refresh and actions.
 */
export function PathBar({
  path,
  go,
  narrow,
  rule,
  children,
  end,
  status,
  route,
}: {
  path: PathItem[]
  go: (r: Route) => void
  narrow?: boolean
  /** A hairline under the bar, when no tab row follows it. */
  rule?: boolean
  children?: ReactNode
  end?: ReactNode
  /** With the status and the page's route, the "Home" crumb carries a dot while a held deployment is not on this screen. */
  status?: Status
  route?: Route
  /** Not read. */
  host?: Host
}) {
  const here = path[path.length - 1]
  const inShell = useContext(InShell)
  const held = status ? waitingElsewhere(status, route) : false
  // In the project's shell the top bar names the project and environment (and keeps as of and Refresh): the bar is
  // the page's title, and what the page adds beside it.
  if (inShell)
    return (
      <Toolbar aria-label={here.label} className="iii-cloud-envhead iii-cloud-placehead" end={end}>
        {route && 'env' in route && here.label.startsWith('Deployment #') ? (
          <BackLink onClick={() => go({ at: 'deployments', env: route.env })}>Deployments</BackLink>
        ) : null}
        <h2 className="iii-cloud-ovtitle">{here.label}</h2>
        {children}
      </Toolbar>
    )
  const dot = <StatusDot tone="warn" className="iii-cloud-crumb-dot" aria-hidden />
  const up = path.slice(0, -1)
  const parent = up.filter((p) => p.to).at(-1)
  const toProjects = parent?.to?.at === 'start'
  return (
    <Toolbar aria-label={here.label} className="iii-cloud-envhead" data-rule={rule ? '' : undefined} end={end}>
      {narrow ? (
        <>
          {parent?.to ? (
            <IconButton
              label={
                held && parent.to.at === 'start'
                  ? `Back to ${parent.label}. A deployment needs you`
                  : `Back to ${parent.label}`
              }
              variant="ghost"
              className="iii-cloud-crumb-back"
              onClick={() => go(parent.to as Route)}
            >
              <ArrowLeft />
              {held && parent.to.at === 'start' ? dot : null}
            </IconButton>
          ) : null}
          <h2 className="iii-cloud-head-title iii-cloud-head-name">{here.label}</h2>
          {held && !toProjects ? (
            // Back goes to the environment here, so Home gets its own small control while something waits.
            <IconButton
              label="A deployment needs you: see Home"
              variant="ghost"
              className="iii-cloud-crumb-back"
              onClick={() => go({ at: 'start' })}
            >
              <FolderOpen />
              {dot}
            </IconButton>
          ) : null}
        </>
      ) : (
        <nav aria-label="Breadcrumb" className="iii-cloud-crumbs">
          {up.map((p) => (
            <Fragment key={p.to?.at ?? p.label}>
              {p.to ? (
                <button
                  type="button"
                  className="iii-cloud-crumbs-up"
                  aria-label={held && p.to.at === 'start' ? 'A deployment needs you: see Home' : undefined}
                  onClick={() => go(p.to as Route)}
                >
                  {p.label}
                  {held && p.to.at === 'start' ? dot : null}
                </button>
              ) : (
                <span>{p.label}</span>
              )}
              <span aria-hidden> / </span>
            </Fragment>
          ))}
          <h2 className="iii-cloud-head-title" aria-current="page">
            {here.label}
          </h2>
        </nav>
      )}
      {children}
    </Toolbar>
  )
}

/**
 * A deploy going on, wherever it was made. `other`: not the folder in use (switching takes `path`; none known:
 * only iii cloud can show it). `name` and `env` are null when the worker never knew them.
 */
export type Moving = {
  deploy: Deploy
  other: boolean
  name: string | null
  env: string | null
  path: string | null
  cloudProject: string | null
}

/**
 * Every deploy going on (running, or waiting on the person) of every project and environment, newest first:
 * `running_deploys`; a worker without it says only the selected environment's (`deploys`).
 */
export function moving(s: Status): Moving[] {
  const p = s.project
  const envOf = (id: string) => p?.environments.find((e) => e.id === id)?.name ?? null
  const on = (d: Deploy) => d.outcome === 'running' || needsAction(d)
  if (!s.running_deploys)
    return s.deploys.filter(on).map((d) => ({
      deploy: d,
      other: false,
      name: null,
      env: envOf(d.environment_id),
      path: p?.path ?? null,
      cloudProject: p?.cloud_project?.id ?? null,
    }))
  return s.running_deploys
    .filter((r) => on(r.deploy))
    .map((r) => {
      // An environment of this project, made from this folder (or a folder the worker never knew): this project's.
      const mine = !!envOf(r.deploy.environment_id) && (!r.path || r.path === p?.path)
      return {
        deploy: r.deploy,
        other: !mine,
        name: mine ? null : (r.project_name ?? r.repository),
        env: r.environment_name ?? envOf(r.deploy.environment_id),
        path: r.path,
        cloudProject: r.cloud_project_id,
      }
    })
}

/** "as of 14:40" and Refresh: reads the status again, and with it every cloud route on the page. */
export function Fresh({ host, status, narrow }: { host: Host; status: Status; narrow?: boolean }) {
  // A refresh reads the folder, GitHub and iii cloud: a few seconds, so the button says it is on it.
  // Pressed here or started by the page itself (it came back to the tab): both say so.
  const reading = useRefreshing(host)
  const refresh = async () => {
    if (reading) return
    await hubOf(host).refresh(true)
  }
  return (
    <>
      {/* A phone keeps Refresh alone (canvas Ov3). */}
      {status.refresh_error ? (
        <span className="iii-cloud-desc" title={plainMessage(status.refresh_error)}>
          {reading
            ? 'refreshing'
            : `couldn't reach iii cloud${status.refreshed_at ? ` · as of ${clock(status.refreshed_at)}` : ''}`}
        </span>
      ) : status.refreshed_at && !narrow ? (
        <span className="iii-cloud-desc">{reading ? 'refreshing' : `as of ${clock(status.refreshed_at)}`}</span>
      ) : null}
      <IconButton
        label="Refresh"
        variant="ghost"
        aria-disabled={reading || undefined}
        aria-busy={reading || undefined}
        onClick={refresh}
      >
        <RefreshCw className={reading ? 'iii-ui-spin' : undefined} />
      </IconButton>
    </>
  )
}

/**
 * Taking a project up again: `project::use`, then its home (or `then`, such as a deploy's follow page, once the
 * status has the project). It asks first only while something typed is unsaved (`useLeave`). An environment that is gone
 * falls back to the project's default: the home says so. `switching` is the key of the place on its way; render
 * `dialog` once.
 */
export function useSwitch(host: Host, status: Status, go: (r: Route) => void) {
  const { busy, error, call } = useActions(host)
  const { leave, dialog } = useLeave(host, status)
  const [target, setTarget] = useState<{ key: string; name: string } | null>(null)
  const switchTo = (
    key: string,
    name: string,
    payload: Record<string, unknown>,
    envName?: string | null,
    then?: Route,
  ) =>
    leave(name, () => {
      setTarget({ key, name })
      void call<Project>('use', 'iii-cloud::project::use', payload).then(async (out) => {
        setTarget(null)
        if (out === null) return
        const note = out?.fell_back_from
          ? `${envName ?? 'That environment'} no longer exists; showing ${out.environment?.name ?? 'the default environment'}`
          : undefined
        if (then && !note) {
          await hubOf(host).refresh(false)
          return go(then)
        }
        go(note ? { at: 'env', env: '', note } : { at: 'env', env: '' })
      })
    })
  const going = busy === 'use' ? target : null
  // Opening a project takes seconds (its copy, its checkout, iii cloud's reads): say so wherever it was asked from.
  return {
    switching: going?.key ?? null,
    error,
    switchTo,
    leave,
    dialog: (
      <>
        {dialog}
        {going ? (
          <div className="iii-cloud-switching" role="status">
            <Spinner />
            {`Opening ${going.name}…`}
          </div>
        ) : null}
      </>
    ),
  }
}

/**
 * The worker stopped answering: the page keeps its last status, and saves stay locked (`useLocked`). `home`: said on
 * Home, whose rows are not "greyed out" project statuses.
 */
export function StaleNotice({ host, status, home }: { host: Host; status: Status; home?: boolean }) {
  if (!useStale(host)) return null
  return (
    <Notice
      variant="warn"
      headline={`The iii cloud worker on this machine isn't answering · showing what it said${status.refreshed_at ? ` at ${clock(status.refreshed_at)}` : ''}`}
      detail={
        home
          ? 'Rows show what it said then. Opening another project waits until it answers. This page keeps trying.'
          : 'Statuses are greyed out until it answers. Deploying and saves stay locked. This page keeps trying.'
      }
      action={<RetryButton label="Try again" onRetry={() => hubOf(host).refresh(true)} />}
    />
  )
}

const sentence = (parts: string[]) => {
  const text = parts.length > 1 ? `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}` : (parts[0] ?? '')
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** While `has`, this component holds a typed value that is not saved: `useLeave` counts it. */
export function useDraft(has: boolean) {
  useEffect(() => {
    if (!has) return
    const me = Symbol('draft')
    drafts.add(me)
    return () => void drafts.delete(me)
  }, [has])
}

/** What is going on in the worker: a check running, a deploy under way, an agent at work (working, not waiting on the person). */
export function whatGoes(s: Status): string[] {
  return [
    s.check?.run?.status === 'running' ? 'a check is running' : null,
    s.deploys.some((d) => d.outcome === 'running' && !needsAction(d)) ? 'a deploy is going' : null,
    s.agent?.state === 'working' ? 'your agent is at work' : null,
  ].filter((w): w is string => !!w)
}

/**
 * Leaving asks only when something would be lost, and says what really happens. `leave(to, run)` opens another place:
 * it asks only while a typed value is unsaved (`drafts`), and otherwise runs at once. `leave(to, run, true)` is Sign
 * out, `leave(to, run, 'switch')` (or `to` "Switch account") is Switch account, `leave(to, run, 'browser')` is an API
 * key session moving to a browser sign-in: each always asks, with a title from the action. The dialog's own first
 * focus (Cancel, "Stay") stays. Render `dialog`. A confirm while the page is locked (`useLocked`) only closes an
 * opening's dialog.
 */
export function useLeave(host: Host, status: Status) {
  const locked = useLocked(host, status)
  type Kind = 'open' | 'signout' | 'switch' | 'browser'
  const [ask, setAsk] = useState<{ to: string; run: () => void; kind: Kind } | null>(null)
  // The last ask stays for the words while the dialog closes, so they do not flash another question.
  const shown = useRef(ask)
  if (ask) shown.current = ask
  const last = ask ?? shown.current
  const here = envName(status) || status.project?.repository || 'this project'
  const leave = (to: string, run: () => void, ending: boolean | 'signout' | 'switch' | 'browser' = false) => {
    const kind: Kind = !ending
      ? 'open'
      : ending === 'browser'
        ? 'browser'
        : ending === 'switch' || to === 'Switch account'
          ? 'switch'
          : 'signout'
    if (kind === 'open' && drafts.size === 0) return run()
    setAsk({ to, run, kind })
  }
  // The account is named as the header names it (`whoLine`).
  const who = whoName(status.connection, '') || undefined
  const lost = drafts.size ? ' What you typed is lost.' : ''
  const going = whatGoes(status)
  const goes = going.length ? `${sentence(going)}. ` : ''
  const kind0 = last?.kind
  const title =
    kind0 === 'signout'
      ? 'Sign out of iii cloud?'
      : kind0 === 'switch'
        ? 'Switch account?'
        : kind0 === 'browser'
          ? 'Sign in with your browser?'
          : `Leave ${here} with something not saved?`
  const stops =
    'a running check and a deployment you follow stop reaching iii cloud. Deployments already in iii cloud go on.'
  const description =
    kind0 === 'signout'
      ? `${goes}After you sign out, ${stops}${lost}`
      : kind0 === 'switch'
        ? `${who ? `You are signed in as ${who}. ` : ''}${goes}Switching signs you out first, so ${stops} Your agent acts as the new account after you switch. If you cancel the new sign-in, you stay signed out.${lost}`
        : kind0 === 'browser'
          ? `${goes}This API key session ends and a browser sign-in starts, so ${stops} If you cancel the new sign-in, you stay signed out.${lost}`
          : `What you typed is not saved, and is lost if you open ${last?.to ?? 'another place'}.`
  const dialog = (
    <ConfirmDialog
      open={!!ask}
      onOpenChange={(open) => {
        if (!open) setAsk(null)
      }}
      title={title}
      description={description}
      confirmLabel={last?.kind === 'open' ? `Open ${last.to}` : (last?.to ?? '')}
      cancelLabel="Stay"
      onConfirm={() => {
        const run = ask?.run
        const kind = ask?.kind
        setAsk(null)
        if (kind === 'switch') setSwitchedFrom(who ?? null)
        if (!locked || kind !== 'open') run?.()
      }}
    />
  )
  return { leave, dialog }
}

/** The state sections the worker names (`reset.sections`: the fields of its state file), in a person's words. */
const SECTION_WORDS: Record<string, string> = {
  connection: 'your sign-in',
  pending_device: 'your sign-in',
  project: 'your projects',
  candidate: 'your projects',
  recent_projects: 'your projects',
  project_deleted: 'your projects',
  environment_deleted: 'your projects',
  check: 'saved checks',
  checks: 'saved checks',
  check_sources: 'saved checks',
  run_keys: 'saved checks',
  run_wrote: 'saved checks',
  run_unrecorded: 'saved checks',
  skipped_values: 'your choices in checks',
  skipped_problems: 'your choices in checks',
  auto_filled: 'your choices in checks',
  override_choices: 'your choices in checks',
  env_switched: 'your choices in checks',
  handoffs: 'agent hand-offs',
  merges: 'pending merges',
  deploys: 'deployments you started here',
  worker_deploys: 'deployments you started here',
  deploy_origins: 'deployments you started here',
  secrets: 'secret requests',
  variables: 'variables',
  pr: 'pull requests',
  pr_error: 'pull requests',
  worktree_started: 'working copies',
  worktree_base: 'working copies',
  worktree_from_head: 'working copies',
  worktree_source: 'working copies',
  worktree_source_sha: 'working copies',
  create_attempts: 'project creation attempts',
  dismissed_alerts: 'dismissed alerts',
  refreshed_at: 'what it last read from iii cloud',
  refresh_error: 'what it last read from iii cloud',
  iii_version: 'what it last read from iii cloud',
  cloud_engine: 'what it last read from iii cloud',
}

/**
 * Some local records were set aside when the worker started. Shown on every place (first sign-in, setup and
 * the project's); Home's own list renders none, so it is left out there (`start`). It names what is gone
 * (`reset.sections`), when (`reset.at`) and the next step; the path goes through `tilde()`.
 */
export function ResetNotice({ host, status }: { host: Host; status: Status }) {
  const dismiss = useActions(host)
  const r = status.reset
  if (!r) return null
  const everything = r.sections.length === 0 || r.sections.includes('everything')
  const gone = everything
    ? 'all of its local records'
    : sentence([...new Set(r.sections.map((x) => SECTION_WORDS[x] ?? 'some saved records'))]).toLowerCase()
  // A time of today needs no "on": "at 06:53"; another day is "on 8 Dec 06:53".
  const when = r.at ? clock(r.at) : ''
  const at = when ? (/^\d{1,2}:\d{2}$/.test(when) ? ` at ${when}` : ` on ${when}`) : ''
  const signIn = everything || r.sections.includes('connection') ? ' Sign in again if it asks.' : ''
  return (
    <Notice
      variant="warn"
      headline={r.file ? 'Some local records were set aside' : "Some local records couldn't be read or set aside"}
      detail={
        r.file
          ? `This worker couldn't read ${gone}${at}. The file was set aside in ${tilde(r.file)}. Nothing changed in iii cloud.${signIn} Open your projects to see what is still known.`
          : `This worker couldn't read ${gone}${at}, and couldn't set them aside. They are left as they were, and what you do here isn't saved until that is fixed. Nothing changed in iii cloud.${signIn}`
      }
      action={
        <Button
          size="sm"
          variant="secondary"
          aria-disabled={dismiss.busy !== null || undefined}
          onClick={() => {
            if (dismiss.busy === null) void dismiss.call('reset', 'iii-cloud::state::reset::dismiss')
          }}
        >
          Dismiss
        </Button>
      }
    />
  )
}
