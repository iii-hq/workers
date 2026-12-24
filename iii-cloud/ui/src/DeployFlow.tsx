// The Deploy screen of an environment, one screen driven by state: the check and what this deploy does (CheckStage),
// the deployment itself (stages, then the address or what went wrong), and the Change panel under the header.
// Only the person deploys: every push to an environment's branch, merge and deploy here is one of their clicks.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, EmptyState, IconButton, List, ListItem, PageMain, Skeleton } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import {
  Check,
  ChevronDown,
  ChevronUp,
  Circle,
  CircleCheck,
  CircleDot,
  Copy,
  TriangleAlert,
  X,
} from '@iii-workers/icons'
import { type ReactNode, type RefObject, useContext, useEffect, useRef, useState } from 'react'
import { AgentBar } from './AgentRow'
import { inlineFailureBar } from './agentView'
import { type Cloud, cloudWrite, useCloud } from './api'
import { clock, useLaunch } from './asked'
import {
  ActionError,
  CheckStage,
  checkPayload,
  deployLockReason,
  GoesSub,
  heldElsewhere,
  retryPayload,
  TypedConfirm,
} from './CheckStage'
import * as cl from './cloud'
import { useMembers } from './EnvDeploys'
import { useDeployments } from './EnvOverview'
import { FailureCard } from './FailureCard'
import { FixLineCard, GoesWithButton, useGoesWith } from './fixLine'
import { ENDED, type LogLine, useDeploymentEvents, useMachinesStream } from './follow'
import { HeldReview } from './HeldReview'
import { handOff } from './handoff'
import { hubOf, useActions, useCheckError, useLocked } from './hub'
import { OpenInIde } from './ide'
import { logsQuery, plain } from './loglines'
import { Deleted } from './Manage'
import { NextButton, OnItButton, useNext } from './miniState'
import {
  agentOn,
  ago,
  appFile,
  bestFile,
  COMPOSE_ISSUE,
  composeFile,
  deployableCheck,
  deployOrigin,
  deployState,
  deployWord,
  envPageUrl,
  failureWords,
  fixingThis,
  isFailedDeploy,
  lapse,
  lastWentLive,
  listMayHideServing,
  looksLikeTest,
  minutesLabel,
  needsAction,
  plainMessage,
  planCodeWords,
  planHeld,
  plural,
  RESOURCE_KIND,
  STAGE_GROUPS,
  type StageRow,
  sendLabel,
  servingId,
  servingNamed,
  servingNumberOf,
  sha7,
  stageKeyOf,
  stageRows,
  unsent,
  usualOf,
  type WentLive,
} from './model'
import { openDeploy } from './openDeploy'
import {
  Fresh,
  InShell,
  LinkButton,
  Mono,
  NewTabHint,
  Notice,
  PageAction,
  PathBar,
  PressNote,
  SectionCard,
  Spinner,
  StaleNotice,
  secretsNote,
  uncommittedCount,
  useNow,
} from './parts'
import { type AreaProps, envState, pathOf, type RouteAt } from './route'
import type { BranchRef, CloudLogPage, Deploy, Health, Machines, Status } from './types'

type Act = ReturnType<typeof useActions>

const span = (from: string, to: string) => Date.parse(to) - Date.parse(from)
const DONE: Record<string, string> = {
  build: 'Built the image',
  data: 'Database and secrets',
  workers: 'Started the workers',
  routes: 'Address',
}
const SAYS: Record<string, string> = { ...DONE, build: 'Building the image', workers: 'Starting the workers' }
/** A stage row's words, as the canvas has them: done in the past tense, the one going or stopped in the present. */
function stageSays(r: StageRow, d: Deploy, env: string, machine: boolean): ReactNode {
  const sha = sha7(d.commit.sha)
  if (r.key === 'plan') {
    // "Pushed" only when this page started it; a redeploy or a rollback made in the console pushed nothing.
    return machine && r.tone === 'ok' ? (
      <>
        Pushed <Mono>{sha}</Mono> {`to ${env}'s branch and started #${d.number}`}
      </>
    ) : (
      <>
        {`Deployment #${d.number} of `}
        <Mono>{sha}</Mono> started
      </>
    )
  }
  return (r.tone === 'ok' ? DONE : SAYS)[r.key] ?? r.short
}

/** A choice: its action, and one line under it saying what it does. */
/** A deployment's state in a word on the cloud's pill: live ok, failed alert, needs you warn, going on info, the rest idle. */
function DeployPill({ state }: { state: { label: string; tone: string } }) {
  const tone = { ok: 'ok', warn: 'warn', alert: 'alert', live: 'info' }[state.tone] as cl.CloudTone | undefined
  return <cl.StatePill tone={tone ?? 'idle'}>{state.label}</cl.StatePill>
}

function Choice({ line, children }: { line: string; children: ReactNode }) {
  return (
    <div className="iii-cloud-cs-choice">
      {children}
      <span className="iii-cloud-cs-sub">{line}</span>
    </div>
  )
}

/** Deploying from this page: one header, then the body the state asks for. */
/** The Check while its environment loads: the page head and two panels, in the shape they will have (C10). */
function CheckSkeleton() {
  return (
    <div className="iii-cloud-cs" data-place="" role="status" aria-busy="true" aria-label="Reading the check">
      <div className="cl-skel-head">
        <Skeleton className="cl-skel-title" />
        <Skeleton className="cl-skel-h" />
        <Skeleton className="cl-skel-sub" />
      </div>
      <cl.PanelSkeleton rows={2} label="Reading the stages" />
      <cl.PanelSkeleton rows={3} label="Reading the findings" />
    </div>
  )
}

