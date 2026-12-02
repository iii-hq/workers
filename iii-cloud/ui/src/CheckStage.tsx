// The one screen every deploy from this page goes through, as far as the check, top down: the header (what goes, and
// the one primary action), a notice for what locks Deploy and is not the code, the agent's bar, the check's two
// lines (iii cloud's plan and the local run, each opening in place), one list of problems (who fixes each), and the
// secrets and variables. What a deploy does is said by its confirmation. DeployFlow puts it in the area and shows the
// deployment itself.

import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Input,
  LiveRegion,
  TerminalStream,
} from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import {
  ChevronDown,
  ChevronRight,
  CircleAlert,
  CircleDashed,
  Check as Done,
  Info,
  Loader2,
  Lock,
  LockOpen,
} from 'lucide-react'
import { Fragment, type ReactNode, useEffect, useRef, useState } from 'react'
import { AgentBar, AgentControls } from './AgentRow'
import { AutoButton } from './AutoButton'
import { useDeployments } from './api'
import {
  announce,
  askedAt,
  clearAnnouncement,
  clock,
  FOLDER_NOTE,
  useAnnouncement,
  useFolderNote,
  useLaunch,
} from './asked'
import { ConfigImportDialog } from './ConfigImport'
import { sameCommit } from './commits'
import { servingOf } from './EnvOverview'
import { configAction, findings, groupSame, type Item, location, needsYou } from './findings'
import { canOpenChat, chatOf, handOff, openAgentChat } from './handoff'
import { hubOf, useActions, useCheckError, useChecking, useLocked } from './hub'
import {
  ACTIVE_AGENT,
  activeSameKind,
  agentAsks,
  agentScope,
  agentWorking,
  appFile,
  CHECK_AGAIN,
  cloudPending,
  cloudPendingNote,
  configDir,
  conflictFiles,
  deployableCheck,
  deployBusy,
  duration,
  envHead,
  envPageUrl,
  inAgentScope,
  isFailedDeploy,
  isPersonValue,
  lastWentLive,
  listMayHideServing,
  looksLikeTest,
  mergedAndLive,
  minutesLabel,
  needsAction,
  notConnected,
  openProblems,
  opensToPublic,
  plainDetail,
  plainMessage,
  plural,
  postgresNote,
  problemTitle,
  RESOURCE_KIND,
  recentDeployRange,
  roleOf,
  runTail,
  runWords,
  sendLabel,
  servingNamed,
  settingWords,
  sha7,
  signInRequired,
  sourceLabel,
  stageLabel,
  stageText,
  stageTime,
  totalsRange,
  typicalDeployMs,
  UNSENT,
  unsent,
  usablePr,
  waitsFor,
  wayOf,
  workingOnIds,
} from './model'
import {
  Dot,
  ErrorPanel,
  LinkButton,
  Mono,
  Notice,
  PageAction,
  SectionCard,
  Spinner,
  StatePill,
  StepHeader,
  useNow,
} from './parts'
import type { Route } from './route'
import type { AgentRun, Check, CheckRequest, Deploy, Run, Status, ValuesSaved, WorkerError } from './types'
import { ValuesCard } from './ValuesCard'
import { useValues, ValuesDialog } from './ValuesEditor'

export type CheckStageProps = {
  host: Host
  status: Status
  go: (r: Route) => void
  narrow: boolean
  /** Setup still passes it until the first-time package drops its check step; the screen does not read it. */
  scenario?: 'setup' | 'change'
  /** The Change panel, open under the header (DeployFlow keeps it), and what its link does. */
  panel?: ReactNode
  /** "Change" was pressed: its button, so the panel can give the focus back to this very one. */
  onChange?: (trigger: HTMLElement) => void
}

type Mark = 'ok' | 'bad' | 'work' | 'wait' | 'note'
type Row = {
  key: string
  mark: Mark
  aria?: string
  label: ReactNode
  state: string
  detail?: string | null
}
type Act = {
  label: string
  onClick?: () => void
  href?: string
  disabled?: boolean
  /** It deploys: it obeys the same locks as the primary deploy action. */
  deploys?: boolean
}
/** A panel for why the check can't finish (or what only the cloud saw), in place of its result. */
type Stop = {
  key: string
  variant: 'info' | 'warn' | 'alert'
  headline: string
  detail: ReactNode
  acts: Act[]
  /** It keeps the deploy button off; the note says why. */
  lock?: string
}

const DOCKER_DOCS = 'https://docs.docker.com/get-started/get-docker/'
/** Where the local run stops for Docker: what each code says first (the worker's own words follow). */
const DOCKER_HEAD: Record<string, string> = {
  DOCKER_MISSING: "Docker isn't installed on this machine",
  DOCKER_NOT_RUNNING: "Docker isn't running on this machine",
  DOCKER_PERMISSION: "This user isn't allowed to use Docker on this machine",
  DOCKER_FAILED: 'Docker stopped the local run on this machine',
}
const AT_LEAST =
  'iii cloud stops at the first thing it cannot accept, so more can show up after the first round is fixed.'
const UNLOCKS = 'Unlocks when a check passes'
/** Worker notes about what the local run did to files: a quiet line under Details, never a warning. */
const QUIET = new Set(['RUN_LEFT_FILES', 'RUN_FILES_RESTORED'])
/** A sentence with its end mark: the worker's own messages may have none ("iii cloud answered 503"). */
const sentence = (t: string) => (/[.!?]$/.test(t.trim()) ? t.trim() : `${t.trim()}.`)
const MARKS = {
  ok: [Done, 'done'],
  bad: [CircleAlert, 'problem'],
  work: [Loader2, 'working'],
  wait: [CircleDashed, 'next'],
  note: [Info, 'warning'],
} as const

const elapsed = (ms: number) => {
  const t = Math.max(0, Math.round(ms / 1000))
  return t < 60 ? `${t} s` : `${Math.floor(t / 60)} min ${t % 60} s`
}
const agentOn = (s: Status) => !!s.agent && ACTIVE_AGENT.includes(s.agent.state)

/**
 * The failed deployment a deploy-fix agent is on: the one its hand-off names (`handoff_brief.deploy`), else the
 * environment's newest failed one (an older worker's brief names none). Undefined when no such agent is on.
 */
export function fixedDeploy(s: Status, envId: string): Deploy | undefined {
  if (!agentOn(s) || (s.agent?.kind ?? s.handoff_brief?.kind) !== 'deploy_fix') return undefined
  const named = s.handoff_brief?.kind === 'deploy_fix' ? s.handoff_brief.deploy?.id : undefined
  return named
    ? // Only a failed one: "keeps restarting" hands off the deployment that serves, which is no failure to fix.
      s.deploys.find((d) => d.id === named && isFailedDeploy(d))
    : s.deploys.find((d) => d.environment_id === envId && isFailedDeploy(d))
}
/** The agent is on the check's fixes (a ready or deploy-fix hand-off); stalled stays here. */
const fixing = (s: Status) => agentOn(s) && (s.agent?.kind ?? s.handoff_brief?.kind ?? 'ready') !== 'pull_request'
const github = (s: Status, path: string) => `https://github.com/${s.project?.repository ?? ''}/${path}`

/**
 * Why nothing that sends `iii-cloud::deploy` may be pressed now, or null: an out-of-date page or a sign-in to renew,
 * a deploy being sent, the agent fixing a failed deployment, another deployment going. One answer for every control
 * (the primary action, "without it", Confirm on a held deployment, and the production dialog's own button).
 */
export function deployLockReason(
  s: Status,
  envId: string,
  o: { stale: boolean; sending: boolean; exceptId?: string },
): string | null {
  if (o.stale) return 'The page is out of date or signed out. Sign in or refresh first.'
  if (o.sending) return 'Sending the deploy: the commit goes to GitHub, then iii cloud starts it. It can take a minute.'
  // A deploy-fix agent locks only a check of the failed deployment's own commit; its fix's check deploys as any other.
  const fixed = fixedDeploy(s, envId)
  if (fixed && s.check?.commit === fixed.commit.sha) {
    // Said by what the agent is really doing: only a working one is "fixing"; the rest say what moves it on.
    const st = s.agent?.state
    return st === 'waiting'
      ? `Your agent's fix of a failed deployment waits${waitsFor(s.agent as AgentRun)}. Tell it in its chat, or check again; its fix goes through the check first.`
      : st === 'stalled'
        ? "Your agent's fix of a failed deployment stopped making progress. Open its chat, or stop it; its fix goes through the check first."
        : st === 'waiting_for_you'
          ? 'Your agent asks about the fix of a failed deployment. Answer it in its chat; its fix goes through the check first.'
          : 'Your agent is fixing a failed deployment. Its fix goes through the check first.'
  }
  const other = s.deploys.find(
    (d) => d.environment_id === envId && d.id !== o.exceptId && d.outcome === 'running' && !heldElsewhere(d),
  )
  if (other && needsAction(other)) return `Deployment #${other.number} waits for you: confirm or cancel it first.`
  return other ? `Deployment #${other.number} is still going.` : null
}

/**
 * A deployment iii cloud holds for confirmation that is not this page's: the worker's own markers on the record
 * (a `check_id`, or the flag it sets when it approved or created it) say it started it. A matching commit proves
 * nothing: a push by hand of the checked commit was planned before this check and may differ from its plan, so it
 * is not ours to confirm here. A held one without the markers is "elsewhere": it locks nothing, and deploying from
 * the check replaces it. A held one that is ours is confirmed on its own screen.
 */
export const heldElsewhere = (d: Deploy) =>
  needsAction(d) && !(d.check_id || d.approved_by_worker || d.from_console === false)

/** `check` for this screen: it runs the local run and keeps to a picked compose file (the worker decides on `push`). */
export function checkPayload(s: Status, manifest = appFile(s).path): CheckRequest {
  // Always named: a check with none stays on the newest check's file, so going back to the environment's own is an ask too.
  // `from_page`: the person asked for it here (the worker wakes a waiting agent only for such a check).
  return { run: true, from_page: true, manifest }
}

/**
 * `check` again: the compose file the person picked with a change while its check is not there yet (none, or the
 * shown one is of the replaced source: the worker says so by `check_stale`), else the shown check's own. The hub drops
 * the pick once a check call is answered, so a retry after a refusal still has it and later checks do not.
 */
export function retryPayload(host: Host, s: Status): CheckRequest {
  const envId = s.project?.environment?.id ?? ''
  const c = s.check?.environment_id === envId ? s.check : null
  const picked = !c || s.check_stale ? hubOf(host).pickedManifest(envId) : null
  return checkPayload(s, picked ?? undefined)
}

function MarkIcon({ mark, label }: { mark: Mark; label?: string }) {
  const [Icon, word] = MARKS[mark]
  return (
    <Icon
      className={mark === 'work' ? 'iii-cloud-mark iii-ui-spin' : 'iii-cloud-mark'}
      data-mark={mark}
      role="img"
      aria-label={label ?? word}
    />
  )
}

/* ── Where the page is: the header ─────────────────────────────────── */

/** The title (the next thing to do), what goes, and the one primary action: on the right, or in a bar on a phone. */
export function ScreenHead({
  title,
  chip,
  sub,
  action,
  note,
  narrow,
}: {
  title: string
  chip?: ReactNode
  sub?: ReactNode
  action?: ReactNode
  note?: ReactNode
  narrow: boolean
}) {
  return (
    <StepHeader
      title={title}
      chip={chip ? <span aria-live="polite">{chip}</span> : null}
      sub={sub}
      forward={narrow ? null : action}
      reason={narrow ? null : note}
    />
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

/** The one polite live region of the check, mounted for the whole check: its outcome and the hand-off are said here. */
function Announcer() {
  return <LiveRegion announcement={useAnnouncement()} />
}

/** Said once where the agent's buttons are greyed: this console has no chat to start the agent in. */
export function NoChatNote() {
  return (
    <p className="iii-cloud-cs-sub iii-cloud-cs-nochat">
      This console has no agent chat, so the buttons that start your agent are off. Fix this in your files and check
      again, or tell your agent yourself in its own tool.
    </p>
  )
}

/** A link to GitHub, as the canvas draws it: text, underlined, no button. */
export function TextLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a className="iii-cloud-link iii-cloud-small" href={href} target="_blank" rel="noreferrer">
      {children}
      <span className="iii-cloud-cs-sr"> (opens in a new tab)</span>
    </a>
  )
}

/** "3 commits dev doesn't have, 1 by your agent": the check's commits, and whose they are. */
function commitsWords(s: Status, c: Check | null, env: string): { text: string; agent: number } {
  const p = s.project
  const list = c?.commits?.length ? c.commits : p?.checkout.not_served
  const commits = list?.length ?? 0
  if (!c)
    return {
      text: commits
        ? `${plural(commits, 'commit')} ${env} doesn't have`
        : p?.checkout.not_served == null
          ? // Unknown is not "never": only an environment with no ready deployment was never deployed.
            s.deploys.some((d) => d.environment_id === p?.environment?.id && d.outcome === 'ready')
            ? `what ${env} serves isn't known here yet`
            : `${env} was never deployed`
          : `nothing ${env} doesn't have`,
      agent: 0,
    }
  // Whose commits (newest first): the agent's down to `from_head`, the checkout's from it. No `from_head`: all the agent's.
  const all = c.commits ?? []
  const from = p?.workspace?.from_head
  const at = from ? all.findIndex((x) => x.sha === from) : -1
  const agent = !from ? all.length : at >= 0 ? at : from === c.base ? all.length : null
  const text = c.commits
    ? all.length
      ? `${plural(all.length, 'commit')} ${env} doesn't have`
      : `nothing ${env} doesn't have`
    : `commit ${sha7(c.commit)}`
  return { text, agent: agent ?? 0 }
}

/** What goes: "billing: 2 commits dev doesn't have, 1 by your agent" (the commits link to GitHub). */
function CodeWords({ s, c, env, replaced }: { s: Status; c: Check | null; env: string; replaced?: boolean }) {
  const words = replaced ? null : commitsWords(s, c, env)
  const whose = words?.agent ? `${words.agent} by your agent` : null
  const linked = !replaced && !!c && !!s.project?.repository
  return (
    <>
      {sourceLabel(s, env)}:{' '}
      {words ? (
        <>
          {linked && c?.commits?.length ? (
            <TextLink href={github(s, c.base ? `compare/${c.base}...${c.commit}` : `commit/${c.commit}`)}>
              {words.text}
            </TextLink>
          ) : (
            words.text
          )}
          {whose ? `, ${whose}` : `, to ${env}`}
        </>
      ) : (
        `to ${env}`
      )}
    </>
  )
}

/** The compose file in Mono (a link to GitHub when the check is of a repository), and "looks like a test file". */
function FileWords({ s, c, replaced, file }: { s: Status; c: Check | null; replaced?: boolean; file?: string }) {
  const path = file ?? appFile(s).path
  const linked = !replaced && !!c && !!s.project?.repository
  return (
    <>
      {linked && c ? (
        <TextLink href={github(s, `blob/${c.commit}/${path}`)}>
          <Mono>{path}</Mono>
        </TextLink>
      ) : (
        <Mono>{path}</Mono>
      )}
      {looksLikeTest(path) ? ' · looks like a test file' : null}
    </>
  )
}

/** The line under every title: what goes (the commits link to GitHub), the compose file (a link too), and "Change". */
export function GoesSub({
  s,
  c,
  env,
  onChange,
  replaced,
  file,
}: {
  s: Status
  c: Check | null
  env: string
  onChange?: (trigger: HTMLElement) => void
  /** The shown check is of a source the person replaced: no old commit count, and the file that was picked. */
  replaced?: boolean
  file?: string
}) {
  return (
    <p className="iii-cloud-cs-sub">
      <CodeWords s={s} c={c} env={env} replaced={replaced} />
      {' · '}
      <FileWords s={s} c={c} replaced={replaced} file={file} />
      {onChange ? (
        <>
          {' · '}
          <button
            type="button"
            className="iii-cloud-linkbtn iii-cloud-small"
            onClick={(e) => onChange(e.currentTarget)}
          >
            Change
          </button>
        </>
      ) : null}
    </p>
  )
}

/** Under the header of a check: Code, Compose file (with Change) and Checked, three cells. */
function Facts({
  s,
  c,
  env,
  onChange,
  checked,
}: {
  s: Status
  c: Check
  env: string
  onChange?: (trigger: HTMLElement) => void
  checked: ReactNode
}) {
  return (
    <dl className="iii-cloud-cs-facts">
      <div className="iii-cloud-cs-fact">
        <dt>Code</dt>
        <dd>
          <CodeWords s={s} c={c} env={env} />
        </dd>
      </div>
      <div className="iii-cloud-cs-fact" data-with-act="">
        <div>
          <dt>Compose file</dt>
          <dd>
            <FileWords s={s} c={c} />
          </dd>
        </div>
        {onChange ? (
          <Button size="sm" variant="secondary" onClick={(e) => onChange(e.currentTarget)}>
            Change
          </Button>
        ) : null}
      </div>
      <div className="iii-cloud-cs-fact">
        <dt>Checked</dt>
        <dd>{checked}</dd>
      </div>
    </dl>
  )
}

/* ── Calls the screen makes and what a refused one says ────────────── */

/** The codes a check start answers when a merge stands in the way: the agent resolves it in its copy. */
export const MERGE_CODES = new Set(['MERGE_CONFLICT', 'MERGE_IN_PROGRESS'])

/** `MERGE_CONFLICT` (bring the commits in) or `MERGE_IN_PROGRESS` (finish the open merge), with the hand-off. */
export function MergeConflict({ host, status, error }: { host: Host; status: Status; error: WorkerError }) {
  const launching = useLaunch()?.kind === 'launching'
  const open = error.code === 'MERGE_IN_PROGRESS'
  const files = conflictFiles(error.message)
  const ask = () =>
    void handOff(
      host,
      status,
      'ready',
      undefined,
      undefined,
      open
        ? 'Finish the merge in the worktree (commit it), then check again.'
        : `Merge ${status.project?.checkout.branch ?? 'your branch'} into the worktree and resolve the conflicts${files.length ? ` in ${files.join(', ')}` : ''}, then check again.`,
    )
  return (
    <>
      <ErrorPanel
        error={error}
        variant="warn"
        action={
          <Button
            size="sm"
            variant="secondary"
            disabled={!status.check || !host.chat?.compose || launching}
            onClick={ask}
          >
            {open ? 'Ask your agent to finish the merge' : 'Ask your agent to bring your commits in'}
          </Button>
        }
      />
      {host.chat?.compose ? null : <NoChatNote />}
    </>
  )
}

/** `RUN_BUSY`: a local run is going in this copy. Stop it (the worker finds it), then check again. */
function RunBusy({
  host,
  error,
  checkAgain,
  checking,
}: {
  host: Host
  error: WorkerError
  checkAgain: () => void
  checking: boolean
}) {
  const stop = useActions(host)
  const [stopped, setStopped] = useState(false)
  return (
    <ErrorPanel
      error={error}
      variant="warn"
      action={
        <span className="iii-cloud-row">
          <Button
            size="sm"
            variant="secondary"
            disabled={stopped || stop.busy === 'cancel'}
            onClick={() =>
              void stop.call('cancel', 'iii-cloud::check::cancel', {}).then((out) => out !== null && setStopped(true))
            }
          >
            Stop the local run
          </Button>
          <Button size="sm" variant="secondary" disabled={checking} onClick={checkAgain}>
            Check again
          </Button>
        </span>
      }
    />
  )
}

/** What a call refused, and the way on. */
export function ActionError({
  host,
  status,
  error,
  checkAgain,
  go,
}: {
  host: Host
  status: Status
  error: WorkerError
  checkAgain: () => void
  go: (r: Route) => void
}) {
  const checking = useChecking(host, status.project?.environment?.id)
  if (MERGE_CODES.has(error.code)) return <MergeConflict host={host} status={status} error={error} />
  if (error.code === 'RUN_BUSY')
    return <RunBusy host={host} error={error} checkAgain={checkAgain} checking={checking} />
  if (CHECK_AGAIN.has(error.code)) {
    return (
      <ErrorPanel
        error={error}
        variant="warn"
        action={
          <Button size="sm" variant="secondary" disabled={checking} onClick={checkAgain}>
            Check again
          </Button>
        }
      />
    )
  }
  if (error.code === 'PUSH_STILL_RUNNING' || error.code === 'PUSH_UNKNOWN') {
    // PUSH_UNKNOWN is worded in model.ts (its message ends with git's own words, never shown); the
    // page keeps only the file switch it names. PUSH_STILL_RUNNING is the worker's own sentence.
    const stays = error.message.match(/\s(\S+ stays on \S+?)\.?$/)?.[1]
    return (
      <Notice
        variant="warn"
        headline={plainMessage(error)}
        detail={stays ? `${stays}.` : plainDetail(error)}
        action={
          <Button
            size="sm"
            variant="secondary"
            onClick={() => go({ at: 'env', env: status.project?.environment?.id ?? '' })}
          >
            See Deployments
          </Button>
        }
      />
    )
  }
  return <ErrorPanel error={error} />
}

/**
 * The deploy's confirmation: what this deploy does (`facts`), and, for production and for a deploy whose check did
 * not pass here (`typed`), the environment's name typed, so those are never one stray click.
 * It stays open, its confirm disabled, until the write's promise settles: a second click sends nothing.
 */