export function DeployArea({ host, status, route, go, narrow }: AreaProps<RouteAt<'deploy'>>) {
  const inShell = useContext(InShell)
  const act = useActions(host)
  const env = route.env
  const state = envState(status, env)
  const [changing, setChanging] = useState(false)
  const trigger = useRef<HTMLElement | null>(null)
  const checkAgain = () => void act.call('check', 'iii-cloud::check', retryPayload(host, status))

  // The deployment the route names, if it is this environment's. A failed one keeps its page while the agent fixes it:
  // the agent's bar is there, and the check comes when its fix is checked.
  const asked = status.deploys.find((d) => d.id === route.deploy)
  // A failed one's page says what still serves and who started it, by iii cloud's list.
  const failedAsked = !!asked && isFailedDeploy(asked)
  const feed = useDeployments(host, status, failedAsked ? env : null)
  const members = useMembers(host, status, feed.data ?? null)
  const shown = asked && asked.environment_id === env
  const name = status.project?.environments.find((e) => e.id === env)?.name ?? 'the environment'

  // What the last check call of this environment was refused with: kept by the hub, so it shows after the card that
  // asked is gone (the environment page and first-time setup go here at once).
  const refused = useCheckError(host, env)
  // A check that arrives replaces whatever the last call here was refused with (a refusal is about the old state).
  const { setError } = act
  const checkId = status.check?.id
  useEffect(() => {
    if (checkId) setError(null)
  }, [checkId, setError])
  const gone =
    status.problems?.find((p) => p.code === 'PROJECT_DELETED') ??
    (state === 'selected' ? status.problems?.find((p) => p.code === 'ENVIRONMENT_DELETED') : undefined)

  let body: ReactNode
  // The check is a place of its own (board Ov9): its head is its title, full width.
  let checkPlace = false
  if (gone) {
    body = <Deleted host={host} status={status} problem={gone} />
  } else if (state === 'unknown') {
    body = (
      <EmptyState
        title="Not an environment of this project"
        description="It may have been deleted. Pick one from the project's environments."
        action={{ label: 'Back to Home', onClick: () => go({ at: 'start' }) }}
      />
    )
  } else if (state === 'switching') {
    checkPlace = true
    body = <CheckSkeleton />
  } else if (route.review && route.deploy) {
    // A held deployment's plan, read and approved here; it may be one only iii cloud's list knows.
    checkPlace = true
    body = <HeldReview host={host} status={status} envId={env} deployId={route.deploy} go={go} narrow={narrow} />
  } else if (route.deploy && !asked) {
    body = (
      <EmptyState
        title="Deployment not found"
        description={`It isn't a deployment of ${name} this page knows. Its environment has the list.`}
        action={{ label: `Back to ${name}`, onClick: () => go({ at: 'env', env }) }}
      />
    )
  } else if (shown && asked && isFailedDeploy(asked)) {
    // The record is a place of its own: the cloud's page head, no back link (the Deployments tab is the way back).
    checkPlace = true
    body = (
      <>
        {/* An agent's card proposed canceling it: it failed, so there is nothing to cancel. */}
        {route.cancel ? <NothingToCancel n={asked.number} /> : null}
        <FailureCard
          host={host}
          status={status}
          deploy={asked}
          narrow={narrow}
          go={go}
          servingNumber={servingNumberOf(status, env, feed.data)}
          origin={deployOrigin(
            status,
            asked,
            feed.data?.deployments.find((x) => x.id === asked.id),
            members,
          )}
        />
      </>
    )
  } else if (shown && asked) {
    body = (
      <Follow
        host={host}
        status={status}
        d={asked}
        act={act}
        checkAgain={checkAgain}
        go={go}
        narrow={narrow}
        askCancel={route.cancel}
      />
    )
  } else {
    checkPlace = true
    body = (
      <CheckStage
        host={host}
        status={status}
        go={go}
        narrow={narrow}
        onChange={(button) => {
          trigger.current = button
          setChanging(!changing)
        }}
        panel={
          changing ? (
            <ChangePanel
              host={host}
              status={status}
              envId={env}
              act={act}
              go={go}
              onClose={() => setChanging(false)}
              trigger={trigger}
            />
          ) : null
        }
      />
    )
  }

  // The check and the deployment being followed share the cloud's page head; a failed one keeps its own card.
  const place = checkPlace || (inShell && !!shown && !failedAsked)
  return (
    <PageMain className="iii-cloud-main">
      {inShell && checkPlace ? null : (
        <PathBar
          path={pathOf(route, status, narrow)}
          host={host}
          status={status}
          route={route}
          go={go}
          narrow={narrow}
          rule
          end={inShell ? undefined : <Fresh host={host} status={status} narrow={narrow} />}
        />
      )}
      <div
        className={`iii-cloud-body iii-cloud-scroll${place || (asked && planHeld(asked)) ? ' iii-cloud-place iii-cloud-checkplace' : ''}`}
      >
        <div className="iii-cloud-depcol">
          {/* One polite live region that stays mounted: the deployment's Live and Failed are announced here. */}
          <div className="iii-cloud-sr" role="status" aria-live="polite">
            {shown && asked
              ? asked.outcome === 'ready'
                ? `Deployment #${asked.number} is live`
                : isFailedDeploy(asked)
                  ? `Deployment #${asked.number} failed`
                  : ''
              : ''}
          </div>
          <StaleNotice host={host} status={status} />
          {act.error ? (
            <ActionError host={host} status={status} error={act.error} checkAgain={checkAgain} go={go} />
          ) : refused && !gone ? (
            <ActionError host={host} status={status} error={refused} checkAgain={checkAgain} go={go} />
          ) : null}
          {body}
        </div>
      </div>
    </PageMain>
  )
}

/* ── Change: what goes ─────────────────────────────────────────────── */

type Source = {
  value: string
  label: string
  /** The branch `use` takes; none: the folder's own HEAD. */
  ref: BranchRef | null
  folder: boolean
  /** "3 commits dev doesn't have"; none when the environment's branch isn't on origin. */
  ahead?: string
  default?: boolean
}

/**
 * The branches a check can start from (`checkout.branches`; none on an older worker): the folder's own first,
 * then the one the environment deploys, then the others, newest first. The folder's is the default when it
 * has something the environment lacks, else the environment's own.
 */
function sourcesOf(p: NonNullable<Status['project']>, env: string): Source[] | null {
  const refs = p.checkout.branches
  if (!refs?.length) return null
  const lacks = (n: number | null | undefined) =>
    n == null ? undefined : n ? `${plural(n, 'commit')} ${env} doesn't have` : `nothing ${env} doesn't have`
  const here = p.checkout.branch
  const mine = refs.find((r) => !r.remote && r.name === here)
  const envRef = refs.find((r) => r.is_env_branch && r !== mine)
  const folderAhead = mine ? mine.ahead : (p.checkout.not_served?.length ?? null)
  const out: Source[] = [
    { value: '', label: here ?? sha7(p.checkout.head), ref: null, folder: true, ahead: lacks(folderAhead) },
    ...[envRef, ...refs.filter((r) => r !== mine && r !== envRef)]
      .filter((r): r is BranchRef => !!r)
      .map((r) => ({ value: r.name, label: r.name, ref: r, folder: false, ahead: lacks(r.ahead) })),
  ]
  const pick = (folderAhead ?? 0) > 0 || !envRef ? out[0] : out[1]
  pick.default = true
  return out
}