export function TypedConfirm({
  open,
  onOpenChange,
  name,
  title,
  description,
  confirmLabel,
  onConfirm,
  locked,
  facts,
  typed: mustType = true,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  name: string
  title: string
  description: string
  confirmLabel: string
  onConfirm: () => Promise<void>
  /** Why it can't be confirmed now (a lock that appeared while the dialog is open); null: it can. */
  locked?: string | null
  /** What this deploy does: a list of rows, between the description and the typed name. */
  facts?: ReactNode
  /** The name has to be typed (production, an unchecked deploy). */
  typed?: boolean
}) {
  const [typed, setTyped] = useState('')
  const [busy, setBusy] = useState(false)
  const close = (next: boolean) => {
    if (busy) return
    setTyped('')
    onOpenChange(next)
  }
  const confirm = async () => {
    setBusy(true)
    try {
      await onConfirm()
    } finally {
      setBusy(false)
      setTyped('')
      onOpenChange(false)
    }
  }
  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{description}</DialogDescription>
        {facts}
        {mustType ? (
          <div className="iii-cloud-cs-typed">
            <span>
              Type <Mono>{name}</Mono> to confirm
            </span>
            <Input
              aria-label={`Type ${name} to confirm`}
              value={typed}
              onChange={setTyped}
              autoComplete="off"
              spellCheck={false}
            />
          </div>
        ) : null}
        <div className="iii-cloud-cs-dialogfoot">
          <DialogClose asChild>
            <Button variant="secondary" disabled={busy}>
              Cancel
            </Button>
          </DialogClose>
          {locked ? (
            <span className="iii-cloud-cs-sub" role="status">
              {locked}
            </span>
          ) : null}
          <Button
            variant="primary"
            disabled={busy || !!locked || (mustType && typed.trim() !== name)}
            onClick={() => void confirm()}
          >
            {busy ? (
              <>
                <Spinner />
                {confirmLabel}
              </>
            ) : (
              confirmLabel
            )}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

/* ── The check's two lines, and what each opens ───────────────────── */

/** "iii cloud's plan": a row per cloud problem; once the plan is clean, what it runs and the console settings. */
function planRows(s: Status, c: Check): { rows: Row[]; foot?: string } {
  const plan = c.plan
  if (cloudPending(c)) {
    return {
      // An unreadable plan is said once, in its line's foot.
      rows: [
        {
          key: 'pending',
          mark: 'wait',
          label: plan.status === 'unavailable' ? 'The reason is below.' : (cloudPendingNote(s) ?? ''),
          state: '',
        },
      ],
    }
  }
  const rows: Row[] = openProblems(s)
    .filter((p) => p.source === 'cloud_plan')
    .map((p) => ({
      key: p.id,
      // Only a blocking problem is a mark that needs someone; a warning is a note, said so in its own row.
      mark: p.severity === 'block' ? 'bad' : 'note',
      label: problemTitle(p),
      state: p.severity !== 'block' ? 'warning' : p.owner === 'person' ? 'needs you' : 'needs your agent',
    }))
  if (plan.status === 'clean') {
    const sum = plan.summary
    const n = plan.confirmations.overrides.length
    rows.push(
      {
        key: 'summary',
        mark: 'ok',
        label: sum ? 'What the plan runs' : `iii cloud's plan accepts ${sha7(c.commit)}`,
        state: sum ? `${plural(sum.workers, 'worker')} in ${plural(sum.groups.length, 'group')}` : 'clean',
      },
      {
        key: 'overrides',
        mark: n ? 'bad' : 'ok',
        label: n
          ? `${n === 1 ? 'A console setting differs' : `${n} console settings differ`} from your compose file`
          : 'Console settings match your compose file',
        state: n ? 'needs you' : 'none differ',
      },
    )
  }
  return { rows, foot: plan.at_least ? AT_LEAST : undefined }
}

/** "Local run": the run's stages, live through the run events. */
function runRows(s: Status, r: Run): Row[] {
  const postgres = !!postgresNote(s)
  return r.stages.map((st) => {
    const t = stageText(r, st, postgres)
    // A route or a health path is code; any other stage's failure is a sentence, under the stage in plain type.
    const path = st.name === 'routes' || st.name === 'healthcheck'
    return {
      key: st.name,
      mark: st.status === 'passed' ? 'ok' : st.status === 'failed' ? 'bad' : st.status === 'running' ? 'work' : 'wait',
      label: (
        <>
          {t.label}
          {t.mono && path ? <Mono>{t.mono}</Mono> : null}
        </>
      ),
      state: st.status === 'pending' ? 'waiting' : st.status === 'running' ? 'running' : stageTime(r, st),
      detail: t.note ?? (path ? null : t.mono),
    }
  })
}

/** The run's whole log on this machine: one quiet line, selectable, with a copy button. */
function LogPath({ path }: { path?: string | null }) {
  const copy = useCopyFlash(path ?? '', 5000)
  if (!path) return null
  return (
    <p className="iii-cloud-cs-foot iii-cloud-cs-logpath">
      The whole log: <Mono>{path}</Mono>{' '}
      <button type="button" className="iii-cloud-linkbtn iii-cloud-small" onClick={copy.copy}>
        {copy.state === 'copied' ? 'Copied' : 'Copy'}
      </button>
      {copy.state === 'failed' ? <span role="alert"> Could not copy: select the text.</span> : null}
    </p>
  )
}

/** A sentence whose `backtick spans` are machine words: each in Mono. */
function Ticks({ text }: { text: string }) {
  const parts = text.split(/(`[^`]+`)/)
  return (
    <>
      {parts.map((x, i) =>
        x.length > 2 && x.startsWith('`') && x.endsWith('`') ? (
          <Mono key={i}>{x.slice(1, -1)}</Mono>
        ) : (
          <span key={i}>{x}</span>
        ),
      )}
    </>
  )
}

/** A command to run: on its own line, with its Copy button. */
function CopyRow({ command }: { command: string }) {
  const copy = useCopyFlash(command, 5000)
  return (
    <div className="iii-cloud-cs-cmd">
      <Mono>{command}</Mono>
      <Button size="sm" variant="secondary" aria-label={`Copy ${command}`} onClick={copy.copy}>
        {copy.state === 'copied' ? 'Copied' : 'Copy'}
      </Button>
      {copy.state === 'failed' ? <span role="alert"> Could not copy: select the text.</span> : null}
    </div>
  )
}

/** The check's `fix` is written for an agent: "In the worktree, ..." makes no sense to the person. */
const forPerson = (fix: string) => fix.replace(/^in the worktree,\s*(\S)/i, (_, ch: string) => ch.toUpperCase())

/** "How to fix it": a tablist, With your agent or Yourself (one choice for every row). */
function FixTabs({
  tab,
  setTab,
  agent,
  self,
}: {
  tab: 'agent' | 'self'
  setTab: (t: 'agent' | 'self') => void
  agent: ReactNode
  /** Null: only the agent can fix it, no tabs. */
  self: ReactNode | null
}) {
  const tabs = [
    ['agent', 'With your agent'],
    ['self', 'Yourself'],
  ] as const
  return (
    <div className="iii-cloud-cs-fix">
      <div className="iii-cloud-cs-fixhead">
        <h4 id="iii-cloud-cs-fix-h">How to fix it</h4>
        {self == null ? null : (
          <div role="tablist" aria-labelledby="iii-cloud-cs-fix-h" className="iii-cloud-cs-tabs">
            {tabs.map(([id, label]) => (
              <button
                key={id}
                type="button"
                role="tab"
                id={`iii-cloud-cs-tab-${id}`}
                aria-selected={tab === id}
                aria-controls="iii-cloud-cs-tabpanel"
                tabIndex={tab === id ? 0 : -1}
                onClick={() => setTab(id)}
                onKeyDown={(e) => {
                  if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
                  const next = id === 'agent' ? 'self' : 'agent'
                  setTab(next)
                  document.getElementById(`iii-cloud-cs-tab-${next}`)?.focus()
                }}
              >
                {label}
              </button>
            ))}
          </div>
        )}
      </div>
      {self == null ? (
        agent
      ) : (
        <div role="tabpanel" id="iii-cloud-cs-tabpanel" aria-labelledby={`iii-cloud-cs-tab-${tab}`}>
          {tab === 'agent' ? agent : self}
        </div>
      )}
    </div>
  )
}

function Rows({ rows }: { rows: Row[] }) {
  return (
    <ul className="iii-cloud-cs-rows">
      {rows.map((r) => (
        <li key={r.key} className="iii-cloud-cs-row" data-mark={r.mark}>
          <MarkIcon mark={r.mark} label={r.aria} />
          <span className="iii-cloud-cs-label">{r.label}</span>
          <span className="iii-cloud-cs-state">{r.state}</span>
          {r.detail ? <span className="iii-cloud-cs-detail">{r.detail}</span> : null}
        </li>
      ))}
    </ul>
  )
}

/** One of the check's two lines: a button that opens its body in place (a line with no body is plain). */
export type CheckLine = {
  key: string
  name: string
  mark: Mark
  sub: string
  state: string
  body: ReactNode
  /** It opens by itself: the check's own trouble (its foot says what to do), or a run in progress. */
  opens: boolean
  foot: ReactNode
}

/** Lines one under the other (the check's, a failed deployment's steps), each opening in place, its trouble under it. */
export function LineList({
  lines,
  opened,
  setOpened,
  busy,
}: {
  lines: CheckLine[]
  opened: Record<string, boolean>
  setOpened: (f: (o: Record<string, boolean>) => Record<string, boolean>) => void
  /** The lines are still being read: assistive tech waits for them. */
  busy?: boolean
}) {
  return (
    <div className="iii-cloud-cs-lines" aria-busy={busy || undefined}>
      {lines.map((l) => (
        <div key={l.key} className="iii-cloud-cs-lineblock">
          <LineButton
            line={l}
            open={opened[l.key] ?? l.opens}
            onToggle={() => setOpened((o) => ({ ...o, [l.key]: !(o[l.key] ?? l.opens) }))}
          />
          {l.body && (opened[l.key] ?? l.opens) ? (
            <section id={`iii-cloud-cs-body-${l.key}`} className="iii-cloud-cs-lbody" aria-label={`${l.name}, open`}>
              {l.body}
            </section>
          ) : null}
          {l.foot}
        </div>
      ))}
    </div>
  )
}

function LineButton({ line, open, onToggle }: { line: CheckLine; open: boolean; onToggle: () => void }) {
  const inner = (
    <>
      <MarkIcon mark={line.mark} label={line.mark === 'bad' ? 'problem' : undefined} />
      <span className="iii-cloud-cs-lname">
        <span>{line.name}</span>
        <span className="iii-cloud-cs-lsub">{line.sub}</span>
      </span>
      <span className="iii-cloud-cs-state">{line.state}</span>
    </>
  )
  return line.body ? (
    <button
      type="button"
      className="iii-cloud-cs-cline"
      aria-expanded={open}
      aria-controls={`iii-cloud-cs-body-${line.key}`}
      onClick={onToggle}
    >
      {inner}
      <ChevronDown className="iii-cloud-cs-chev" aria-hidden />
    </button>
  ) : (
    <div className="iii-cloud-cs-cline">{inner}</div>
  )
}

/* ── You ───────────────────────────────────────────────────────────── */

type Override = Check['plan']['confirmations']['overrides'][number]

/** A console setting that differs from the compose file: the two ways on, side by side, each with its effect. */
function DecisionRow({
  o,
  file,
  canAsk,
  pick,
}: {
  o: Override
  file: string
  canAsk: boolean
  pick: (choice: 'file' | 'console') => void
}) {
  const opens = opensToPublic(o)
  // Making a service public is the one choice that deserves a second look: the console's value is the safe one.
  const best = opens ? 'console' : 'file'
  return (
    <>
      <span className="iii-cloud-cs-detail">
        The console says <Mono>{settingWords(o.setting, o.console)}</Mono>. Your compose file says{' '}
        <Mono>{settingWords(o.setting, o.file)}</Mono>. Pick the one this deploy runs.
      </span>
      <span className="iii-cloud-cs-opts">
        <button
          type="button"
          className="iii-cloud-cs-opt"
          data-best={best === 'file' ? '' : undefined}
          onClick={() => pick('file')}
        >
          <b>Use my compose file</b>
          <span>
            {best === 'file' ? 'Recommended. ' : ''}
            {`The console's value is removed, and ${file} decides from now on.${opens ? ' It makes the service public.' : ''}`}
          </span>
        </button>
        <button
          type="button"
          className="iii-cloud-cs-opt"
          data-best={best === 'console' ? '' : undefined}
          disabled={!canAsk}
          onClick={() => pick('console')}
        >
          <b>Keep the console's value</b>
          <span>
            {best === 'console' ? 'Recommended. ' : ''}
            {`Your agent changes ${file} to match the console, then the check runs again.`}
          </span>
        </button>
      </span>
    </>
  )
}

/** Where a group of the person's problems are, one place each (never a bare path the words already say). */
function placesOf(items: Item[]): string[] {
  return [
    ...new Set(
      items.flatMap((x) => {
        const l =
          x.line == null && !x.target && x.file && x.detail?.includes(x.file)
            ? null
            : location(x.file, x.line, x.target)
        return l ? [l] : []
      }),
    ),
  ]
}

/* ── The problems: what the check found, one row each, and the one in evidence ──────────── */

type Line = { key: string; title: ReactNode; detail: string | null; id: string | null; item?: Item }

/** Where a row of "What the check found" belongs, and whether it locks Deploy. */
type Found = {
  id: string
  group: 'lock' | 'nolock' | 'note'
  stage: 'plan' | 'run' | null
  mark: Mark
  title: string
  /** Where and who: "iii cloud's plan · your agent". */
  where: string
  /** The tag of the detail: "Locks Deploy · iii cloud's plan". */
  tag: string
  kind: 'need' | 'decide' | 'taken' | 'line' | 'run' | 'warn'
  /** The plain words under the title. */
  explain: string | null
  item?: Item
  line?: Line
  places?: string[]
  /** What only this kind has: a decision's two choices, a warning's own actions. */
  extra?: ReactNode
}

/** A check line's opens, in words with its way on: the foot of its card. */
function LineFoot({ stop, deployLocked, note }: { stop: Stop; deployLocked: boolean; note?: string }) {
  if (!stop.detail && !stop.acts.length) return null
  return (
    <div className="iii-cloud-cs-lfoot" role="status" data-for={stop.key}>
      <p>
        {stop.detail}
        {note ? ` ${note}` : ''}
      </p>
      <Acts acts={stop.acts} deployLocked={deployLocked} />
    </div>
  )
}

/** The buttons of a notice or of a check line's foot. A deploying one obeys the deploy lock. */
function Acts({ acts, deployLocked }: { acts: Act[]; deployLocked: boolean }) {
  return (
    <span className="iii-cloud-cs-acts">
      {acts.map((act) =>
        act.href ? (
          <Button key={act.label} asChild size="sm" variant="secondary">
            <a href={act.href} target="_blank" rel="noreferrer">
              {act.label}
              <span className="iii-cloud-cs-sr"> (opens in a new tab)</span>
            </a>
          </Button>
        ) : (
          <Button
            key={act.label}
            size="sm"
            variant="secondary"
            disabled={act.disabled || (act.deploys && deployLocked)}
            onClick={act.onClick}
          >
            {act.label}
          </Button>
        ),
      )}
    </span>
  )
}

/* ── The confirmation: what this deploy does ───────────────────────── */

/**
 * The rows of the deploy's confirmation: what was not checked here, the commits, what it creates (a database, new
 * secrets), the release command, whose fixes land where, and what serves until it is live. Read from the check and
 * iii cloud's list of deployments (only while the dialog is open).
 */
function DeployFacts({
  host,
  s,
  c,
  unchecked,
}: {
  host: Host
  s: Status
  c: Check
  /** Why the local checks did not pass (the deploy goes on without them); null: they did. */
  unchecked: string | null
}) {
  const p = s.project
  const env = p?.environment
  const feed = useDeployments(host, s, env?.id ?? '')
  if (!p || !env) return null
  const assisted = !env.production
  const way = wayOf(s, env)
  const target = way.way === 'assisted' && way.own ? way.own : env.branch
  const pr = assisted ? null : usablePr(s)
  const { resources } = c.plan.confirmations
  const role = roleOf(s)
  // Named by iii cloud's list (a rollback in the console moves it); until the list is read, none is named.
  const serving = servingNamed(s, env.id, feed.data?.deployments)
  const past = lastWentLive(feed.data?.deployments, null)
  const totals = past.map((x) => x.total).sort((x, y) => x - y)
  const typical = totals.length ? totals[Math.floor(totals.length / 2)] : typicalDeployMs(s, env.id)
  const range = totalsRange(past) ?? recentDeployRange(s, env.id)
  const branch = p.workspace?.source ?? p.checkout.branch
  const words = commitsWords(s, c, env.name)
  const release = c.run?.stages.find((x) => x.name === 'release' && x.status === 'passed' && x.detail)
  const since = [...(s.checks ?? [])]
    .reverse()
    .find((x) => x.environment_id === env.id && x.ready && x.id !== c.id)?.checked_at
  const saved = s.secrets.filter(
    (r) =>
      r.environment_id === env.id &&
      r.state === 'set' &&
      !!r.resolved_at &&
      (!since || Date.parse(r.resolved_at) >= Date.parse(since)),
  )
  // The agent's commits on top of the person's (newest first): the fixes the deploy brings along.
  const fixes = words.agent && branch ? `your agent's ${plural(words.agent, 'fix', 'fixes')}` : null
  return (
    <div className="iii-cloud-cs-does">
      <div className="iii-cloud-cs-does-head">What this deploy does</div>
      <ul>
        {unchecked ? (
          <li className="iii-cloud-cs-does-warn">
            <Dot tone="warn" />
            <span>
              <b>Not checked here:</b> {unchecked}. iii cloud runs its own checks;{' '}
              {serving ? `${env.name} keeps serving #${serving.number}` : 'what is live keeps serving'} if they fail.
            </span>
          </li>
        ) : null}
        <li>
          {c.commits ? (
            <>
              {words.text.replace(/^./, (ch) => ch.toUpperCase())}
              {words.agent ? `, ${words.agent} by your agent` : ''}
            </>
          ) : (
            `Commit ${sha7(c.commit)}`
          )}{' '}
          <TextLink href={github(s, c.base ? `compare/${c.base}...${c.commit}` : `commit/${c.commit}`)}>
            See changes
          </TextLink>
        </li>
        {resources.map((r) => (
          <li key={`${r.kind}:${r.alias}`}>
            Creates a shared {RESOURCE_KIND[r.kind] ?? r.kind} for <Mono>{r.binding ?? r.alias}</Mono>
          </li>
        ))}
        {resources.length && env.production ? (
          <li>{`Approving resources in ${env.name} takes Owner or Admin. You are ${role ?? 'a member'}.`}</li>
        ) : null}
        {saved.length ? (
          <li>
            {plural(saved.length, 'new secret')}, saved by you at {clock(saved[0].resolved_at as string)}:{' '}
            <Mono>{saved.map((r) => r.name).join(', ')}</Mono>
          </li>
        ) : null}
        {release ? (
          <li>
            Runs <Mono>{release.detail}</Mono> before the new version starts
          </li>
        ) : null}
        {fixes && branch ? (
          <li>
            {assisted
              ? `After the deploy, ${target} has ${fixes}, and ${branch} is not changed`
              : `When the pull request is merged, ${env.branch} gets ${fixes}`}
          </li>
        ) : null}
        {way.way === 'assisted' && way.own ? (
          <li>
            {`${env.name} moves from ${env.branch} to its own branch, ${way.own}. ${env.branch} is not pushed.${serving ? ` After this deploy, a merge into ${env.branch} no longer deploys ${env.name}.` : ''}`}
          </li>
        ) : null}
        {env.production && s.pr_error ? <li>{`The pull request can't be read: ${plainMessage(s.pr_error)}`}</li> : null}
        {pr && pr.state !== 'MERGED' && !pr.main_moved ? <li>{`${pr.base} has not moved since the check.`}</li> : null}
        {env.production && role && !/^(owner|admin)$/i.test(role) ? (
          <li>{`Deploying to ${env.name} takes Owner or Admin. You are ${role}. iii cloud decides; if it refuses, its answer shows here.`}</li>
        ) : null}
        <li className="iii-cloud-cs-does-foot">
          {[
            serving
              ? sameCommit(serving.sha, c.commit)
                ? `${env.name} already serves ${sha7(c.commit)} (#${serving.number}): this deploys the same commit again.`
                : `${env.name} serves #${serving.number} until the new deployment is live.`
              : feed.data
                ? listMayHideServing(feed.data)
                  ? `${env.name} serves a deployment iii cloud's list does not show; its console names it.`
                  : `Nothing is live on ${env.name} yet.`
                : null,
            typical
              ? `It takes about ${minutesLabel(typical)}${range ? `; the last deploys took ${range}` : ''}.`
              : null,
            "Only you can confirm this; your agent can't.",
          ]
            .filter(Boolean)
            .join(' ')}
        </li>
      </ul>
    </div>
  )
}

/* ── The screen ────────────────────────────────────────────────────── */

export function CheckStage(props: CheckStageProps) {
  const { host, status: s, go, narrow, panel, onChange } = props
  const now = useNow(1000)
  const { error, busy, call, setError } = useActions(host)
  const folder = useFolderNote(s.check?.id) ? FOLDER_NOTE : undefined
  const launch = useLaunch()
  // When this page saw the run end (a run that outlives the check call has no call end to count from).
  const seenRun = useRef<{ id: string; running: boolean; endedAt: number } | null>(null)
  const launching = launch?.kind === 'launching'
  const [confirming, setConfirming] = useState(false)
  // The check the production name dialog was opened for: it deploys that one, only while it is still the ready one.
  const [confirmFor, setConfirmFor] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)
  // What the detail pane shows: a row of "What the check found" (`row:<id>`) or a stage (`stage:<id>`); null: the
  // default. A new check or run goes back to the default.
  const [picked, setPicked] = useState<string | null>(null)
  // How to fix it: with the agent or yourself, remembered across rows.
  const [fixTab, setFixTab] = useState<'agent' | 'self'>('agent')
  // The check this page saw running: when it ends not ready, the agent may start (once).
  const watch = useRef<{ base: string | null } | null>(null)

  const c = s.check
  const run = c?.run ?? null
  const envId = c?.environment_id ?? s.project?.environment?.id ?? ''
  const hubChecking = useChecking(host, envId)
  const running = hubChecking || run?.status === 'running'
  // While a check is in flight and nothing of it has arrived, the shown check is the previous one.
  const fresh = !hubChecking || run?.status === 'running'
  const auto = s.auto_fix ?? false
  const p = s.project
  const envRow = p?.environments.find((e) => e.id === envId)
  const env = envRow?.name ?? p?.environment?.name ?? 'the environment'
  const source = sourceLabel(s, env)

  // The agent starts by itself when the check this page saw running ends with agent-owned problems, if auto_fix is
  // on, and unless the person stopped it since (until they check again or ask).
  // ponytail: only while the page is open.
  useEffect(() => {
    if (running) {
      watch.current ??= { base: fresh ? null : (c?.id ?? null) }
      return
    }
    const w = watch.current
    if (!w || !c || c.id === w.base) return
    watch.current = null
    // Not for the check of the source the person replaced: its problems are of what they left.
    if (s.check_stale) return
    // A check whose plan could not be read is partial: the agent starts on the next one that has a plan.
    if (c.plan.status === 'unavailable') return
    if (!auto || c.ready || c.handoff_id || agentOn(s) || askedAt(c.id) || hubOf(host).stopped(envId)) return
    if (openProblems(s).some((x) => x.owner === 'agent'))
      void handOff(host, s, 'ready', undefined, undefined, undefined, { auto: true })
  })

  // A refusal of the last `check` call is the hub's (it outlives the card that asked): this screen keeps no second
  // copy. Its own errors are those of the other calls (deploy, save, choose), and go when another check arrives.
  const refused = useCheckError(host, envId)
  const stale = useLocked(host, s)
  const checkId = c?.id
  useEffect(() => {
    if (checkId) setError(null)
  }, [checkId, setError])
  // A new check (or run) goes back to the default selection.
  const runId = run?.id
  useEffect(() => {
    if (checkId || runId) setPicked(null)
  }, [checkId, runId])
  const shownError =
    error && !(refused && error.code === refused.code && error.message === refused.message) ? error : null

  const checkAgain = () => void call('check', 'iii-cloud::check', retryPayload(host, s))
  // A reused local run did not run now: the person may ask for a real one.
  const runItAgain = () => void call('check', 'iii-cloud::check', { ...retryPayload(host, s), run: true, force: true })
  const ask = () => void handOff(host, s, 'ready')
  const canAsk = !!host.chat?.compose && !launching

  // Only a merged pull request asks which deployment is serving (its "merged and live").
  const feed = useDeployments(host, s, usablePr(s)?.state === 'MERGED' ? envId : null)
  const serving = servingOf(s, envId, feed.data?.deployments)
  const values = useValues(host, s, c ? { manifest: c.manifest || null } : null)
  // The review editor over these names (the values card's "Set values"); null: closed.
  const [editing, setEditing] = useState<string[] | null>(null)

  // The outcome, said once when the check ends: passed, or where it stopped (the page's one live region).
  // The check and the run on screen when it started running, and whether that run was already going. A real run
  // ends on the same check and run (the worker updates them in place), so a run seen running ends loudly; only a
  // refused "Check again" (same ids, the shown run was not running) says nothing, for nothing ran.
  const wasRunning = useRef<{ check?: string; run?: string; going: boolean } | null>(null)
  useEffect(() => {
    if (running) {
      wasRunning.current ??= { check: c?.id, run: run?.id, going: run?.status === 'running' }
      return
    }
    const began = wasRunning.current
    if (!began || !c) return
    wasRunning.current = null
    if (!began.going && began.check === c.id && began.run === run?.id) return
    const e = run?.status === 'failed' ? run.error : null
    announce(
      c.ready
        ? `${sha7(c.commit)} passed.`
        : e?.code === 'RUN_CANCELLED'
          ? 'You stopped the local run.'
          : e
            ? `The check stopped at ${stageLabel(e.stage)}.`
            : 'The check ended with problems.',
    )
  })
  // What was said belongs to this environment's check: another one's screen starts with nothing said.
  useEffect(() => () => clearAnnouncement(), [envId])

  if (!c && !running) {
    return (
      <div className="iii-cloud-cs" data-narrow={narrow ? '' : undefined}>
        <Announcer />
        <ScreenHead
          title={`Check ${source} for ${env}`}
          sub={<GoesSub s={s} c={null} env={env} onChange={onChange} />}
          action={<PageAction onClick={() => undefined} disabled>{`Deploy to ${env}`}</PageAction>}
          note={UNLOCKS}
          narrow={narrow}
        />
        {panel}
        {shownError ? <ActionError host={host} status={s} error={shownError} checkAgain={checkAgain} go={go} /> : null}
        <Notice
          variant="info"
          headline="Not checked yet"
          detail="A check runs iii cloud's plan and the local run on this commit. Nothing is deployed."
          action={
            <Button variant="secondary" onClick={checkAgain}>
              Check
            </Button>
          }
        />
        <ActionBar
          narrow={narrow}
          action={<PageAction onClick={() => undefined} disabled>{`Deploy to ${env}`}</PageAction>}
          note={UNLOCKS}
        />
      </div>
    )
  }

  const chosen = s.override_choices ?? {}
  const f = findings(s)
  const open = openProblems(s)

  // The two lists the title counts: what only the person can do, and what the agent fixes.
  // A variable or a secret is never a row of the check: the names the deploy cannot go without are one row ("N values
  // need you"), opened in the values review. Optional ones are listed on Secrets and variables, where they are set.
  const read = values.data
  const { items: needItems, decide, values: missing, asks: needsAsk } = needsYou(s, c?.ready ? null : read)
  const decisions = c ? c.plan.confirmations.overrides.filter((o) => chosen[o.setting] !== 'file') : []
  const agentItems = f.agent.filter((i) => !i.fixed && i.severity === 'block')
  const lines: Line[] = [
    ...agentItems.map((i) => ({
      key: i.key,
      title: i.title,
      detail: i.detail,
      id: i.problem?.id ?? null,
      item: i,
    })),
    ...decisions
      .filter((o) => chosen[o.setting] === 'console')
      .map((o) => ({
        key: `override:${o.setting}`,
        title: `Making ${appFile(s).path} match the console's ${o.setting}`,
        detail: `You asked your agent to keep the console's value: ${settingWords(o.setting, o.console)}.`,
        id: null,
      })),
  ]
  // A failed local run: the worker says whose it is (`owner`, and `withheld` when the person's own open thing comes
  // first). An older shape without it is told the way the run's stop is: the agent's unless it is Docker, a replaced
  // run, or something the person's values explain. The agent's is one more row for it.
  const runError = run?.status === 'failed' && !running ? run.error : null
  const agentRun =
    !!runError &&
    runError.code !== 'RUN_CANCELLED' &&
    (runError.owner
      ? runError.owner === 'agent' && !runError.withheld
      : !(runError.code in DOCKER_HEAD) &&
        !['RUN_REPLACED', 'RUN_CANCELLED'].includes(runError.code) &&
        !openProblems(s, true).some((x) => x.source === 'check_here') &&
        !missing.length)
  // What the person owes first, said for a withheld failure.
  // (a blocking problem of the person's that the page hides, such as a database variable, is named by its own title)
  const hiddenOwn = s.check?.problems.find((p) => p.owner === 'person' && p.severity === 'block')
  const yours =
    needItems[0]?.title ??
    (missing.length
      ? `${plural(missing.length, 'value')} to set`
      : decide[0]
        ? `${decide[0].setting} to decide`
        : hiddenOwn
          ? problemTitle(hiddenOwn)
          : 'what waits for you above')
  if (agentRun && runError)
    lines.push({
      key: 'run-failed',
      title: `The local run stopped at ${stageLabel(runError.stage)}`,
      detail: runWords(runError),
      id: 'local_run',
    })
  // The agent fixing a failed deployment: a check of that deployment's own commit is not a go-ahead (the failure is
  // the agent's line there); a check of another commit (the agent's fix) is judged like any other.
  const failedDeploy = fixedDeploy(s, envId)
  const ofFailed = !!failedDeploy && c?.commit === failedDeploy.commit.sha
  if (failedDeploy && ofFailed && !lines.length) {
    lines.push({
      key: failedDeploy.id,
      title: failedDeploy.failure?.title ?? `Deployment #${failedDeploy.number} failed`,
      detail: failedDeploy.failure?.hint ?? failedDeploy.error?.hint ?? null,
      id: null,
    })
  }
  // The source was replaced (`project::use`) after this check ran: it says nothing about the new source. The worker
  // says so (`check_stale`).
  const staleSource = !!c && !!s.check_stale
  // The check is of a source the person replaced: none of its lists, parts or numbers is the current state, so they
  // are folded under Details (closed) and the screen asks for a new check.
  const replaced = staleSource && !running
  const ready = !!c?.ready && !running && !ofFailed && !staleSource
  // Deploy needs only iii cloud's plan to accept the commit: the local run and what is checked here inform, and iii
  // cloud runs its own stages, keeping what is live when a deployment fails them.
  const deployable = ready || (!!c && deployableCheck(c) && !running && !ofFailed && !staleSource)
  // A hand-off exists (`engaged`); the agent works only while `starting` or `working`, else it waits for something.
  // A deploy-fix agent stays engaged on its fix's passed check: its bar (working, asks, Stop) is still the truth.
  const engaged = fixing(s) && (!ready || !!failedDeploy)
  // Its question stays on screen on a ready check too.
  const asks = fixing(s) && agentAsks(s)
  const working = engaged && agentWorking(s)
  const a = s.agent

  const assisted = !!p?.environment && !p.environment.production
  const pr = assisted ? null : usablePr(s)
  const production = !!p?.environment?.production
  // A merged pull request stays: its deploy resumes from the merged commit, with nothing left to merge.
  const merged = pr?.state === 'MERGED'
  const live = !assisted && mergedAndLive(s, serving)
  const deploy = async () => {
    const d = await call<Deploy>(
      'deploy',
      'iii-cloud::deploy',
      pr ? { check_id: c?.id, pr: pr.number } : { check_id: c?.id },
    )
    if (!d) return
    // The screen follows the deployment, so the status has to list it first.
    await hubOf(host).refresh(false)
    go({ at: 'deploy', env: envId, deploy: d.id })
  }
  // Every deploy goes through its confirmation: it says what the deploy does.
  const startDeploy = () => {
    setConfirmFor(c?.id ?? null)
    setConfirming(true)
  }

  // The warnings: what won't block, from either owner, the notes and the skipped names.
  const warnings: Item[] = [
    ...f.person.filter((i) => !i.fixed && !needItems.includes(i)),
    ...f.agent.filter((i) => !i.fixed && !agentItems.includes(i)),
    ...f.notes.filter((i) => !QUIET.has(i.code ?? '')),
    ...f.skipped,
  ]
  // What the run left or rewrote is a quiet line, not a warning: the worker's title, and its detail on expanding.
  const quiet = f.notes.filter((i) => QUIET.has(i.code ?? ''))

  // The seconds after a page check ends, while the worker may still be sending the agent on.
  // Only an agent the worker continues can take it: waiting, a check-noted one, or a done hand-off that is still the
  // environment's current one. A stopped one is never continued, nor a retired done one. The wait counts from when this
  // page saw the run end (its own clock, not the worker's).
  const ag = s.agent
  // The environment's current hand-off: not stopped, and active within the worker's bound for reusing it (30 minutes).
  const currentAgent =
    !!ag && ag.state !== 'stopped' && !!ag.last_activity_at && now - Date.parse(ag.last_activity_at) < 30 * 60_000
  const idleAgent =
    currentAgent &&
    (ag?.state === 'waiting' ||
      (ag?.state === 'waiting_for_you' && ag.question_source === 'check') ||
      (ag?.state === 'done' && s.handoff_brief?.handoff_id === ag.handoff_id))
  if (run) {
    if (seenRun.current?.id !== run.id) seenRun.current = { id: run.id, running: run.status === 'running', endedAt: 0 }
    else if (seenRun.current.running && run.status !== 'running') {
      seenRun.current.running = false
      seenRun.current.endedAt = Date.now()
    }
  }
  const endedMs = Math.max(hubOf(host).checkEndedAt(envId), seenRun.current?.endedAt ?? 0)
  const settling = idleAgent && endedMs > 0 && now - endedMs < 6000
  const stops: Stop[] = []
  const err = run?.status === 'failed' ? run.error : null
  // The run's line shows the failed stage's sentence under it (runRows); its foot does not repeat it.
  const saidInStage = !!run?.stages.some(
    (st) =>
      st.status === 'failed' &&
      st.name === err?.stage &&
      !!st.detail &&
      st.name !== 'routes' &&
      st.name !== 'healthcheck',
  )
  // The last lines that say something (not blank, not a separator): what the line above does not.
  const tail = runTail(run?.log_tail ?? [], 6, [...missing, ...notConnected(err)])
  if (c) {
    if (s.connection.status === 'expired' || signInRequired(s)) {
      stops.push({
        key: 'signin',
        variant: 'alert',
        headline: 'Your iii cloud sign-in expired',
        detail: `${run?.status === 'passed' ? 'The local run finished and passed. ' : ''}iii cloud's plan needs you to sign in again; nothing else is lost.`,
        acts: [
          { label: 'Sign in again', onClick: () => void call('connect', 'iii-cloud::connect', { method: 'browser' }) },
        ],
        lock: 'Sign in again first.',
      })
    }
    // The sign-in stop is the only one when the person is signed out: the plan could not be read because of it.
    if (
      c.plan.status === 'unavailable' &&
      !running &&
      !replaced &&
      s.connection.status !== 'expired' &&
      !signInRequired(s)
    ) {
      const why = c.plan.error
      // A cause that will not pass by itself (403, 404) says the worker's sentence and what helps; else "in a moment".
      const lasting = !!why?.status && why.status >= 400 && why.status < 500 && why.status !== 408 && why.status !== 429
      const consoleUrl = envPageUrl(s, '')
      stops.push({
        key: 'plan',
        variant: 'warn',
        headline: "iii cloud's plan could not be read",
        detail: why
          ? `${sentence(why.message)}${why.fix ? ` ${sentence(why.fix)}` : ''}${lasting ? '' : ' Check again in a moment.'}`
          : "iii cloud couldn't check this commit just now. Check again in a moment.",
        acts: [
          { label: 'Check again', onClick: checkAgain },
          ...(lasting && consoleUrl ? [{ label: 'Open in iii cloud', href: consoleUrl }] : []),
        ],
      })
    }
    if (staleSource && !running) {
      stops.push({
        key: 'source',
        variant: 'info',
        headline: 'This check is of the source you replaced',
        detail: refused
          ? "The check of the new source didn't start; its answer is above."
          : `${sha7(c.commit)} was checked before you changed what goes to ${env}. Only a check of the new source can be deployed.`,
        acts: [{ label: 'Check again', onClick: checkAgain }],
        lock: 'Check again first.',
      })
    }
    // The source the worktree took (a branch, else the checkout's HEAD) has moved since: an older worker says nothing.
    const ws = p?.workspace
    const taken = ws?.mode === 'worktree' ? ws.source_sha : null
    const tipHere =
      !ws?.source || ws.source === p?.checkout.branch
        ? p?.checkout.head
        : p?.checkout.branches?.find((b) => b.name === ws.source)?.sha
    if (taken && tipHere && sha7(tipHere) !== sha7(taken)) {
      // The worker's check would take the newer commits too; `use` here also tells the page the source moved.
      const useCheckout = async () => {
        const used = await call('use', 'iii-cloud::project::use', {
          path: p?.path,
          environment_id: envId,
          mode: ws?.mode,
          from: 'checkout',
          ...(ws?.source ? { source: ws.source } : {}),
        })
        if (used !== null) checkAgain()
      }
      stops.push({
        key: 'outdated',
        variant: 'info',
        headline: `${source} moved after the check`,
        detail: `${sha7(c.commit)} ${c.ready ? 'passed' : 'was checked'}, but ${source} now ends at ${sha7(tipHere)}. Only a checked commit can be deployed.`,
        acts: [
          { label: `Check ${sha7(tipHere)}`, onClick: () => void useCheckout(), disabled: running },
          ...(deployableCheck(c)
            ? [
                {
                  label: `Deploy the checked commit ${sha7(c.commit)}, leaving out the newer commits on ${source}`,
                  onClick: startDeploy,
                  deploys: true,
                },
              ]
            : []),
        ],
        lock: `Check ${sha7(tipHere)} first.`,
      })
    }
    if (err && err.code in DOCKER_HEAD) {
      const cloudN = open.filter((x) => x.source === 'cloud_plan').length
      stops.push({
        key: 'docker',
        variant: 'alert',
        headline: DOCKER_HEAD[err.code],
        detail: `${err.code === 'DOCKER_FAILED' ? `${sentence(plainMessage(err))} ` : ''}The local run starts a database and your workers in containers.${cloudPending(c) ? '' : ` iii cloud's plan still ran: ${cloudN ? plural(cloudN, 'problem') : 'no problems'}.`}`,
        acts: [
          { label: 'Run again', onClick: checkAgain, disabled: running },
          { label: err.code === 'DOCKER_MISSING' ? 'How to install Docker' : 'How to start Docker', href: DOCKER_DOCS },
        ],
      })
    } else if (err?.owner === 'replaced' && err.code !== 'RUN_CANCELLED') {
      // When the newer run is another environment's on the same folder, say whose.
      const newer = (s.checks ?? []).find(
        (x) => x.environment_id !== c.environment_id && Date.parse(x.checked_at) > Date.parse(c.checked_at),
      )
      const newerEnv = newer && p?.environments.find((e) => e.id === newer.environment_id)?.name
      // A newer run took its place: nothing to fix and nothing to offer; the newer run speaks for itself.
      stops.push({
        key: 'run',
        variant: 'info',
        headline: `A newer run replaced this one${newerEnv ? ` in ${newerEnv}` : ''}.`,
        detail: '',
        acts: [],
      })
    } else if (err?.code === 'RUN_CANCELLED') {
      stops.push({
        key: 'run',
        variant: 'info',
        headline: 'You stopped the local run',
        detail: 'Nothing was checked here. Run it again when you want it checked.',
        acts: [{ label: 'Run again', onClick: checkAgain, disabled: running }],
      })
    } else if (
      err &&
      err.code !== 'RUN_REPLACED' &&
      // The person's values count here too: a name the run lacks is why it failed, and the values card says so.
      !openProblems(s, true).some((x) => x.source === 'check_here')
    ) {
      // The plan stop already says "Check again": the same button is not offered twice.
      const planStop = stops.some((x) => x.key === 'plan')
      // Asked about this run: its own (the agent's to fix), or the person asked the agent about it here.
      const asked = agentRun || (!!c && !!launch && 'check' in launch && launch.check === c.id)
      // The agent's button for this run: its question is answered first (the hand-off would answer it for the
      // person), none while it works; else the hand-off, where the worker puts what failed into its chat.
      const agentActs: Act[] = agentAsks(s)
        ? [{ label: 'Open chat', onClick: () => void openAgentChat(host, s) }]
        : agentWorking(s)
          ? []
          : [
              {
                label: sendLabel(s, 'ready', agentRun ? 'Fix with your agent' : 'Ask the agent'),
                onClick: () =>
                  void handOff(host, s, 'ready', undefined, undefined, undefined, {
                    call: true,
                    problems: ['local_run'],
                  }),
                // The worker continues the agent by itself within seconds of a page check's end: wait for that.
                disabled: !canAsk || settling,
              },
            ]
      const runAgain: Act = { label: 'Run again', onClick: checkAgain, disabled: running }
      stops.push({
        key: 'run',
        variant: 'alert',
        headline: `The local run stopped at ${stageLabel(err.stage)}`,
        detail: (
          <>
            {/* The failed stage above already says it. */}
            {saidInStage ? null : runWords(err)}
            {err.owner === 'person' ? ' This one is yours to fix here; your agent can explain it.' : ''}
            {err.owner === 'person' && err.code === 'ROUTE_OUTSIDE_HTTP_GROUP' && !(s.project?.repository && c)
              ? ' Tell your agent in the chat.'
              : ''}
            {err.owner === 'interrupted' ? ' The run was interrupted: run it again.' : ''}
            {err.owner === 'agent' && err.withheld ? ` Your part comes first: ${yours}.` : ''}
            {asked && settling && !agentWorking(s) && !agentAsks(s) ? ' Checking whether your agent took it…' : ''}
            {asked && agentWorking(s) ? ' Your agent is on it.' : ''}
            {asked && launch?.kind === 'sent' && launch.check === c?.id ? " Sent to your agent's chat." : ''}
            {asked && launch?.kind === 'told' && launch.check === c?.id ? ' Tell it in the chat.' : ''}
            {asked && (agentAsks(s) || (launch?.kind === 'asks' && launch.check === c?.id))
              ? " Answer your agent's question in the chat first, then press this again."
              : ''}
          </>
        ),
        // The agent's to fix: its hand-off first; running again repeats the failure. Another failure: Run again, and
        // the agent beside it for the person who wants help.
        acts: agentRun
          ? [...agentActs, ...(planStop ? [] : [runAgain])]
          : [
              // A route outside the http group is the person's to move in their compose file: say where it is.
              ...(err.owner === 'person' && err.code === 'ROUTE_OUTSIDE_HTTP_GROUP' && s.project?.repository && c
                ? [{ label: 'Open the compose file', href: github(s, `blob/${c.commit}/${appFile(s).path}`) }]
                : []),
              ...(planStop ? [] : [runAgain]),
              ...agentActs,
            ],
      })
    }
    const d = s.deploys.find((x) => x.environment_id === envId)
    const openInCloud = (x: Deploy): Act[] => {
      const url = envPageUrl(s, `deployments/${x.number}`)
      return url ? [{ label: 'Open it in iii cloud', href: url }] : []
    }
    if (d && heldElsewhere(d)) {
      // Waiting for confirmation in iii cloud, started elsewhere: nothing here can confirm it, and deploying replaces it.
      stops.push({
        key: 'held',
        variant: 'info',
        headline: `Deployment #${d.number} is waiting for confirmation in iii cloud`,
        detail: `Deploying ${env} replaces it.`,
        acts: openInCloud(d),
      })
      // A deployment going locks Deploy whatever check it came from: its progress is the screen for that state.
    } else if (d?.outcome === 'running') {
      // A held one this page started waits for the person: it is not "running".
      const held = needsAction(d)
      stops.push({
        key: 'busy',
        variant: 'info',
        ...(held
          ? {
              headline: `Deployment #${d.number} waits for your confirmation`,
              detail: `Confirm or cancel it first. Starting yours now would replace it.`,
            }
          : deployBusy(s, d, env)),
        acts: [
          { label: `Watch deployment #${d.number}`, onClick: () => go({ at: 'deploy', env: envId, deploy: d.id }) },
          ...(held ? openInCloud(d) : []),
        ],
        lock: held
          ? `Deployment #${d.number} waits for you: confirm or cancel it first.`
          : `Unlocks when deployment #${d.number} is done.`,
      })
    } else if (d && d.check_id !== c.id && Date.parse(d.created_at) > Date.parse(c.checked_at)) {
      stops.push({
        key: 'changed',
        variant: 'warn',
        headline: `${env} changed after the check`,
        detail: `Deployment #${d.number} (${sha7(d.commit.sha)}) started after this check. Check on top of it before you deploy.`,
        acts: [{ label: `Check on top of ${sha7(d.commit.sha)}`, onClick: checkAgain, disabled: running }],
        lock: `Check on top of ${sha7(d.commit.sha)} first.`,
      })
    }
    const tip = envHead(s, envId)
    // ponytail: equality only; a check commit that merely contains the tip still warns until the backend reports ancestry.
    // A merged pull request moved the branch to its own merge commit: the worker pinned the target (verify_merge).
    if (tip && pr?.state !== 'MERGED' && sha7(tip) !== sha7(c.base) && sha7(tip) !== sha7(c.commit)) {
      stops.push({
        key: 'moved',
        variant: 'warn',
        headline: `The branch ${env} follows has a commit your check doesn't`,
        detail: `${envRow?.branch ?? 'It'} is at ${sha7(tip)} now; the check ran on top of ${sha7(c.base)}. Your commits need to go on top of it.`,
        acts: [
          {
            label: 'Bring it into the check',
            onClick: () =>
              void handOff(
                host,
                s,
                'ready',
                undefined,
                undefined,
                `${envRow?.branch ?? env} moved to ${sha7(tip)}: bring it into the check.`,
              ),
            disabled: !canAsk,
          },
        ],
        lock: `Bring ${sha7(tip)} into the check first.`,
      })
    }
    // A pull request GitHub cannot merge: Deploy would merge it.
    if (pr && pr.state !== 'MERGED' && (pr.checks === 'failing' || pr.mergeable === 'CONFLICTING')) {
      stops.push({
        key: 'prblocked',
        variant: 'warn',
        headline: `Pull request #${pr.number} can't be merged yet`,
        detail: pr.mergeable === 'CONFLICTING' ? `It has conflicts with ${pr.base}.` : 'GitHub checks failed.',
        acts: [{ label: 'Open on GitHub', href: pr.url }],
        lock: `Pull request #${pr.number} can't be merged yet.`,
      })
    }
  }
  const lock = stops.find((x) => x.lock)?.lock
  // Another environment follows the branch this deploy sends to: the worker refuses it, so Deploy says so up front.
  const wayNow = p?.environment && !p.environment.production ? wayOf(s, p.environment) : null
  const targetNow = wayNow?.way === 'assisted' && wayNow.own ? wayNow.own : p?.environment?.branch
  const takenLock =
    wayNow?.way === 'assisted' && wayNow.taken
      ? `Deploy will refuse: ${p?.environments.find((e) => e.name !== p.environment?.name && e.branch === targetNow)?.name ?? 'another environment'} follows ${targetNow}.`
      : undefined
  // Another environment follows the branch this deploy sends to: a problem of the person's (Deploy refuses it).
  const follower =
    wayNow?.way === 'assisted' && wayNow.taken
      ? (p?.environments.find((e) => e.name !== env && e.branch === targetNow)?.name ?? null)
      : null
  const takenRow =
    wayNow?.way === 'assisted' && wayNow.taken
      ? {
          title: `${follower ?? 'Another environment'} follows ${targetNow}`,
          detail: `Deploy will refuse: ${targetNow} cannot be tracked by two environments. Change what ${env} or ${follower ?? 'the other one'} follows in iii cloud, then check again.`,
        }
      : null
  // Production deploys through a pull request that merges: without one there is nothing to merge, and one that is
  // behind its branch needs a new check. Every control that deploys obeys it, "without it" and the dialog too.
  const prLock =
    !assisted && s.pr_error
      ? `The pull request can't be read: ${plainMessage(s.pr_error)}`
      : !assisted && deployable && !pr
        ? 'Production deploys through a pull request: open it first.'
        : !assisted && pr && live
          ? `Pull request #${pr.number} is merged and live: nothing new to deploy.`
          : !assisted && pr?.main_moved && pr.state !== 'MERGED'
            ? `${pr.base} moved since the pull request was checked. Check again.`
            : undefined
  const staleDeploy = !!error && CHECK_AGAIN.has(error.code)
  // Every control that deploys obeys these: another deployment going, signed out, an out-of-date page, a deploy being
  // sent, the agent fixing a failed deployment. (Its own stop's lock, "Check X first", is the one it overrides.)
  const lockBesidesPr =
    stops.find((x) => x.lock && x.key !== 'outdated')?.lock ??
    (staleDeploy ? 'Check again first.' : null) ??
    deployLockReason(s, envId, { stale, sending: busy === 'deploy' })
  const deployLock = lockBesidesPr ?? prLock ?? null
  const deployLocked = !!deployLock

  const youN = needItems.length + decide.length + (takenRow ? 1 : 0)
  const problemsN = youN + lines.length
  // What keeps Deploy off: the failed local run never does; a line without a problem of its own (a console setting to
  // match, a failed deployment) does; of the check's own problems, the worker says (`deployable`): a blocker of iii
  // cloud's plan always locks, one found here only while the check is not deployable.
  // ponytail: a run-only blocker beside a real one counts as locking; the worker names no problem as the lock.
  const lineLocks = (l: Line) =>
    l.id !== 'local_run' && (!l.item?.problem || l.item.problem.source === 'cloud_plan' || !(c && deployableCheck(c)))
  const locksN = youN + lines.filter(lineLocks).length
  const sha = c ? sha7(c.commit) : ''
  // The local run never ran on a commit iii cloud's plan accepts (a failed run has its own line).
  const runPending = !!c && !running && c.plan.status === 'clean' && !run && !problemsN && !missing.length && !c.ready
  // Deploy stays open when the local checks could not finish: the page says what was not checked here.
  const unchecked = deployable && !ready && !running && !replaced
  // Deploy is really open: no lock of any kind (the agent's pull request step is the next one in production).
  const canDeployNow = deployable && !running && !(lock ?? takenLock ?? deployLock)
  const cause =
    err && err.code in DOCKER_HEAD
      ? {
          title: "the local run didn't finish",
          line: `${DOCKER_HEAD[err.code]}, so the local run didn't finish`,
          dialog: `the local run didn't finish (${DOCKER_HEAD[err.code]})`,
        }
      : err?.code === 'RUN_CANCELLED'
        ? {
            title: 'you stopped the local run',
            line: 'you stopped the local run',
            dialog: 'you stopped the local run',
          }
        : err?.owner === 'replaced'
          ? {
              title: "the local run didn't finish",
              line: 'a newer run replaced the local run',
              dialog: 'a newer run replaced the local run',
            }
          : run?.status === 'failed'
            ? {
                title: "the local run didn't finish",
                line: `the local run failed${err ? ` at ${stageLabel(err.stage)}` : ''}`,
                dialog: `the local run failed${err ? ` at ${stageLabel(err.stage)}` : ''}`,
              }
            : run
              ? {
                  title: 'something is open here',
                  line: 'something found here is still open',
                  dialog: 'something found here is still open',
                }
              : {
                  title: "the local run hasn't started",
                  line: "the local run hasn't run",
                  dialog: "the local run hasn't run",
                }

  const prWords = pr
    ? { passing: 'passed', failing: 'failed', pending: 'are running', none: 'have not run' }[pr.checks]
    : null
  // What the title counts "before <env>": with Deploy open, only what is the person's (the agent's failed run blocks
  // nothing: the line under the title says what was not checked).
  const blocking = deployable ? youN : locksN
  const title = replaced
    ? `Check ${source} for ${env}`
    : running && !working
      ? `Checking ${source} for ${env}`
      : ready && !problemsN
        ? `${sha} passed · ${
            !production
              ? `ready to deploy to ${env}`
              : pr
                ? merged
                  ? live
                    ? `pull request #${pr.number} is merged and live`
                    : `pull request #${pr.number} is merged, ready to deploy`
                  : pr.main_moved
                    ? `${pr.base} moved since the pull request`
                    : `pull request #${pr.number} is ready to merge`
                : `${env} deploys through a pull request`
          }`
        : // Deploy is open and what is listed is not what it waits for (the agent's failed run): say what was not checked.
          blocking || missing.length || needsAsk
          ? [
              blocking
                ? `${plural(blocking, 'problem')} before ${env}`
                : deployable
                  ? `iii cloud's plan accepts ${sha} · ${cause.title}`
                  : null,
              !deployable && youN && lines.length ? `${youN} ${youN === 1 ? 'is' : 'are'} yours` : null,
              missing.length
                ? `${plural(missing.length, 'value')} iii cloud needs${blocking ? '' : ` before ${env}`}`
                : null,
              needsAsk ? 'your agent asks you one thing' : null,
            ]
              .filter(Boolean)
              .join(' · ')
              // A sentence starts upper case, but "iii cloud" is always written lower case.
              .replace(/^(?!iii )./, (ch) => ch.toUpperCase())
          : deployable
            ? `iii cloud's plan accepts ${sha} · ${cause.title}`
            : `Not ready for ${env} yet`
  const chip = running ? <StatePill state={{ label: 'Checking', tone: 'live' }} /> : null

  // With a check on screen, what goes is the facts strip under the header.
  const facts = !!c && !replaced
  const sub = (
    <>
      {facts ? null : (
        <GoesSub
          s={s}
          c={c}
          env={env}
          onChange={onChange}
          replaced={replaced}
          file={replaced ? (hubOf(host).pickedManifest(envId) ?? undefined) : undefined}
        />
      )}
      {production && c && !replaced && !running && deployable ? (
        pr ? (
          <p className="iii-cloud-cs-sub">
            Pull request #{pr.number}, <Mono>{pr.head}</Mono> → {pr.base} ·{' '}
            {merged ? (live ? 'merged and live' : 'merged') : `GitHub checks ${prWords}`} ·{' '}
            <TextLink href={pr.url}>Open on GitHub</TextLink>
          </p>
        ) : (
          <p className="iii-cloud-cs-sub">
            No pull request yet. Your agent opens it with these commits; merging it here deploys.
          </p>
        )
      ) : null}
      {production && s.pr_error ? (
        <p className="iii-cloud-cs-sub iii-cloud-cs-warnline">
          <Dot tone="warn" />
          {plainMessage(s.pr_error)} {plainDetail(s.pr_error)}
        </p>
      ) : null}
      {unchecked ? (
        <p className="iii-cloud-cs-sub iii-cloud-cs-warnline">
          <Dot tone="warn" />
          Not everything was checked here: {cause.line}.
          {canDeployNow
            ? ' You can still deploy.'
            : production && !pr && deployable && !(lock ?? takenLock ?? lockBesidesPr)
              ? ' Your agent opens the pull request next.'
              : ''}
        </p>
      ) : null}
    </>
  )

  // `note` is the reason under the header's action (only a lock says one: the canvas draws no line otherwise);
  // `barNote` is the phone bar's line under the same action.
  // When nothing in the header is enabled (Deploy is locked), the panel's first way on is the header's primary.
  const recovery = running
    ? undefined
    : stops
        .filter((x) => ['signin', 'plan', 'docker', 'run'].includes(x.key))
        .flatMap((x) => x.acts)
        .find((x) => x.onClick && !x.href && !x.disabled)
  const checkBtn =
    recovery?.onClick === checkAgain ? null : (
      <Button variant="secondary" disabled={running} onClick={checkAgain}>
        Check again
      </Button>
    )
  const askPr = production && deployable && !pr
  const prAgent = activeSameKind(s, 'pull_request')
  let primary: ReactNode
  let note: ReactNode = null
  let barNote: ReactNode = "Only you can confirm this; your agent can't."
  if (askPr) {
    // Production deploys through a pull request: the main action opens it (then it merges and deploys).
    primary = prAgent ? (
      <PageAction onClick={() => void openAgentChat(host, s)}>Open chat</PageAction>
    ) : (
      <PageAction disabled={launching || !host.chat?.compose} onClick={() => void handOff(host, s, 'pull_request')}>
        {sendLabel(s, 'pull_request', 'Ask your agent to open the pull request')}
      </PageAction>
    )
    barNote = 'Merging it here deploys; only you can confirm that.'
  } else if (deployable) {
    // The same lock reason as every other control that sends `iii-cloud::deploy` (`deployLock`), plus this action's own.
    const off = lock ?? takenLock ?? prLock ?? deployLock
    primary = (
      <PageAction disabled={!!off || running} onClick={startDeploy}>
        {assisted ? `Deploy to ${env}…` : merged ? `Deploy to ${env}…` : `Merge and deploy to ${env}…`}
      </PageAction>
    )
    note = off
    barNote = off ?? barNote
  } else {
    // The reason says what the button waits for in this state; the phone bar says the same under it.
    const waits = running
      ? 'Unlocks when this check passes'
      : c && locksN
        ? locksN === 1
          ? 'Unlocks when the problem under Locks Deploy is fixed'
          : `Unlocks when the ${locksN} problems under Locks Deploy are fixed`
        : UNLOCKS
    if (recovery) {
      primary = <PageAction onClick={recovery.onClick as () => void}>{recovery.label}</PageAction>
      note = barNote = `Deploy to ${env}: ${waits.charAt(0).toLowerCase()}${waits.slice(1)}`
    } else {
      primary = <PageAction onClick={() => undefined} disabled>{`Deploy to ${env}`}</PageAction>
      note = barNote = waits
    }
  }
  // The whole way, for a check that is not ready and no agent is on: beside "Check again", the most visible place.
  const doItForMe = c && !c.ready && !agentOn(s) && host.chat?.compose ? <AutoButton host={host} status={s} /> : null
  const action = (
    <span className="iii-cloud-row">
      {checkBtn}
      {doItForMe}
      {primary}
    </span>
  )

  // " · 14 s so far, about 20 s left": while it runs; the time left is the median of this environment's earlier checks.
  const took = (s.checks ?? [])
    .filter((x) => x.environment_id === envId && x.id !== c?.id && x.duration_ms > 0)
    .map((x) => x.duration_ms)
    .sort((x, y) => x - y)
  const spentNow = running && run?.status === 'running' ? now - Date.parse(run.started_at) : null
  const left = spentNow != null && took.length ? took[Math.floor(took.length / 2)] - spentNow : 0
  const progress =
    spentNow != null ? ` · ${elapsed(spentNow)} so far${left >= 1000 ? `, about ${elapsed(left)} left` : ''}` : ''

  // "Ignore this warning for now" and its Undo: the workers' config warning (`problem::skip`); then the check runs again.
  const skipConfig = async (on: boolean) => {
    const out = await call('skip', 'iii-cloud::problem::skip', {
      environment_id: envId,
      code: 'LOCAL_CONFIG_NOT_SET',
      skip: on,
    })
    if (out !== null) checkAgain()
  }
  const stopRun = () =>
    void call('cancel', 'iii-cloud::check::cancel', run?.id ? { run_id: run.id } : {}).then(() =>
      hubOf(host).refresh(false),
    )
  const choose = (o: Override, choice: 'file' | 'console') => {
    const done = () =>
      call('choose', 'iii-cloud::override::choose', { environment_id: envId, setting: o.setting, choice })
    if (choice === 'file') return void done()
    const keep = `Make ${appFile(s).path}'s x-iii-cloud.${o.setting} match ${env}'s console value ${JSON.stringify(o.console)}, or drop it from the block, so the deploy keeps the console's.`
    void handOff(host, s, 'ready', undefined, undefined, keep).then((sent) => sent && done())
  }

  const current = new Set(workingOnIds(s))
  if (working && !lines.some((l) => l.id && current.has(l.id))) current.clear()
  const leader = working ? (lines.find((l) => l.id && current.has(l.id)) ?? lines[0]) : null
  // The agent is not working and something is open for it: the next step, said in its bar, follows what it
  // waits for. A check going on makes it go on by itself; the person's own missing value is the secrets panel's; the
  // chat only where there is one to open.
  const stuck = !!a && (a.state === 'waiting' || a.state === 'stalled')
  const nudge: { line: string; chat: boolean } | null =
    !stuck || !(lines.length > 0 || run?.status === 'failed')
      ? null
      : // A failed run of the agent's has the line's own voice (and its button): no second line beside it.
        agentRun
        ? null
        : // The worker continues a waiting, done or check-noted agent when a check ends; a stalled one is not continued.
          running && a?.state === 'waiting'
          ? { line: 'Your agent goes on when the check ends.', chat: false }
          : !lines.length && missing.length
            ? {
                line: 'The local run failed, and values are still missing: set them in Secrets and variables below, then check again.',
                chat: false,
              }
            : a?.session_id && canOpenChat(host)
              ? { line: 'Your agent is not working on this. Tell it in the chat, or check again.', chat: true }
              : { line: 'Your agent is not working on this: check again.', chat: false }
  const idle = a?.last_activity_at ? now - Date.parse(a.last_activity_at) : 0

  /* The agent's bar, under the title: its state, its question when it asks, and its two actions together. */
  type Bar = { mark: 'live' | 'warn' | 'ok' | 'dashed' | 'ring'; title: string; sub: ReactNode; acts: ReactNode }
  // The agent fixes item by item: its scope is the items it was handed (none listed: all of them).
  const scoped = agentScope(s) ?? []
  const chatEnd = (label: string | false) =>
    a ? <AgentControls host={host} agent={a} branch={p?.workspace?.branch} chat={label} /> : null
  let bar: Bar | null = null
  // (A hand-off whose chat never started is the page's own notice: it says it for every kind of hand-off.)
  if (!replaced && a && (engaged || asks)) {
    const note = [folder, nudge?.line].filter(Boolean).join(' ')
    if (asks) {
      bar = {
        mark: 'warn',
        title: 'Your agent is waiting for your answer',
        sub: a.question ?? 'Your agent has a question in its chat.',
        acts: chatEnd('Answer in the chat'),
      }
    } else if (a.state === 'waiting_for_you') {
      bar = { mark: 'ok', title: "Your agent's part is done", sub: a.question ?? note, acts: chatEnd('Open chat') }
    } else if (a.state === 'stalled') {
      bar = {
        mark: 'warn',
        title: 'Your agent stopped making progress',
        sub: [
          a.question ??
            `${a.last_activity_at ? `No progress for ${minutesLabel(idle)}.` : 'No progress.'} It may be stuck: ${a.session_id && canOpenChat(host) ? 'open its chat, or stop it' : 'stop it, or check again'}.`,
          note,
        ]
          .filter(Boolean)
          .join(' '),
        acts: chatEnd(nudge?.chat || (a.session_id && canOpenChat(host)) ? 'Open chat' : false),
      }
    } else if (a.state === 'waiting') {
      bar = {
        mark: 'live',
        title: `Your agent waits${waitsFor(a)}`,
        sub: [a.last_activity_at ? `waiting ${minutesLabel(idle)}.` : null, note].filter(Boolean).join(' '),
        acts: chatEnd('Open chat'),
      }
    } else if (unsent(a)) {
      bar = {
        mark: 'dashed',
        title: 'Send the message in the chat',
        sub: [UNSENT, folder].filter(Boolean).join(' '),
        acts: chatEnd('Open chat'),
      }
    } else if (a.state === 'starting') {
      bar = {
        mark: 'ring',
        title: 'Your agent is starting',
        sub: [
          lines.length ? `Opening its chat with the ${plural(lines.length, 'problem')}.` : 'Opening its chat.',
          folder,
        ]
          .filter(Boolean)
          .join(' '),
        acts: chatEnd('Open chat'),
      }
    } else {
      bar = {
        mark: 'live',
        title: lines.length
          ? `Your agent is fixing ${plural(scoped.length || lines.length, 'problem')}`
          : 'Your agent is checking its fix',
        sub: [
          `working ${minutesLabel(now - Date.parse(a.started_at))}, ${p?.workspace?.mode === 'checkout' ? 'in your folder' : 'in a separate copy'}${a.current ? ` · ${a.current}` : ''}`,
          folder,
        ]
          .filter(Boolean)
          .join('. '),
        acts: chatEnd('Open chat'),
      }
    }
  } else if (!replaced && a?.state === 'stopped' && !c?.ready && !running && lines.length) {
    bar = {
      mark: 'dashed',
      title: 'You stopped your agent',
      sub: `${plural(lines.length, 'problem')} ${lines.length === 1 ? 'is' : 'are'} still its to fix.`,
      acts: (
        <Button variant="secondary" disabled={!canAsk} onClick={ask}>
          {sendLabel(s, 'ready', 'Fix with your agent')}
        </Button>
      ),
    }
  } else if (!replaced && a?.state === 'done' && !c?.ready && !running && lines.length) {
    bar = {
      mark: 'warn',
      title: `Your agent couldn't fix ${plural(lines.length, 'problem')}`,
      sub: 'It stopped before everything was fixed. Read what it tried in its chat, ask it to finish, or check again.',
      acts: (
        <span className="iii-cloud-agent-acts">
          {a.session_id && canOpenChat(host) ? (
            <Button variant="secondary" onClick={() => void openAgentChat(host, s)}>
              Read what it tried
            </Button>
          ) : null}
          <Button variant="secondary" disabled={!canAsk} onClick={ask}>
            {sendLabel(s, 'ready', 'Ask your agent to finish')}
          </Button>
        </span>
      ),
    }
  }

  /* The check: iii cloud's plan and the local run, one line each, each opening in place. */
  const stopOf = (...keys: string[]) => stops.find((x) => keys.includes(x.key))
  const planStop = stopOf('signin', 'plan')
  const runStop = stopOf('docker', 'run')
  const shown = c && fresh && !replaced ? c : null
  // Every blocker of the plan itself, the person's values (SECRET_MISSING) included: they have their own panel.
  const planBlocks = shown?.problems.filter((x) => x.source === 'cloud_plan' && x.severity === 'block') ?? []
  const planValues = planBlocks.filter(isPersonValue).length
  const planBlock = planBlocks.length - planValues
  // The same count as the list's warnings row: the names left empty are in Secrets and variables, not warnings.
  const planWarn = shown ? warnings.length : 0
  const planWhy = shown?.plan.error
  const planLine: CheckLine = {
    key: 'plan',
    name: "iii cloud's plan",
    mark: 'wait',
    sub: '',
    state: '',
    body: null,
    opens: false,
    foot: null,
  }
  if (!shown) {
    planLine.mark = running ? 'work' : 'wait'
    planLine.sub = running ? 'Reading the commit' : 'Not checked yet'
  } else if (s.connection.status === 'expired' || signInRequired(s)) {
    Object.assign(planLine, { mark: 'bad', sub: 'Your iii cloud sign-in expired', state: 'not read', opens: true })
  } else if (shown.plan.status === 'unavailable') {
    Object.assign(planLine, {
      mark: 'bad',
      sub: `Could not be read${planWhy?.message ? `: ${planWhy.message.replace(/[.!?]$/, '')}` : ''}`,
      state: 'failed',
      opens: true,
    })
  } else if (cloudPending(shown)) {
    const rows = planRows(s, shown)
    Object.assign(planLine, {
      mark: 'wait',
      sub: 'Not read yet',
      state: 'pending',
      opens: true,
      body: <Rows rows={rows.rows} />,
    })
  } else {
    const rows = planRows(s, shown)
    Object.assign(planLine, {
      mark: planBlocks.length ? 'bad' : 'ok',
      sub: `${
        planBlock && planValues
          ? `${plural(planBlock, 'problem')} ${planBlock === 1 ? 'blocks' : 'block'} the deploy · ${plural(planValues, 'value')} iii cloud needs`
          : planBlock
            ? `${plural(planBlock, 'problem')} ${planBlock === 1 ? 'blocks' : 'block'} the deploy`
            : planValues
              ? `Blocked: ${plural(planValues, 'value')} iii cloud needs · in Secrets and variables`
              : 'No problems'
      }${shown.plan.at_least ? ', at least' : ''}${planWarn ? ` · ${plural(planWarn, 'warning')}` : ''}`,
      state: `done · ${duration(shown.duration_ms)}`,
      // A plan that blocks the deploy is where the cause is: it opens, beside a failed run.
      opens: planBlock > 0,
      body: (
        <>
          <Rows rows={rows.rows} />
          {rows.foot ? <p className="iii-cloud-cs-foot iii-cloud-cs-lfoot-text">{rows.foot}</p> : null}
        </>
      ),
    })
  }
  if (planStop) planLine.foot = <LineFoot stop={planStop} deployLocked={deployLocked} />

  const runLine: CheckLine = {
    key: 'run',
    name: 'Local run',
    mark: 'wait',
    sub: '',
    state: '',
    body: null,
    opens: false,
    foot: null,
  }
  const r = shown?.run ?? null
  // The run is held back by something the check already says: not a failure of the run.
  // The worker's own gate: any unset value of the person's, the ones the page hides (a database's) included.
  const valueWait =
    !!shown &&
    shown.problems.some(
      (x) => x.code === 'LOCAL_VARIABLE_UNSET' && x.owner === 'person' && x.severity === 'block' && !x.skipped,
    )
  const waitWhy = valueWait ? 'Waits for a value' : null
  const seeWhy = (
    <div className="iii-cloud-cs-lfoot">
      <p>The cause is in the values you set.</p>
      <Button
        size="sm"
        variant="secondary"
        onClick={() => document.getElementById('iii-cloud-values')?.scrollIntoView?.({ block: 'nearest' })}
      >
        See why
      </Button>
    </div>
  )
  if (shown && !r && waitWhy && !running) {
    Object.assign(runLine, { mark: 'wait', sub: waitWhy, state: 'waits', foot: seeWhy })
  } else if (!shown || !r) {
    runLine.mark = running ? 'work' : 'wait'
    runLine.sub = running
      ? 'Starting'
      : runPending || !shown
        ? "The local run hasn't started"
        : lines.length || engaged
          ? "Runs after your agent's fixes"
          : youN
            ? 'Runs after your fixes'
            : 'Runs after the plan'
    runLine.state = running ? '' : runPending || !shown ? 'not run' : 'next'
  } else {
    const start = Date.parse(r.started_at)
    const rows = runRows(s, r)
    const lastLines = r.status === 'failed' ? tail : r.status === 'running' ? r.log_tail.slice(-5) : []
    runLine.body = (
      <>
        <div className="iii-cloud-cs-runbody" data-lines={lastLines.length ? '' : undefined}>
          <Rows rows={rows} />
          {lastLines.length ? (
            <div className="iii-cloud-cs-lastlines">
              <TerminalStream ansi label="Last lines of the local run" text={lastLines.join('\n')} />
              {r.status === 'failed' ? <LogPath path={r.log_path} /> : null}
            </div>
          ) : null}
        </div>
        <p className="iii-cloud-cs-foot iii-cloud-cs-lfoot-text">
          {[
            `Engine ${r.engine}.`,
            r.status === 'passed' && r.not_covered.length
              ? `Not covered by the local run: ${r.not_covered.join(', ')}.`
              : null,
          ]
            .filter(Boolean)
            .join(' ')}
        </p>
      </>
    )
    if (r.status === 'running') {
      const now1 = r.stages.find((x) => x.status === 'running')
      Object.assign(runLine, {
        mark: 'work',
        // No stage going: before the first, or after the last while the run stops what it started (a few seconds).
        sub: !now1
          ? r.stages.some((x) => x.status === 'pending')
            ? 'Starting'
            : 'Stopping what it started here'
          : now1.name === 'workers'
            ? `Workers: ${r.workers.ready} of ${r.workers.total} connected`
            : stageText(r, now1).label,
        state: elapsed(now - start),
        opens: true,
      })
      runLine.foot = (
        <div className="iii-cloud-cs-lfoot">
          <p>Started {clock(r.started_at)}. Stopping it leaves nothing running here.</p>
          <Button size="sm" variant="secondary" disabled={busy === 'cancel'} onClick={stopRun}>
            Stop the local run
          </Button>
        </div>
      )
    } else if (r.status === 'passed') {
      Object.assign(runLine, {
        mark: 'ok',
        sub: r.reused ? `Passed at ${clock(r.finished_at ?? r.started_at)}, not run again: nothing changed` : 'Passed',
        state: r.reused
          ? 'reused'
          : `passed${r.finished_at ? ` · ${duration(Date.parse(r.finished_at) - start)}` : ''}`,
      })
    } else if (r.error && r.error.code in DOCKER_HEAD) {
      // Nothing ran: its foot says why (the stages would all read "skipped").
      Object.assign(runLine, {
        mark: 'bad',
        sub: DOCKER_HEAD[r.error.code],
        state: 'not run',
        opens: true,
        body: null,
      })
    } else if (r.error?.code === 'RUN_CANCELLED') {
      Object.assign(runLine, { mark: 'wait', sub: 'You stopped the local run', state: 'stopped', body: null })
    } else if (r.error?.owner === 'replaced') {
      Object.assign(runLine, {
        mark: 'wait',
        sub: stops.find((x) => x.key === 'run')?.headline ?? 'A newer run replaced it',
        state: 'replaced',
        body: null,
      })
    } else {
      Object.assign(runLine, {
        mark: 'bad',
        sub: `Stopped at ${r.error ? stageLabel(r.error.stage) : 'a stage'}`,
        state: `failed${r.finished_at ? ` · ${duration(Date.parse(r.finished_at) - start)}` : ''}`,
        opens: true,
      })
    }
    if (r.status === 'passed' && r.reused) {
      runLine.foot = (
        <div className="iii-cloud-cs-lfoot">
          <p>The run of {clock(r.finished_at ?? r.started_at)} is of the same commit, files and values.</p>
          <Button size="sm" variant="secondary" disabled={running} onClick={runItAgain}>
            Run it again
          </Button>
        </div>
      )
    }
  }
  // A replaced run is said by its line alone.
  if (runStop && runLine.state !== 'replaced' && runLine.state !== 'waits' && !running)
    runLine.foot = (
      <LineFoot
        stop={runStop}
        deployLocked={deployLocked}
        note={
          runStop.key === 'docker' && canDeployNow
            ? 'You can still deploy: the confirmation says what was not checked here.'
            : undefined
        }
      />
    )
  const checkLines = [planLine, runLine]
  const outdated = replaced ? null : stopOf('outdated')

  // The notices above the bar: what locks Deploy and is not the code, with its action.
  // (The sign-in, the plan and the run have their own line; a replaced source has no lines, so its sign-in is here.)
  const notices = replaced
    ? stops.filter((x) => x.key === 'source' || x.key === 'signin')
    : stops.filter((x) => ['source', 'held', 'busy', 'changed', 'moved', 'prblocked'].includes(x.key))

  const configItem = warnings.find(configAction)
  // A warning's own actions: copy the config, skip it, undo the skip, open iii cloud.
  const warnEnd = (i: Item) =>
    i.skipped ? (
      <span className="iii-cloud-cs-acts-row">
        <Button size="sm" variant="ghost" disabled={busy === 'skip'} onClick={() => void skipConfig(false)}>
          Undo
        </Button>
      </span>
    ) : configAction(i) ? (
      <span className="iii-cloud-cs-acts-row">
        <Button size="sm" variant="secondary" onClick={() => setImporting(true)}>
          {`Copy ${configDir(i.problem) ?? 'the config folder'} to iii cloud`}
        </Button>
        <Button size="sm" variant="ghost" disabled={busy === 'skip'} onClick={() => void skipConfig(true)}>
          Ignore this warning for now
        </Button>
        {envPageUrl(s, 'config') ? (
          <LinkButton href={envPageUrl(s, 'config') as string}>Open in iii cloud</LinkButton>
        ) : null}
      </span>
    ) : null

  /* What the check found: one row each, in three groups (what locks Deploy, what does not, notes). */
  const stageName = (st: 'plan' | 'run' | null) =>
    st === 'plan' ? "iii cloud's plan" : st === 'run' ? 'Local run' : ''
  const stageOf = (i: Item | undefined): 'plan' | 'run' | null =>
    i?.problem ? (i.problem.source === 'check_here' ? 'run' : 'plan') : null
  // The agent has this one: it was handed to it (an item without an id of its own goes with any hand-off).
  const covered = (l: Line) => engaged && (l.id == null || inAgentScope(s, l.id))
  const found: Found[] = []
  if (!replaced) {
    for (const g of groupSame(needItems))
      found.push({
        id: `need:${g[0].key}`,
        group: 'lock',
        stage: stageOf(g[0]),
        mark: 'bad',
        title: g.length > 1 ? `${g[0].title} (${g.length})` : g[0].title,
        where: 'You',
        tag: 'Locks Deploy · yours to fix',
        kind: 'need',
        explain: g[0].detail,
        item: g[0],
        places: placesOf(g),
      })
    for (const o of decide)
      found.push({
        id: `decide:${o.setting}`,
        group: 'lock',
        stage: 'plan',
        mark: 'bad',
        title: `${env}'s ${o.setting} was changed in iii cloud's console`,
        where: 'You',
        tag: 'Locks Deploy · yours to decide',
        kind: 'decide',
        explain: null,
        extra: <DecisionRow o={o} file={appFile(s).path} canAsk={canAsk} pick={(ch) => choose(o, ch)} />,
      })
    if (takenRow)
      found.push({
        id: 'taken',
        group: 'lock',
        stage: null,
        mark: 'bad',
        title: takenRow.title,
        where: 'You',
        tag: 'Locks Deploy · yours to fix',
        kind: 'taken',
        explain: takenRow.detail,
      })
    for (const l of lines) {
      const it = l.item
      const run1 = l.id === 'local_run'
      const stage = run1 ? 'run' : it ? stageOf(it) : l.key.startsWith('override:') ? 'plan' : null
      const blocks = lineLocks(l)
      const mine = covered(l)
      found.push({
        id: `line:${l.key}`,
        group: blocks ? 'lock' : 'nolock',
        stage,
        mark: mine && l === leader ? 'work' : 'bad',
        title: typeof l.title === 'string' ? l.title : '',
        where: `${stageName(stage) || 'Deployment'} · your agent${mine ? (l === leader ? ' · fixing' : ' · next') : ''}`,
        tag: `${blocks ? 'Locks Deploy' : "Doesn't lock Deploy"} · ${stage === 'run' ? 'local run' : stage === 'plan' ? "iii cloud's plan" : 'deployment'}`,
        kind: run1 ? 'run' : 'line',
        explain: l.detail,
        item: it,
        line: l,
      })
    }
    for (const i of warnings) {
      const note = i.severity === 'info' || !!i.skipped
      found.push({
        id: `warn:${i.key}`,
        group: note ? 'note' : 'nolock',
        stage: stageOf(i),
        mark: 'note',
        title: i.title,
        where: note ? 'Note' : 'Warning',
        tag: note ? 'Note' : "Doesn't lock Deploy · warning",
        kind: 'warn',
        explain: i.detail,
        item: i,
        extra: warnEnd(i),
      })
    }
  }
  const groups = [
    { id: 'lock', label: 'Locks Deploy' },
    { id: 'nolock', label: "Doesn't lock Deploy" },
    { id: 'note', label: 'Notes' },
  ] as const
  // The default: the first thing that locks Deploy, else the first that does not, else the stage in trouble.
  const first = found.find((x) => x.group === 'lock') ?? found.find((x) => x.group === 'nolock')
  const trouble = checkLines.find((l) => l.mark === 'bad') ?? checkLines.find((l) => l.mark === 'work') ?? planLine
  const fallback = first ? `row:${first.id}` : `stage:${trouble.key}`
  const sel = picked && (picked.startsWith('stage:') || found.some((x) => `row:${x.id}` === picked)) ? picked : fallback
  const selRow = found.find((x) => `row:${x.id}` === sel) ?? null
  const selStage = selRow ? selRow.stage : sel.slice('stage:'.length)

  // Deploy's own card: open, or locked with the reason the header gives.
  const deployWords = canDeployNow
    ? unchecked
      ? 'Open · not everything was checked'
      : 'Open'
    : !deployable && locksN
      ? `Locked by ${plural(locksN, 'problem')}`
      : 'Locked'
  // Why, said once in Deploy's own pane: the header's reason.
  const deployWhy = !canDeployNow && typeof note === 'string' ? note : null
  const cards = [
    { id: 'plan', ...planLine, what: 'What iii cloud would build and run' },
    { id: 'run', ...runLine, what: 'Install, database, workers, routes, health' },
  ]

  /** The fix by the agent, for one row: its state when it has it, else the button that hands it over. */
  const agentFix = (r: Found) => {
    const l = r.line
    if (!l) return null
    const mine = covered(l)
    return mine ? (
      <div className="iii-cloud-cs-fixbody">
        <p>
          {agentAsks(s)
            ? 'Your agent is waiting for your answer in its chat.'
            : unsent(s.agent)
              ? 'The message is in the chat. Send it to start your agent.'
              : l === leader
                ? 'Your agent is fixing this'
                : 'Your agent fixes this next'}
        </p>
        {canOpenChat(host) && chatOf(s.agent) ? (
          <Button variant="secondary" onClick={() => void openAgentChat(host, s)}>
            Open chat
          </Button>
        ) : null}
      </div>
    ) : (
      <div className="iii-cloud-cs-fixbody">
        <p>
          {`Your agent fixes it ${p?.workspace?.mode === 'checkout' ? 'in your folder' : `in a separate copy of ${source}`} and checks again. Nothing reaches ${env} until you press Deploy.`}
        </p>
        <Button
          variant="primary"
          disabled={!canAsk || (r.kind === 'run' && settling)}
          onClick={() =>
            l.id
              ? void handOff(host, s, 'ready', undefined, undefined, undefined, { problems: [l.id], call: true })
              : ask()
          }
        >
          {sendLabel(s, 'ready', 'Fix this with your agent')}
        </Button>
      </div>
    )
  }
  /** The fix by the person: the check's words with the commands to copy; the run's: read, fix, run again. */
  const selfFix = (r: Found) => {
    if (r.kind === 'run')
      return (
        <div className="iii-cloud-cs-fixbody">
          <p>Read what your computer printed below, fix it in your files, then commit and push.</p>
          <Button variant="secondary" disabled={running} onClick={checkAgain}>
            Run again
          </Button>
        </div>
      )
    const fix = r.item?.fix ? forPerson(r.item.fix) : null
    if (!fix) return null
    const commands = [...new Set([...fix.matchAll(/`([^`]+)`/g)].map((m) => m[1]).filter((x) => x.includes(' ')))]
    return (
      <div className="iii-cloud-cs-fixbody">
        <p>
          <Ticks text={fix} />
        </p>
        {commands.map((cmd) => (
          <CopyRow key={cmd} command={cmd} />
        ))}
        <p>Commit and push, then check again.</p>
        <Button variant="secondary" disabled={running} onClick={checkAgain}>
          Check again
        </Button>
      </div>
    )
  }
  const detailOfRow = (r: Found) => {
    const it = r.item
    const prob = it?.problem
    const where = r.places?.length ? r.places.join(' · ') : it ? location(it.file, it.line, it.target) : null
    const href =
      it?.file && c && p?.repository && !r.places
        ? github(s, `blob/${c.commit}/${it.file}${it.line != null ? `#L${it.line}` : ''}`)
        : null
    const self = r.line ? selfFix(r) : null
    return (
      <>
        <header className="iii-cloud-cs-dhead">
          <span className="iii-cloud-cs-dtag">{r.tag}</span>
          <h3 id="iii-cloud-cs-dh">{r.title}</h3>
          {r.explain ? <p className="iii-cloud-cs-explain">{r.explain}</p> : null}
          {where ? (
            <p className="iii-cloud-cs-loc">
              {href ? (
                <TextLink href={href}>
                  <Mono>{where}</Mono>
                </TextLink>
              ) : (
                <Mono>{where}</Mono>
              )}
            </p>
          ) : null}
          {prob?.excerpt ? (
            <pre className="iii-cloud-cs-excerpt">
              {prob.excerpt.lines.map((x, n) => `${prob.excerpt ? prob.excerpt.start_line + n : n}  ${x}`).join('\n')}
            </pre>
          ) : null}
        </header>
        {r.extra}
        {r.line ? <FixTabs tab={fixTab} setTab={setFixTab} agent={agentFix(r)} self={self} /> : null}
        {prob && prob.source === 'cloud_plan' && r.line ? (
          <details className="iii-cloud-cs-raw">
            <summary>What iii cloud said</summary>
            <p>
              <Mono>{prob.cloud_code ?? prob.code}</Mono>
            </p>
            {prob.detail ? <p>{prob.detail}</p> : null}
          </details>
        ) : null}
        {r.kind === 'run' && run ? (
          <details className="iii-cloud-cs-raw">
            <summary>What your computer printed</summary>
            {tail.length ? <TerminalStream ansi label="What your computer printed" text={tail.join('\n')} /> : null}
            <LogPath path={run.log_path} />
          </details>
        ) : null}
      </>
    )
  }
  const detailOfStage = (id: string) => {
    if (id === 'deploy')
      return (
        <header className="iii-cloud-cs-dhead">
          <span className="iii-cloud-cs-dtag">Stage</span>
          <h3 id="iii-cloud-cs-dh">{`Deploy to ${env}`}</h3>
          <p className="iii-cloud-cs-explain">{deployWords}</p>
          {deployWhy ? <p className="iii-cloud-cs-explain">{deployWhy}</p> : null}
          <p className="iii-cloud-cs-foot">{`${env} keeps what it serves until the new one is live.`}</p>
        </header>
      )
    const l = cards.find((x) => x.id === id) ?? cards[0]
    return (
      <>
        <header className="iii-cloud-cs-dhead">
          <span className="iii-cloud-cs-dtag">Stage</span>
          <h3 id="iii-cloud-cs-dh">{l.name}</h3>
          <p className="iii-cloud-cs-explain">
            {l.sub}
            {l.state ? ` · ${l.state}` : ''}
          </p>
        </header>
        {l.body}
        {l.foot}
      </>
    )
  }
  const fixAll =
    lines.length && lines.some((l) => !covered(l)) ? (
      <Button size="sm" variant="secondary" disabled={!canAsk} onClick={ask}>
        {sendLabel(s, 'ready', 'Fix all with your agent')}
      </Button>
    ) : undefined
  const checked = c ? (
    outdated ? (
      <>
        <span className="iii-cloud-cs-outdated">{outdated.headline}</span>
        <Acts acts={outdated.acts} deployLocked={deployLocked} />
      </>
    ) : (
      <>
        {running && run?.status !== 'running'
          ? // The page's check is on its way: the check on screen is the one before it.
            'starting'
          : `${running ? 'started ' : ''}${clock(running ? (run?.started_at ?? c.checked_at) : c.checked_at)}`}
        {running ? progress : c.duration_ms ? ` · took ${duration(c.duration_ms)}` : ''}
      </>
    )
  ) : null

  return (
    <div className="iii-cloud-cs" data-narrow={narrow ? '' : undefined}>
      <Announcer />
      <ScreenHead title={title} chip={chip} sub={sub} action={action} note={note} narrow={narrow} />
      {facts && c ? <Facts s={s} c={c} env={env} onChange={onChange} checked={checked} /> : null}
      {panel}
      {shownError ? <ActionError host={host} status={s} error={shownError} checkAgain={checkAgain} go={go} /> : null}
      {notices.map((x) => (
        <Notice
          key={x.key}
          className="iii-cloud-cs-stop"
          variant={x.variant}
          headline={x.headline}
          detail={x.detail}
          action={<Acts acts={x.acts} deployLocked={deployLocked} />}
        />
      ))}

      {host.chat?.compose || replaced || !(lines.length || decide.length || askPr) ? null : <NoChatNote />}

      {bar ? <AgentBar {...bar} /> : null}

      {!replaced ? (
        <div className="iii-cloud-cs-check">
          <ol className="iii-cloud-cs-pipe" aria-label="Stages, in the order they run" aria-busy={running || undefined}>
            {[...cards, { id: 'deploy' }].map((k, n) => {
              const dep = k.id === 'deploy'
              const card = dep ? null : (k as (typeof cards)[number])
              const mark: Mark = card ? card.mark : canDeployNow ? 'ok' : 'wait'
              return (
                <Fragment key={k.id}>
                  {n > 0 && !narrow ? (
                    <li className="iii-cloud-cs-arrow" aria-hidden="true">
                      <ChevronRight />
                    </li>
                  ) : null}
                  <li>
                    <button
                      type="button"
                      className="iii-cloud-cs-stagebtn"
                      data-mark={mark}
                      data-linked={selRow?.stage === k.id ? '' : undefined}
                      aria-pressed={sel === `stage:${k.id}`}
                      onClick={() => setPicked(`stage:${k.id}`)}
                    >
                      <span className="iii-cloud-cs-stagestatus">
                        {dep ? (
                          canDeployNow ? (
                            <LockOpen className="iii-cloud-mark" data-mark="ok" aria-hidden />
                          ) : (
                            <Lock className="iii-cloud-mark" data-mark="wait" aria-hidden />
                          )
                        ) : (
                          <MarkIcon mark={mark} label={mark === 'bad' ? 'problem' : undefined} />
                        )}
                        {card ? card.sub : deployWords}
                      </span>
                      <b>{card ? card.name : `Deploy to ${env}`}</b>
                      <span className="iii-cloud-cs-stagewhat">
                        {card ? card.what : `${env} keeps what it serves until the new one is live`}
                      </span>
                      {card?.state ? <span className="iii-cloud-cs-stagemeta">{card.state}</span> : null}
                    </button>
                  </li>
                </Fragment>
              )
            })}
          </ol>

          <div className="iii-cloud-cs-split">
            <SectionCard title="What the check found" count={found.length} flush>
              {fixAll ? <div className="iii-cloud-cs-fixall">{fixAll}</div> : null}
              {found.length ? (
                groups.map((g) => {
                  const rows = found.filter((x) => x.group === g.id)
                  return rows.length ? (
                    <div key={g.id} className="iii-cloud-cs-fgroup">
                      <h3>{`${g.label} · ${rows.length}`}</h3>
                      <ul>
                        {rows.map((r) => (
                          <li key={r.id}>
                            <button
                              type="button"
                              className="iii-cloud-cs-found"
                              aria-current={sel === `row:${r.id}` ? 'true' : undefined}
                              onClick={() => setPicked(`row:${r.id}`)}
                            >
                              <MarkIcon mark={r.mark} />
                              <span className="iii-cloud-cs-fname">
                                <span>{r.title}</span>
                                <span className="iii-cloud-cs-fwhere">{r.where}</span>
                              </span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    </div>
                  ) : null
                })
              ) : (
                <p className="iii-cloud-cs-foot iii-cloud-cs-none">
                  {running ? 'Nothing found so far; the local run may add some.' : 'Nothing found.'}
                </p>
              )}
            </SectionCard>
            <section id="iii-cloud-cs-detail" className="iii-cloud-cs-detailpane" aria-labelledby="iii-cloud-cs-dh">
              {selRow ? detailOfRow(selRow) : detailOfStage(selStage ?? 'plan')}
            </section>
          </div>
        </div>
      ) : null}

      {!replaced ? (
        <ValuesCard
          env={env}
          failedAt={
            run?.status === 'failed' && run.error
              ? { stage: run.error.stage, label: stageLabel(run.error.stage) }
              : null
          }
          linesShown={tail.length > 0 && run?.status === 'failed'}
          read={values}
          onSet={(names) => setEditing(names)}
          onSave={async (item, value) => {
            const out = await call<ValuesSaved>('save', 'iii-cloud::values::save', {
              environment_id: envId,
              manifest: values.data?.manifest,
              items: [{ name: item.name, from: 'typed', type: item.type, value }],
            })
            const failed = out?.results?.find((x) => !x.ok)
            if (!out || failed) return failed?.error ? plainMessage(failed.error) : 'It was not saved.'
            values.refetch()
            checkAgain()
            return null
          }}
          onSkip={async (names, skip) => {
            const out = await call('skip', 'iii-cloud::values::skip', { environment_id: envId, names, skip })
            if (out !== null) values.refetch()
          }}
          onRunWithout={async (names) => {
            const out = await call('skip', 'iii-cloud::values::skip', { environment_id: envId, names, skip: true })
            if (out !== null) {
              values.refetch()
              checkAgain()
            }
          }}
          onAll={() => go({ at: 'secrets', env: envId })}
        />
      ) : null}

      {quiet.map((i) =>
        // Without a detail there is nothing to open: a plain line.
        (i.problem?.detail ?? i.detail) ? (
          <details key={i.key} className="iii-cloud-cs-foot iii-cloud-cs-quiet">
            <summary>{i.title}</summary>
            <p>{i.problem?.detail ?? i.detail}</p>
          </details>
        ) : (
          <p key={i.key} className="iii-cloud-cs-foot iii-cloud-cs-quiet">
            {i.title}
          </p>
        ),
      )}

      <ActionBar narrow={narrow} action={action} note={barNote} />
      {importing ? (
        <ConfigImportDialog
          host={host}
          status={s}
          envId={envId}
          env={env}
          dir={configDir(configItem?.problem) ?? 'the config folder'}
          after="then the check runs again"
          onClose={() => setImporting(false)}
          onApplied={checkAgain}
        />
      ) : null}
      {editing ? (
        <ValuesDialog
          only={editing}
          describe="Set them from a file, type them, leave them empty on purpose, or skip the optional ones: iii cloud does not deploy without the required ones. A name iii cloud already has is only fixed on this machine."
          host={host}
          status={s}
          narrow={narrow}
          manifest={c?.manifest || null}
          read={values}
          after="and check again"
          onClose={() => setEditing(null)}
          onSaved={checkAgain}
        />
      ) : null}
      {p?.environment && c ? (
        <TypedConfirm
          open={confirming}
          onOpenChange={setConfirming}
          name={env}
          title={
            pr && !merged
              ? `Merge pull request #${pr.number} and deploy to ${env}?`
              : `Deploy ${sha7(c.commit)} of ${p.cloud_project?.name ?? p.repository} to ${env}?`
          }
          description={
            pr && merged
              ? `Pull request #${pr.number} is already merged into ${pr.base}. This deploys its merged commit to ${env}, and this page follows it.`
              : pr
                ? `This merges pull request #${pr.number} (${pr.head}) into ${pr.base}. Afterwards ${env} runs ${c.manifest || appFile(s).path}. ${env} serves your users, and the merge can't be undone here: undoing it is another pull request. The merge starts the deploy in iii cloud, and this page follows it.`
                : `This pushes ${sha7(c.commit)} to ${targetNow} and starts the deploy in iii cloud; this page follows it.`
          }
          confirmLabel={pr && !merged ? 'Merge and deploy' : 'Deploy'}
          onConfirm={deploy}
          typed={production || unchecked}
          facts={<DeployFacts host={host} s={s} c={c} unchecked={unchecked ? cause.dialog : null} />}
          locked={
            deployable && confirmFor !== c.id
              ? 'The check changed while this was open. Close it and deploy the new one.'
              : !deployable
                ? 'This is no longer the check that could deploy. Check again.'
                : // ("Deploy without it" opens this too: the out-of-date lock is the one it overrides.)
                  (stops.find((x) => x.lock && x.key !== 'outdated')?.lock ??
                  takenLock ??
                  prLock ??
                  deployLockReason(s, envId, { stale, sending: false }))
          }
        />
      ) : null}
    </div>
  )
}