/** The branch, the uncommitted files and the compose file the check runs on. Confirming stops the check in flight and starts another. */
function ChangePanel({
  host,
  status,
  envId,
  act,
  go,
  onClose,
  trigger,
}: {
  host: Host
  status: Status
  envId: string
  act: Act
  go: AreaProps['go']
  onClose: () => void
  /** The "Change" button that opened it: the focus goes back to that one (a screen can have two panes). */
  trigger: RefObject<HTMLElement | null>
}) {
  const [pick, setPick] = useState(() => appFile(status).path)
  const [source, setSource] = useState<string | null>(null)
  const top = useRef<HTMLDivElement>(null)
  // The panel takes focus when it opens and gives it back to "Change" when it closes.
  useEffect(() => {
    top.current?.focus()
    const back = trigger.current
    return () => back?.focus()
  }, [trigger])
  // Named by iii cloud's list; until it is read, no deployment is named.
  const feed = useDeployments(host, status, envId)
  const p = status.project
  const env = p?.environment
  if (!p || !env) return null
  const files = [...(status.compose_files ?? [])].sort(
    (a, b) => Number(looksLikeTest(a.path)) - Number(looksLikeTest(b.path)),
  )
  const current = composeFile(env.manifest)
  // A test file is never the way forward while a real one exists: say so, and point at the one to take.
  const better = looksLikeTest(current)
    ? bestFile(files.filter((f) => f.choosable && !looksLikeTest(f.path)))
    : undefined
  const changed = uncommittedCount(p.checkout.changed_files)
  const secrets = secretsNote(p.checkout.changed_files)
  const sources = env.production ? null : sourcesOf(p, env.name)
  const chosen = sources ? (sources.find((o) => o.value === source) ?? sources.find((o) => o.default)) : undefined
  const serving = servingNamed(status, envId, feed.data?.deployments)

  const start = async () => {
    // A local run going for this environment would refuse the copy's move (`RUN_BUSY`): it stops first. The worker finds
    // the run itself.
    const going = status.check?.environment_id === envId && status.check.run?.status === 'running'
    if (going) {
      const cancelled = await act.call('cancel', 'iii-cloud::check::cancel', {})
      if (cancelled === null) return
    }
    // The agent works in the copy this replaces: it stops first, and its commits stay where they are. A step that
    // fails ends it there, with its error on screen: nothing replaces a copy the agent still works in.
    if (status.agent && ['starting', 'working', 'waiting_for_you', 'waiting', 'stalled'].includes(status.agent.state)) {
      const stopped = await act.call('stop', 'iii-cloud::handoff::stop', { id: status.agent.handoff_id })
      if (stopped === null) return
    }
    const used = await act.call('use', 'iii-cloud::project::use', {
      path: p.path,
      environment_id: envId,
      mode: p.workspace?.mode ?? 'worktree',
      // Production goes through a pull request: its check starts from the environment, never the checkout.
      from: env.production ? 'environment' : 'checkout',
      ...(chosen?.ref ? { source: chosen.ref.name } : {}),
    })
    if (used === null) return
    // The worker marks the old check stale (`check_stale`); a retry after a refusal checks the file picked here.
    hubOf(host).setPickedManifest(envId, pick)
    onClose()
    void act.call('check', 'iii-cloud::check', checkPayload(status, pick))
    go({ at: 'deploy', env: envId })
  }

  const one = changed === 1
  return (
    <>
      <SectionCard
        title={`What goes to ${env.name}`}
        note={
          serving
            ? `${env.name} serves ${sha7(serving.sha)} · deployment #${serving.number}`
            : feed.data
              ? listMayHideServing(feed.data)
                ? `${env.name} serves a deployment iii cloud's list does not show`
                : `Nothing is live on ${env.name} yet`
              : null
        }
        flush
      >
        <div className="iii-cloud-cs-change" ref={top} tabIndex={-1}>
          <div className="iii-cloud-cs-crow">
            <span className="iii-cloud-cs-clabel" aria-hidden>
              Code
            </span>
            <fieldset className="iii-cloud-cs-fieldset">
              <legend className="iii-cloud-sr">Code</legend>
              {sources && chosen ? (
                <List role="radiogroup" aria-label="Code" className="iii-cloud-cs-choices">
                  {sources.map((o) => (
                    <ListItem
                      key={o.value}
                      role="radio"
                      aria-checked={o === chosen}
                      // `data-selected`, not `selected`: a radio has no pressed state.
                      data-selected={o === chosen ? '' : undefined}
                      leading={o === chosen ? <CircleDot /> : <Circle />}
                      label={o.label}
                      trailing={[o.folder ? 'your folder' : null, o.ahead].filter(Boolean).join(' · ')}
                      onClick={() => setSource(o.value)}
                    />
                  ))}
                </List>
              ) : (
                <p className="iii-cloud-cs-sub">
                  {env.production
                    ? `${env.name}'s check starts from ${env.branch}. Your changes reach it through a pull request.`
                    : `The check starts from ${p.checkout.branch ?? sha7(p.checkout.head)}.`}
                </p>
              )}
              {!env.production && (chosen?.folder ?? true) && (changed || secrets) ? (
                <p className="iii-cloud-cs-sub">
                  {[
                    changed
                      ? `The ${plural(changed, 'uncommitted change')} in your folder ${one ? 'stays' : 'stay'} there: commit ${one ? 'it to include it' : 'them to include them'}.`
                      : null,
                    secrets,
                  ]
                    .filter(Boolean)
                    .join(' ')}
                  {changed ? (
                    <>
                      {' '}
                      <OpenInIde
                        host={host}
                        context={{ type: 'source-control', cwd: p.path }}
                        what="the uncommitted changes"
                      />
                    </>
                  ) : null}
                </p>
              ) : null}
            </fieldset>
          </div>
          <div className="iii-cloud-cs-crow">
            <span className="iii-cloud-cs-clabel" aria-hidden>
              Compose file
            </span>
            <fieldset className="iii-cloud-cs-fieldset">
              <legend className="iii-cloud-sr">Compose file</legend>
              {better ? (
                <p className="iii-cloud-cs-sub">
                  {env.name} runs a file that looks like a test file. To change that, pick <Mono>{better.path}</Mono>{' '}
                  and press Check this instead.
                </p>
              ) : null}
              <List role="radiogroup" aria-label="Compose files in this folder" className="iii-cloud-cs-choices">
                {(files.length ? files : [{ path: current, choosable: true, workers: null, issue: null }]).map((f) => {
                  const on = f.path === pick
                  const note = [
                    f.workers != null ? plural(f.workers, 'worker') : null,
                    f.path === current ? `what ${env.name} runs now` : `${env.name} switches to it with this deploy`,
                    looksLikeTest(f.path) ? 'Looks like a test file' : null,
                    f.path === better?.path ? 'Recommended' : null,
                    f.choosable ? null : (COMPOSE_ISSUE[f.issue ?? ''] ?? f.issue),
                  ]
                    .filter(Boolean)
                    .join(' · ')
                  return (
                    <ListItem
                      key={f.path}
                      role="radio"
                      aria-checked={on}
                      data-selected={on ? '' : undefined}
                      disabled={!f.choosable}
                      leading={on ? <CircleDot /> : <Circle />}
                      label={<Mono>{f.path}</Mono>}
                      trailing={note}
                      onClick={() => setPick(f.path)}
                    />
                  )
                })}
              </List>
            </fieldset>
          </div>
          <div className="iii-cloud-cs-crow">
            <span className="iii-cloud-cs-clabel">Environment</span>
            <p className="iii-cloud-cs-sub">
              {env.name} · to deploy somewhere else, open that environment from the sidebar or{' '}
              <button type="button" className="iii-cloud-linkbtn" onClick={() => go({ at: 'start' })}>
                Home
              </button>
            </p>
          </div>
          <div className="iii-cloud-cs-changefoot">
            <Button variant="primary" disabled={act.busy === 'use' || !env} onClick={() => void start()}>
              Check this instead
            </Button>
            <button type="button" className="iii-cloud-linkbtn" onClick={onClose}>
              Cancel
            </button>
            <span className="iii-cloud-cs-sub">
              A change stops the running check and your agent, and starts a new check.
            </span>
          </div>
        </div>
      </SectionCard>
      <p className="iii-cloud-cs-foot">
        Until you confirm a change, the check that is running goes on. The lists below this panel stay where they are.
      </p>
    </>
  )
}

/* ── Deploying: the deploy watched as it happens (canvas Next1) ───────── */

const seconds = (iso: string) => new Date(iso).toLocaleTimeString('en-GB', { hour12: false })
const Tick = () => (
  <span className="iii-cloud-nx-tick" aria-hidden>
    <Check />
  </span>
)

/** What each running stage says, in the present tense, for the status card's headline. */
const RUNNING_SAYS: Record<string, string> = {
  plan: 'Checking the plan',
  build: 'Building the workers',
  data: 'Setting up the database and secrets',
  routes: 'Setting up the address and certificate',
}

/**
 * Hero, the status card (what is going on, then one cell per stage), the workers by machine group, the latest lines
 * (all of the deployment's, or one worker's from iii cloud's logs). Times come from the stages' own timestamps and from
 * iii cloud's list; "usually" is the median of each stage over the last deploys that went live; a worker the cloud's
 * health does not list yet is waiting.
 */
function Watching({
  host,
  status,
  d,
  go,
  narrow,
  now,
  live,
  past,
  health,
  machines,
  logs,
  marks,
  prev,
  onCancel,
  ended,
}: {
  host: Host
  status: Status
  d: Deploy
  go: AreaProps['go']
  narrow: boolean
  now: number
  live: boolean
  past: WentLive[]
  health: Health | null
  machines: Cloud<Machines>
  logs: { lines: LogLine[] }
  /** How many events the deployment's stream has delivered: the picked worker's lines are read again as it grows. */
  marks: number
  prev: { number: number } | undefined
  onCancel: (() => void) | null
  /** Why the deployment's stream ended while it still goes on, and how to follow again. */
  ended: ReactNode
}) {
  const env = status.project?.environment
  // undefined: nothing picked or cleared yet (a worker in trouble is picked for the person); null: cleared.
  const [picked, setPicked] = useState<string | null | undefined>(undefined)
  const [opened, setOpened] = useState<Record<string, boolean>>({})
  const origin = deployOrigin(status, d)
  const started = Date.parse(d.created_at)
  const end = live && d.finished_at ? Date.parse(d.finished_at) : now
  const usual = usualOf(past)

  // The stages: what each took, the one going on at what it usually takes (or longer), the rest at usual.
  let left = 0
  const begun = stageRows(d)
  const ahead: StageRow[] = live
    ? []
    : STAGE_GROUPS.filter(([key]) => !begun.some((r) => r.key === key)).map(([key, short]) => ({
        key,
        short,
        tone: 'edge',
        detail: null,
        time: '',
        ms: null,
        from: null,
      }))
  const rows = [...begun, ...ahead].map((r) => {
    const state = r.tone === 'ok' ? 'done' : r.tone === 'live' ? 'run' : r.tone === 'alert' ? 'failed' : 'next'
    const u = usual[r.key]
    const el = state === 'run' ? Math.max(0, now - (r.from ?? now)) : 0
    if (state === 'run') left += Math.max(0, (u ?? 0) - el)
    if (state === 'next') left += u ?? 0
    const ms =
      state === 'done' || state === 'failed' ? (r.ms ?? u ?? 0) : state === 'run' ? Math.max(u ?? 0, el) : (u ?? 0)
    return { ...r, state, u, el, ms } as const
  })

  // Workers, by the machine group the deploy runs them in: listed ready is up, listed not ready is starting.
  const workersStage = rows.find((r) => r.key === 'workers')
  const trusted = !!health && !!workersStage && workersStage.state !== 'next'
  const groups = (machines.data?.groups ?? []).map((g) => {
    const workers = g.workers.map((name) => {
      const w = trusted ? health?.workers?.find((x) => x.group === g.name && x.worker === name) : undefined
      const restarts =
        w && !w.ready && workersStage?.state === 'run' && (w.crashloop || (w.restarts ?? 0) > 0)
          ? (w.restarts ?? 0)
          : null
      // It is live, so each one registered: the health read last may be from before. One that restarts since is not up.
      const stands = live && !w?.crashloop && !w?.restarts
      return { name, state: w?.ready || stands ? 'up' : w ? 'starting' : 'waiting', restarts }
    })
    return {
      name: g.name,
      machines: g.replicas ? plural(g.replicas.current || g.replicas.min, 'machine') : '',
      workers,
      up: workers.filter((w) => w.state === 'up').length,
      trouble: workers.filter((w) => w.restarts !== null),
    }
  })
  const total = groups.reduce((n, g) => n + g.workers.length, 0)
  const up = groups.reduce((n, g) => n + g.up, 0)
  const trouble = groups.flatMap((g) => g.trouble)
  const worker = picked === undefined ? (trouble[0]?.name ?? null) : picked

  // The picked worker's lines of this deployment, as the Logs page reads them; again when the deployment moves.
  const read = useCloud<CloudLogPage>(
    host,
    status,
    d.environment_id,
    worker ? `/logs${logsQuery({ worker, deploy: d.id }, {})}` : null,
  )
  const { refetch: readLines } = read
  useEffect(() => {
    if (!marks) return
    const t = setTimeout(readLines, 300)
    return () => clearTimeout(t)
  }, [marks, readLines])

  if (!env) return null
  const sha = sha7(d.commit.sha)
  const clockAt = (ms: number) => clock(new Date(ms).toISOString())
  const serves = prev ? `${env.name} keeps serving #${prev.number} until #${d.number} is live.` : ''
  // A stage past its usual time adds nothing to `left`: say so, instead of "any moment now".
  const late = rows.find((r) => r.state === 'run' && r.u != null && r.el > r.u)
  const estimate = late
    ? `Taking longer than usual (${minutesLabel(late.el)}). Read the latest lines below${onCancel ? ', or cancel the deployment' : ''}.`
    : past.length
      ? `${left > 50_000 ? `About ${Math.round(left / 60_000)} min left` : left > 0 ? `About ${Math.max(10, Math.ceil(left / 10_000) * 10)} s left` : 'Any moment now'}, live around ${clockAt(now + left)}.`
      : ''
  const going = rows.find((r) => r.state === 'run') ?? rows.find((r) => r.state === 'next')
  const notUp = groups.filter((g) => g.up < g.workers.length)
  const notUpN = total - up
  const names = trouble.map((t) => t.name)
  const most = Math.max(0, ...trouble.map((t) => t.restarts ?? 0))

  let icon: ReactNode = <Spinner />
  let headline: string
  let detail: ReactNode
  if (live) {
    icon = <CircleCheck className="iii-cloud-nx-ok" aria-hidden />
    const all = total === 1 ? 'its worker is up' : `all ${total} workers are up`
    headline = total && up === total ? `#${d.number} is live: ${all}` : `#${d.number} is live`
    const at = clockAt(d.finished_at ? Date.parse(d.finished_at) : now)
    const back = prev ? envPageUrl(status, `deployments/${prev.number}`, env.name) : null
    detail = (
      <>
        {prev
          ? `${env.name} moved from #${prev.number} to #${d.number} at ${at}.`
          : `${env.name} went live with #${d.number} at ${at}.`}
        {back ? (
          <>
            {" If something's off, "}
            <a href={back} target="_blank" rel="noreferrer">
              {`roll back to #${prev?.number} in iii cloud`}
              <NewTabHint />
            </a>
            .
          </>
        ) : null}
      </>
    )
  } else if (trouble.length) {
    icon = <TriangleAlert className="iii-cloud-nx-warn" aria-hidden />
    const one = trouble.length === 1
    headline = one
      ? `${names[0]} exits as it starts: restarted ${plural(most, 'time')} so far`
      : `${names.join(', ')} exit as they start: restarted up to ${plural(most, 'time')} so far`
    const others = up ? `The other ${up === 1 ? 'worker is' : `${up} workers are`} up. ` : ''
    detail = `${others}The deploy waits for ${one ? names[0] : 'them'} and fails if ${one ? 'it' : 'they'} never register${one ? 's' : ''}; ${env.name} keeps serving ${prev ? `#${prev.number}` : 'what it served'} either way. ${one ? 'Its lines' : 'Their lines'} below say why ${one ? 'it stops' : 'they stop'}.`
  } else if (workersStage?.state === 'run') {
    headline = total ? `Starting the workers: ${up} of ${total} up` : 'Starting the workers'
    const not =
      notUp.length === 1
        ? `The ${notUp[0].name} group's ${plural(notUpN, 'worker')} ${notUpN === 1 ? "isn't" : "aren't"} up yet.`
        : notUp.length
          ? `${plural(notUpN, 'worker')} in ${plural(notUp.length, 'group')} aren't up yet.`
          : ''
    detail = [not, serves, estimate].filter(Boolean).join(' ')
  } else {
    headline = (going && (RUNNING_SAYS[going.key] ?? `${going.short}`)) || 'Finishing the deploy'
    detail = [serves, estimate].filter(Boolean).join(' ')
  }

  const cloudLog = d.console_url || envPageUrl(status, 'deployments', env.name)
  const startedAt = clock(d.created_at)
  const meta = live
    ? `#${d.number} · ${origin.origin} · started ${startedAt} · live at ${clock(d.finished_at ?? new Date(end).toISOString())} · took ${lapse(end - started)}`
    : `#${d.number} · ${origin.origin} · started ${startedAt} · ${lapse(now - started)} so far`
  const lines = (logs?.lines ?? []).slice(0, 8).reverse()
  const picks = (name: string) => setPicked(worker === name ? null : name)
  const shown = (read.data?.lines ?? []).slice(0, 8).reverse()

  return (
    <div className="iii-cloud-nx" data-narrow={narrow ? '' : undefined}>
      <div className="iii-cloud-nx-hero">
        <cl.PageHead
          eyebrow={`${status.project?.cloud_project?.name ?? status.project?.repository ?? 'Project'} · ${env.name}`}
          title={
            <>
              {live ? `${env.name} is serving ` : 'Deploying '}
              <Mono>{sha}</Mono>
              {live ? '' : ` to ${env.name}`}
            </>
          }
          pill={<DeployPill state={deployState(d, live ? d.id : null)} />}
          sub={<span className="iii-cloud-nx-meta">{meta}</span>}
          actions={
            onCancel ? (
              <Button variant="secondary" onClick={onCancel}>
                Cancel the deployment
              </Button>
            ) : null
          }
        />
      </div>

      {ended}
      <cl.Panel
        flush
        title="Where the deploy is"
        end={
          <cl.Pips
            label="Stages"
            items={rows.map((r) => ({
              tone: r.state === 'done' ? 'ok' : r.state === 'run' ? 'info' : r.state === 'failed' ? 'alert' : 'idle',
              title: r.short,
            }))}
          />
        }
        aria-label="Where the deploy is"
        role="region"
      >
        <div className="iii-cloud-nx-status">
          <div className="iii-cloud-nx-say" data-tone={live ? 'ok' : trouble.length ? 'warn' : undefined}>
            <span className="iii-cloud-nx-icon">{icon}</span>
            <div className="iii-cloud-nx-saytext">
              <p className="iii-cloud-nx-headline">{headline}</p>
              {detail ? <p className="iii-cloud-nx-faint">{detail}</p> : null}
            </div>
          </div>
          <ol className="iii-cloud-nx-steps" style={{ gridTemplateColumns: `repeat(${rows.length}, minmax(0, 1fr))` }}>
            {rows.map((r) => {
              const fill =
                r.state === 'done'
                  ? 1
                  : r.state === 'run'
                    ? r.key === 'workers' && total
                      ? up / total
                      : r.u
                        ? Math.min(1, r.el / r.u)
                        : 1
                    : 0
              return (
                <li key={r.key} data-state={r.state}>
                  <span className="iii-cloud-nx-bar" aria-hidden>
                    <span style={{ width: `${Math.round(fill * 100)}%` }} />
                  </span>
                  <span className="iii-cloud-nx-lname">
                    {r.state === 'done' ? (
                      <Tick />
                    ) : r.state === 'run' ? (
                      <Spinner />
                    ) : (
                      <span className="iii-cloud-nx-next" aria-hidden />
                    )}
                    {r.short}
                  </span>
                  <span className="iii-cloud-nx-lval">
                    {r.state === 'run' ? `${lapse(r.el)} so far` : r.state === 'next' ? 'next' : lapse(r.ms)}
                  </span>
                  <span className="iii-cloud-nx-faint">
                    {r.key === 'workers' && total && r.state !== 'next'
                      ? `${up} of ${total} up`
                      : r.u != null
                        ? `usually ${lapse(r.u)}`
                        : ''}
                  </span>
                </li>
              )
            })}
          </ol>
        </div>
        {live ? null : (
          <p className="iii-cloud-nx-cardfoot">You can leave this screen: this page tells you when it's done.</p>
        )}
      </cl.Panel>

      <cl.Panel
        title="Workers"
        end={total ? <span className="iii-cloud-nx-count">{`${up} of ${total} up`}</span> : null}
        flush
        aria-label="Workers"
        role="region"
      >
        <div className="iii-cloud-nx-groups">
          {machines.data ? (
            groups.map((g) => {
              const open = opened[g.name] ?? g.trouble.length > 0
              const toggle = () => setOpened({ ...opened, [g.name]: !open })
              const label = open
                ? `Hide the workers of ${g.name}`
                : `Show the ${plural(g.workers.length, 'worker')} of ${g.name}`
              const allUp = g.up === g.workers.length
              const head = (
                <>
                  <span className="iii-cloud-nx-gname">
                    <span>{g.name}</span>
                    <span className="iii-cloud-nx-faint">{g.machines}</span>
                  </span>
                  <span
                    className="iii-cloud-nx-bar"
                    data-tone={g.trouble.length ? 'warn' : allUp ? 'ok' : 'ink'}
                    aria-hidden
                  >
                    <span style={{ width: `${g.workers.length ? Math.round((g.up / g.workers.length) * 100) : 0}%` }} />
                  </span>
                  <span className="iii-cloud-nx-gcount">
                    {allUp && g.workers.length ? (
                      <>
                        <Check aria-hidden />
                        All up
                      </>
                    ) : (
                      `${g.up} of ${g.workers.length} up`
                    )}
                  </span>
                </>
              )
              const chip = (w: (typeof g.workers)[number]) => (
                <button
                  key={w.name}
                  type="button"
                  className="iii-cloud-nx-chip"
                  data-state={w.state}
                  aria-pressed={worker === w.name}
                  onClick={() => picks(w.name)}
                >
                  <span aria-hidden />
                  {w.name}
                </button>
              )
              const notUpHere = g.workers.filter((w) => w.state !== 'up')
              const upHere = g.workers.filter((w) => w.state === 'up')
              return (
                <div key={g.name} className="iii-cloud-nx-group" data-open={open ? '' : undefined}>
                  {narrow ? (
                    <button
                      type="button"
                      className="iii-cloud-nx-ghead iii-cloud-nx-gtoggle"
                      aria-expanded={open}
                      aria-label={label}
                      onClick={toggle}
                    >
                      {head}
                      {open ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
                    </button>
                  ) : (
                    <div className="iii-cloud-nx-ghead">
                      {head}
                      <IconButton
                        variant="ghost"
                        className="iii-cloud-nx-chev"
                        label={label}
                        title={label}
                        aria-expanded={open}
                        onClick={toggle}
                      >
                        {open ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
                      </IconButton>
                    </div>
                  )}
                  {open ? (
                    <div className="iii-cloud-nx-gpanel">
                      {g.trouble.map((t) => (
                        <div key={t.name} className="iii-cloud-nx-trouble">
                          <TriangleAlert className="iii-cloud-nx-warn" aria-hidden />
                          <span>{`${t.name} · exits as it starts · restarted ${plural(t.restarts ?? 0, 'time')}`}</span>
                          <Button variant="secondary" size="sm" onClick={() => setPicked(t.name)}>
                            Its lines
                          </Button>
                        </div>
                      ))}
                      {notUpHere.length ? (
                        <>
                          <span className="iii-cloud-nx-faint">{`Not up yet · ${notUpHere.length}`}</span>
                          <div className="iii-cloud-nx-chips">{notUpHere.map(chip)}</div>
                        </>
                      ) : null}
                      {upHere.length ? (
                        <>
                          <span className="iii-cloud-nx-faint">{`Up · ${upHere.length}`}</span>
                          <div className="iii-cloud-nx-chips">{upHere.map(chip)}</div>
                        </>
                      ) : null}
                      <span className="iii-cloud-nx-faint">Pick a worker to see only its lines below.</span>
                    </div>
                  ) : null}
                </div>
              )
            })
          ) : machines.error ? (
            <p className="iii-cloud-cs-sub" role="status">
              {`${plainMessage(machines.error)} `}
              <button type="button" className="iii-cloud-linkbtn" onClick={machines.refetch}>
                Try again
              </button>
            </p>
          ) : (
            <cl.SkelRows rows={2} />
          )}
        </div>
      </cl.Panel>

      <cl.Panel
        title="Latest lines"
        aria-label="Latest lines"
        role="region"
        end={
          <span className="iii-cloud-row">
            {worker ? (
              <span className="iii-cloud-nx-pill">
                {worker}
                <button
                  type="button"
                  aria-label="Show every worker's lines"
                  title="Show every worker's lines"
                  onClick={() => setPicked(null)}
                >
                  <X aria-hidden />
                </button>
              </span>
            ) : null}
            <button
              type="button"
              className="iii-cloud-linkbtn"
              onClick={() => go({ at: 'logs', env: d.environment_id, deploy: d.id, ...(worker ? { worker } : {}) })}
            >
              {worker ? `Open ${worker}'s lines in Logs` : 'Open in Logs'}
            </button>
            {cloudLog ? (
              <a className="iii-cloud-link" href={cloudLog} target="_blank" rel="noreferrer">
                Full log in iii cloud
                <NewTabHint />
              </a>
            ) : null}
          </span>
        }
        flush
      >
        <div className="iii-cloud-nx-lines">
          {worker ? (
            read.data ? (
              shown.length ? (
                shown.map((l, i) => (
                  <div key={i}>
                    <span>{l.time ? seconds(l.time) : ''}</span>
                    <span>{l.worker ?? l.source ?? ''}</span>
                    <span>{plain(l.message)}</span>
                  </div>
                ))
              ) : (
                <p className="iii-cloud-cs-sub">{`No lines from ${worker} in #${d.number} yet.`}</p>
              )
            ) : read.error ? (
              <p className="iii-cloud-cs-sub">{read.error.message}</p>
            ) : (
              <cl.SkelRows rows={3} />
            )
          ) : (
            lines.map((l, i) => (
              <div key={i}>
                <span>{l.time ? seconds(l.time) : ''}</span>
                <span>{l.worker ?? l.source ?? ''}</span>
                <span>{plain(l.message)}</span>
              </div>
            ))
          )}
        </div>
      </cl.Panel>
    </div>
  )
}

/* ── The deployment itself ─────────────────────────────────────────── */

/** An agent proposed canceling a deployment that has ended since: nothing to cancel, nothing changed. */
function NothingToCancel({ n }: { n: number }) {
  return (
    <Notice
      variant="info"
      headline={`#${n} is not running any more, so there is nothing to cancel`}
      detail="It ended after the agent proposed canceling it. Nothing was changed."
    />
  )
}

function Follow({
  host,
  status,
  d,
  act,
  checkAgain,
  go,
  narrow,
  askCancel,
}: {
  host: Host
  status: Status
  d: Deploy
  act: Act
  checkAgain: () => void
  go: AreaProps['go']
  narrow: boolean
  /** An agent proposed canceling it (a chat card): the dialog opens on arrival, if it still can be canceled. */
  askCancel?: boolean
}) {
  const launching = useLaunch()?.kind === 'launching'
  const next = useNext(d)
  const goes = useGoesWith(d.id)
  const [confirming, setConfirming] = useState(false)
  const [confirmFailed, setConfirmFailed] = useState(false)
  const [cancelOpen, setCancelOpen] = useState(!!askCancel)
  // Closing the dialog an agent's card opened drops the proposal from the route.
  const setCanceling = (open: boolean) => {
    setCancelOpen(open)
    if (!open && askCancel) go({ at: 'deploy', env: d.environment_id, deploy: d.id })
  }
  const canceling = cancelOpen
  const stale = useLocked(host, status)
  const envId = d.environment_id
  // Checking here shows the check: staying on this deployment would show nothing of it while it runs.
  const checkHere = () => {
    checkAgain()
    go({ at: 'deploy', env: envId })
  }
  const running = d.outcome === 'running' && !needsAction(d)
  // Going on: the clock moves by the second; the screen is read now and then.
  const now = useNow(running ? 1000 : 15_000)
  // Live is what iii cloud's list says serves: an old Follow card of a replaced deployment is not.
  const feed = useDeployments(host, status, envId)
  const live = d.outcome === 'ready' && d.id === servingId(status, envId, feed.data?.deployments)
  const held = needsAction(d)
  // The screen that watches the deploy (canvas Next1): going on, or just live.
  const watching = running || live
  // Lines, stages and statuses come from the deployment's event stream, pushed by the worker (the cloud keeps them,
  // so a page that opens late still gets the whole log). The health is read once, and again when an event changes a
  // stage or the end: the short wait only joins a replay's burst of events into one read.
  const events = useDeploymentEvents(host, envId, watching ? d.id : null)
  const logs = { lines: events.lines }
  const health = useCloud<Health>(host, status, envId, watching ? '/health' : null)
  const { refetch: readHealth } = health
  // The last events land before iii cloud's health lists the new workers ready: a machines snapshot reads it again,
  // as the overview's watch does, so a deploy that went live never shows "0 of 7 up".
  const stream = useMachinesStream(host, envId, watching)
  useEffect(() => {
    if (!events.marks && !stream.snapshots) return
    const t = setTimeout(readHealth, 300)
    return () => clearTimeout(t)
  }, [events.marks, stream.snapshots, readHealth])
  const machines = useCloud<Machines>(host, status, envId, watching ? '/machines' : null)
  const env = status.project?.environment
  const address = env?.url ?? null
  const copy = useCopyFlash(address ?? '')
  if (!env) return null
  const sha = sha7(d.commit.sha)
  const prev = status.deploys.find(
    (x) =>
      x.environment_id === envId &&
      x.id !== d.id &&
      x.outcome === 'ready' &&
      Date.parse(x.created_at) < Date.parse(d.created_at),
  )
  const c = status.check
  // A held deployment is this page's only when the worker's own markers say so (a check_id, an approval, or the record
  // it created). One without them is "elsewhere": a console push the worker never saw, which a check cannot confirm.
  const elsewhere = heldElsewhere(d)
  // A deployment this page started names the check it came from, but every new check has a new id: a passed check of
  // the same commit lets it be confirmed (the worker's `deployment_id` path accepts the same commit, and pins the
  // plan to the new check's digest).
  const ours = !!c && !elsewhere && (d.check_id === c.id || d.commit.sha === c.commit)
  // It carries this page's own marks: it was started here, and no passed check matches it any more.
  const startedHere = !!d.check_id || d.approved_by_worker
  // A deployable check is enough, as for Deploy: the local run only informs.
  const confirmable = !!c && deployableCheck(c) && ours
  // Held, and its plan has blocking problems (an error of the validation stage): it can never be confirmed.
  const blocked = planHeld(d)
  // The agent fixing this deployment is in the window; a bar stays only for what the window does not show.
  const bar = blocked && fixingThis(status, d) ? inlineFailureBar(host, status, now) : null
  const title = blocked
    ? `Deployment #${d.number} can't start as it is`
    : elsewhere
      ? `Deployment #${d.number} is waiting for confirmation in iii cloud`
      : held
        ? confirmable
          ? `Deployment #${d.number} needs your action`
          : `Deployment #${d.number} waits for your approval`
        : running
          ? `Deploying ${sha} to ${env.name}`
          : live
            ? `${env.name} is serving ${sha}`
            : `Deployment #${d.number}: ${deployWord(d)}`
  const sub = blocked
    ? `Deployment #${d.number} · iii cloud holds it, and the plan's problems keep it from starting`
    : elsewhere
      ? `Deployment #${d.number} · not started from this page; deploying from the check replaces it`
      : held
        ? `Deployment #${d.number} · iii cloud holds it until you confirm`
        : running
          ? `Deployment #${d.number} · started ${clock(d.created_at)} · ${minutesLabel(now - Date.parse(d.created_at))} so far`
          : live && d.finished_at
            ? `Deployment #${d.number} · live at ${clock(d.finished_at)} · took ${minutesLabel(span(d.created_at, d.finished_at))}`
            : `Deployment #${d.number} · ${ago(d.finished_at ?? d.created_at)}`
  const { resources, overrides } = (ours ? c?.plan.confirmations : null) ?? { resources: [], overrides: [] }
  const approves = [
    ...resources.map((r) => `a shared ${RESOURCE_KIND[r.kind] ?? r.kind} for ${r.binding ?? r.alias}`),
    overrides.length ? `${plural(overrides.length, 'setting')} from the compose file` : null,
  ].filter(Boolean)
  const deployLock = deployLockReason(status, envId, {
    stale,
    sending: act.busy === 'deploy',
    exceptId: d.id,
    confirming: true,
  })
  const confirmPayload = { check_id: c?.id, deployment_id: d.id }
  const confirm = async () => {
    const out = await act.call<Deploy>('deploy', 'iii-cloud::deploy', confirmPayload)
    if (!out) {
      setConfirmFailed(true)
      // The dialog stays open with the refusal and the typed name.
      return false
    }
    await hubOf(host).refresh(false)
  }
  // The dialog stays open and busy until this settles, then closes itself; a refusal shows in it.
  const cancel = async () => {
    await cloudWrite(host, status, envId, 'POST', `/deployments/${d.id}/cancel`)
    void hubOf(host).refresh(true)
  }
  const review = () => go({ at: 'deploy', env: envId, deploy: d.id, review: true })
  const heldLinks = (
    <span className="iii-cloud-row">
      {blocked ? null : (
        <button type="button" className="iii-cloud-linkbtn iii-cloud-small" onClick={review}>
          Review plan
        </button>
      )}
      <button type="button" className="iii-cloud-linkbtn iii-cloud-small" onClick={() => setCanceling(true)}>
        {`Cancel deployment #${d.number}`}
      </button>
      {d.console_url ? <cl.CloudLink href={d.console_url}>Open it in iii cloud</cl.CloudLink> : null}
    </span>
  )
  // What stays live is iii cloud's list (a rollback in the console moves it), never the worker's memory.
  const serving = servingNamed(status, envId, feed.data?.deployments)
  // While this one runs, what keeps serving is that one; once this one is live it is the current one, so what it
  // replaced is this machine's record.
  const before = serving && serving.number !== d.number ? serving : prev
  const servingSays = serving
    ? `${env.name} keeps serving #${serving.number}.`
    : feed.data
      ? listMayHideServing(feed.data)
        ? `${env.name} keeps serving a deployment iii cloud's list does not show.`
        : `Nothing is live on ${env.name}, so nothing changes for your users.`
      : `iii cloud's list of ${env.name} is not read yet.`
  // A deployment that ended (canceled, replaced, gone) has nothing to follow: it says where to go on.
  const ended = !running && !held && !live
  const replacer = d.replaced_by ? status.deploys.find((x) => x.id === d.replaced_by) : null
  const action: ReactNode =
    live || ended ? (
      <>
        <PageAction onClick={() => go({ at: 'env', env: envId })}>{`Back to ${env.name}`}</PageAction>
        {ended && replacer ? (
          <Button variant="secondary" onClick={() => go(openDeploy(replacer))}>{`See #${replacer.number}`}</Button>
        ) : null}
      </>
    ) : null

  return (
    <div className="iii-cloud-cs" data-narrow={narrow ? '' : undefined}>
      {watching ? null : (
        <cl.PageHead
          eyebrow={`${status.project?.cloud_project?.name ?? status.project?.repository ?? 'Project'} · ${env.name}`}
          title={title}
          pill={<DeployPill state={deployState(d, servingId(status, envId, feed.data?.deployments))} />}
          sub={
            blocked ? (
              <span>{sub}</span>
            ) : (
              <>
                <p className="iii-cloud-cs-sub">{sub}</p>
                {ours && !live ? <GoesSub s={status} c={c} env={env.name} /> : null}
              </>
            )
          }
          actions={blocked ? null : action}
        />
      )}
      {askCancel && !running && !held ? <NothingToCancel n={d.number} /> : null}
      {running && status.connection.status === 'expired' ? (
        <Notice
          variant="warn"
          headline="Signed out while it deploys"
          detail="The deployment goes on in iii cloud. Sign in again to follow it here."
          action={
            <Button
              size="sm"
              variant="primary"
              onClick={() => act.call('connect', 'iii-cloud::connect', { method: 'browser' })}
            >
              Sign in again
            </Button>
          }
        />
      ) : null}
      {blocked ? (
        <>
          {bar ? <AgentBar {...bar} /> : null}
          <FixLineCard host={host} status={status} here={d.id} />
          <Notice
            className="iii-cloud-cs-stop"
            variant="warn"
            headline={`iii cloud's plan blocks ${sha}`}
            detail={`${
              planCodeWords(status, d.error?.hint ?? null).length
                ? `${planCodeWords(status, d.error?.hint ?? null).join('; ')}.`
                : "It has blocking problems. What iii cloud said is under the plan's problems in iii cloud."
            } A deployment like this is never started: it waits until you cancel it or a fixed commit replaces it.`}
            action={
              <span className="iii-cloud-cs-acts">
                {goes ? (
                  <GoesWithButton deploy={d} />
                ) : bar ? null : agentOn(status) && !unsent(status.agent) ? (
                  <OnItButton status={status} />
                ) : next ? (
                  <NextButton next={next} />
                ) : (
                  <>
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={launching || !host.chat?.compose}
                      onClick={() =>
                        void handOff(host, status, 'deploy_fix', d, undefined, undefined, { pressed: true })
                      }
                    >
                      {sendLabel(status, 'deploy_fix', 'Fix with your agent')}
                    </Button>
                    <PressNote host={host} status={status} kind="deploy_fix" envId={d.environment_id} />
                  </>
                )}
                <Button size="sm" variant="secondary" onClick={checkHere}>
                  {`Check ${env.name} here`}
                </Button>
                <Button size="sm" variant="secondary" onClick={() => setCanceling(true)}>
                  {`Cancel deployment #${d.number}`}
                </Button>
                {d.console_url ? <cl.CloudLink href={d.console_url}>Open it in iii cloud</cl.CloudLink> : null}
              </span>
            }
          />
        </>
      ) : held && elsewhere ? (
        <Notice
          variant="info"
          headline={`Deployment #${d.number} was not started from this page`}
          detail={`iii cloud holds it for your approval. Review its plan to approve it here, or deploy from the check to replace it.`}
          action={
            <span className="iii-cloud-cs-acts">
              <Button size="sm" variant="primary" onClick={review}>
                Review plan
              </Button>
              <Button size="sm" variant="secondary" onClick={() => go({ at: 'deploy', env: envId })}>
                Go to the check
              </Button>
            </span>
          }
        />
      ) : held && confirmable ? (
        <Notice
          className="iii-cloud-cs-stop"
          variant="warn"
          headline="Needs your action"
          detail={`iii cloud holds this deployment until you approve what it creates and changes${approves.length ? `: ${approves.join(', ')}` : ''}.`}
          action={
            <div className="iii-cloud-cs-decide">
              <Choice line={deployLock ?? 'Approves what it creates and changes, and lets it go on.'}>
                <Button
                  size="sm"
                  variant="primary"
                  disabled={!!deployLock}
                  onClick={() => {
                    if (!env.production) return void confirm()
                    // This dialog shows only its own refusal, never an earlier action's.
                    setConfirmFailed(false)
                    setConfirming(true)
                  }}
                >
                  Confirm deploy
                </Button>
              </Choice>
              {heldLinks}
            </div>
          }
        />
      ) : held ? (
        <Notice
          className="iii-cloud-cs-stop"
          variant="warn"
          headline={startedHere ? 'No passed check matches it' : 'iii cloud holds it for your approval'}
          detail={
            startedHere
              ? `No passed check of ${sha} matches deployment #${d.number} any more. Check ${env.name} here: if that check passes on ${sha}, you confirm here; if it checks another commit, review its plan to approve or cancel it here.`
              : `It was not started from this page, so nothing here has checked ${sha}. Check ${env.name} first: when a check of ${sha} passes, you confirm here. Or review its plan to approve it without a check.`
          }
          action={
            <div className="iii-cloud-cs-decide">
              <Choice line="Runs iii cloud's plan and the local run on this environment. Nothing is deployed.">
                <Button size="sm" variant="primary" onClick={checkHere}>
                  {`Check ${env.name} here`}
                </Button>
              </Choice>
              {heldLinks}
            </div>
          }
        />
      ) : null}

      {watching ? (
        <Watching
          host={host}
          status={status}
          d={d}
          go={go}
          narrow={narrow}
          now={now}
          live={live}
          past={lastWentLive(feed.data?.deployments, d.id)}
          health={health.data}
          machines={machines}
          logs={logs}
          marks={events.marks}
          prev={before}
          onCancel={
            running && ['machine', 'merge'].includes(deployOrigin(status, d).from) ? () => setCanceling(true) : null
          }
          ended={
            running && events.ended ? (
              <Notice
                variant={events.ended === 'stream_ended' || events.ended === 'time_limit' ? 'info' : 'alert'}
                headline="Following stopped"
                detail={ENDED[events.ended] ?? `iii cloud ended the stream (${events.ended}).`}
                action={
                  <Button size="sm" variant="secondary" onClick={events.follow}>
                    Follow again
                  </Button>
                }
              />
            ) : null
          }
        />
      ) : blocked ? null : (
        <cl.Panel flush title="Deployment stages" role="region" aria-label="Deployment stages">
          <ol className="iii-cloud-cs-stages">
            {stageRows(d).map((r) => (
              <li key={r.key} className="iii-cloud-cs-stage" data-tone={r.tone}>
                <span className="iii-cloud-stagedot" aria-hidden />
                <span className="iii-cloud-cs-slabel">
                  {stageSays(r, d, env.name, deployOrigin(status, d).from === 'machine')}
                </span>
                {held && r.tone === 'alert' && d.error && stageKeyOf(d.error.stage) === r.key ? (
                  <span className="iii-cloud-sreason">{d.error.hint || failureWords(d.error)}</span>
                ) : null}
                <span className="iii-cloud-cs-state">
                  {r.key === 'plan' && r.tone === 'ok' ? clock(d.created_at) : r.time}
                </span>
              </li>
            ))}
          </ol>
        </cl.Panel>
      )}

      {live && address ? (
        <cl.Panel title="After the deploy" role="region" aria-label="After the deploy">
          {
            <div className="iii-cloud-cs-url">
              <span className="iii-cloud-cs-addr">{address}</span>
              <span className="iii-cloud-row">
                <LinkButton href={address}>Open</LinkButton>
                <Button size="sm" variant="secondary" onClick={copy.copy}>
                  {copy.state === 'copied' ? (
                    <>
                      <Check />
                      Copied
                    </>
                  ) : (
                    <>
                      <Copy />
                      Copy
                    </>
                  )}
                </Button>
              </span>
            </div>
          }
        </cl.Panel>
      ) : null}

      {running || held ? (
        <ConfirmDialog
          open={canceling}
          onOpenChange={setCanceling}
          title={`Cancel deployment #${d.number}?`}
          description={
            held
              ? `iii cloud drops it. ${servingSays} Nothing is deleted.`
              : 'iii cloud stops it at the stage it is in. Nothing is deleted.'
          }
          confirmLabel={`Cancel deployment #${d.number}`}
          cancelLabel={held ? 'Keep it' : 'Keep deploying'}
          tone="danger"
          onConfirm={cancel}
        />
      ) : null}
      <TypedConfirm
        open={confirming}
        onOpenChange={(o) => {
          if (o) setConfirmFailed(false)
          setConfirming(o)
        }}
        name={env.name}
        busyLabel="Confirming…"
        error={
          confirmFailed && act.error ? (
            <ActionError host={host} status={status} error={act.error} checkAgain={checkAgain} go={go} />
          ) : null
        }
        title={`Confirm deployment #${d.number} to ${env.name}?`}
        description={`iii cloud holds deployment #${d.number} until you approve${approves.length ? `: ${approves.join(', ')}` : ' what it creates and changes'}. Confirming lets it go on, and ${env.name} serves it once it is live.`}
        confirmLabel="Confirm deploy"
        onConfirm={confirm}
        locked={deployLockReason(status, envId, { stale, sending: false, exceptId: d.id })}
      />
    </div>
  )
}
