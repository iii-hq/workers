import type { Host } from '@iii-dev/console-ui'
import { Button, Panel, PanelHeader, Skeleton } from '@iii-dev/console-ui'
import {
  ArrowUp,
  Ban,
  Bot,
  Check,
  CircleCheck,
  CirclePause,
  CircleX,
  GitCommitHorizontal,
  GitMerge,
  GitPullRequest,
  Info,
  type LucideIcon,
  Plus,
  RotateCcw,
  TriangleAlert,
} from 'lucide-react'
import { type CSSProperties, type ReactNode, useEffect } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { retryPayload } from './CheckStage'
import { sameCommit } from './commits'
import { useMembers } from './EnvDeploys'
import { type Again, LogsCell, MachinesCell } from './EnvSide'
import { needsYou } from './findings'
import { useMachinesStream } from './follow'
import { handOff } from './handoff'
import { LOCKED_WHY, useActions, useLocked } from './hub'
import {
  agentAsks,
  agentWorking,
  barLeft,
  barParts,
  barTotal,
  cap,
  chatDidntStart,
  cloudStageLabel,
  DOING,
  deployOrigin,
  failedStage,
  failureWords,
  isFailedDeploy,
  LIST_SHOWN,
  liveOf,
  minutesLabel,
  needsAction,
  plural,
  roleOf,
  SIZE_MEMORY,
  sendLabel,
  servingDeploy,
  sha7,
  sourceLabel,
  type Tone,
  took,
  usualOf,
  WATCH_MS,
  waitsFor,
  watchOf,
  wayOf,
  wentLiveOf,
  when,
  workingOnIds,
} from './model'
import {
  Dot,
  ErrorPanel,
  Mono,
  monoShas,
  NewTabHint,
  SectionCard as Section,
  StatePill,
  secretsNote,
  uncommittedCount,
  useNow,
} from './parts'
import type { EnvTabProps, Route } from './route'
import { barScale, StageBar } from './StageBar'
import type {
  CloudCommit,
  CloudDeployment,
  CloudPlan,
  Deploy,
  DeploymentList,
  Health,
  LogHistogram,
  Machines,
  Members,
  PlanIssue,
  Status,
  Values,
  WorkerError,
} from './types'

// The deployment types, the one-source functions and the Feeds context live in the foundation; re-exported
// so the pages keep importing them from here.
export { Feeds, useDeployments } from './api'
export { deployState, type Live, liveOf, when } from './model'
export type { CloudDeployment, DeploymentList, Members } from './types'

/** The shared pieces (parts.tsx) under the names the pages already use. */
export const StateChip = ({ live }: { live: { label: string; tone: Tone } }) => <StatePill state={live} />

export type { Health }
export { Section }

/** "11 of 11 workers up", or that it is stopped, with the dot it gets. */
export function healthOf(h: Health, envName: string): { text: string; tone: Tone } {
  if (h.status === 'stopped') return { text: `${envName} is stopped`, tone: 'ghost' }
  const all = h.workers ?? []
  const up = all.filter((w) => w.ready).length
  return {
    text: `${up} of ${all.length} workers up`,
    tone: h.status === 'healthy' ? 'ok' : h.status === 'degraded' ? 'warn' : 'alert',
  }
}

// ---- the next-action card ----

/** What the card at the top of an environment says, one at a time. */
export type NextState =
  | 'held'
  | 'running'
  | 'you'
  | 'agent'
  | 'passed'
  | 'failed'
  | 'blocked'
  | 'pull-request'
  | 'deploy'
  | 'promote'
  | 'elsewhere'
  | 'empty'
  | 'current'

export type NextButton =
  /** Starts the check, then goes to the Deploy place. */
  | { label: string; kind: 'check' }
  | { label: string; kind: 'go'; to: Route }
  | { label: string; kind: 'link'; href: string }

/** What a promotion carries: the environment it comes from, its serving deployment and the commits the target lacks. */
export type Promote = {
  from: { id: string; name: string; branch: string }
  to: { id: string; name: string; branch: string }
  serving: { number: number; sha: string; since: string }
  /** The target's serving deployment. */
  /** What production serves, or while nothing does (`number` null) the head of its branch. */
  target: { number: number | null; sha: string }
  commits: CloudCommit[]
  /** Restarts and errors of `from` since its serving deployment went live; null: not read. */
  restarts: number | null
  errors: number | null
}

export type Next = {
  state: NextState
  /** A strong outline: the card waits for the person. A plain one: they can leave. */
  wait: boolean
  /** The button is the primary one (the card waits, or something failed). */
  primary: boolean
  title: string
  detail: string
  action?: NextButton
  /** `failed`: the deployment whose actions the card offers (logs, retry, the agent). */
  deployId?: string
  /** `promote`: what the environment would take from the other, for the button and the list under it. */
  promote?: Promote
  /** `elsewhere`: the one who pushed (their initial leads the card) and the deployment whose stages it draws. */
  elsewhere?: { initial: string | null; deployId: string }
}

const FIVE = ['none', 'one', 'two', 'three', 'four', 'five']

const stays = (n: number) => `${plural(n, 'uncommitted change')} ${n === 1 ? 'stays' : 'stay'} in your folder`

/** The card for a branch iii cloud's plan blocks: where it checked, how many problems, and where they are fixed. */
export function blockedNext(
  s: Status,
  envId: string,
  block: { issues: PlanIssue[]; source: CloudPlan['plan']['source'] | null },
): Next {
  const env = s.project?.environments.find((e) => e.id === envId)
  const name = env?.name ?? 'this environment'
  const n = block.issues.length
  const src = block.source
  const br = src?.branch ?? env?.branch ?? 'the branch'
  const they = n === 1 ? 'It is' : 'They are'
  return {
    state: 'blocked',
    wait: true,
    primary: true,
    title: `${br} can't deploy to ${name}`,
    detail: `iii cloud checked ${br}${src?.commit ? ` at ${sha7(src.commit)}` : ''}${src?.manifest ? ` with ${src.manifest}` : ''}: ${plural(n, 'problem')} ${n === 1 ? 'blocks' : 'block'} a deploy. ${they} in the repository, so ${they.toLowerCase()} fixed in your folder and merged into ${br}.`,
    action: { label: `Ask your agent to fix ${n === 1 ? 'it' : 'them'}`, kind: 'check' },
  }
}

/**
 * The one thing to do next in the selected environment `envId`, the first that holds, in this order:
 *  1. held: a deployment iii cloud holds for the person's approval
 *  2. running: a deployment is going (`elsewhere` when a push from another machine started it)
 *  3. you: the latest check has problems only the person can solve
 *  4. agent: the agent is working, or the check is running, and nothing needs the person
 *  5. passed: a check passed on a commit the environment does not serve (not one whose deployment just failed)
 *  6. failed: the newest deployment failed (unless the folder has moved past that commit: then 9)
 *  6b. blocked: iii cloud's plan of the branch has issues that block a deploy (read for a pull-request branch)
 *  7. pull-request: nothing is live, the environment deploys from a pull request, and one is open
 *  7b. promote: another environment serves commits this (production) one doesn't
 *  8. deploy: the folder has commits the environment does not serve
 *  9. empty / current: nothing is live yet, or it serves everything in the folder
 * `live` is what serves the environment (iii cloud's current deployment, else the worker's newest ready one).
 */
export function nextAction(
  s: Status,
  envId: string,
  opts: {
    live?: { id: string; sha: string } | null
    cloud?: CloudDeployment[] | null
    members?: Members | null
    now?: number
    /** A first deploy's values read: the count groups the names a file can fill. */
    values?: Values | null
    /** A first deploy whose values read has not arrived: no number is printed. */
    valuesPending?: boolean
    /** iii cloud's plan of the branch head blocks a deploy: its issues, and what it checked. */
    blocked?: { issues: PlanIssue[]; source: CloudPlan['plan']['source'] | null } | null
    /** Another environment serves commits this one doesn't (production's page only). */
    promote?: Promote | null
  } = {},
): Next {
  const now = opts.now ?? Date.now()
  const p = s.project
  const env = p?.environments.find((e) => e.id === envId)
  const name = env?.name ?? 'this environment'
  const mine = s.deploys.filter((d) => d.environment_id === envId)
  const live = opts.live ?? null
  const liveNumber = live
    ? (mine.find((d) => d.id === live.id)?.number ?? opts.cloud?.find((d) => d.id === live.id)?.number)
    : null
  const serves = liveNumber ? `${name} serves #${liveNumber}` : null

  const held = mine.find(needsAction)
  if (held) {
    return {
      state: 'held',
      wait: true,
      primary: true,
      title: `Deployment #${held.number} needs your action`,
      detail: `iii cloud holds it until you approve what it would change.${serves ? ` ${serves} until then.` : ''}`,
      action: { label: 'Review it', kind: 'go', to: { at: 'deploy', env: envId, deploy: held.id } },
    }
  }
  const running = mine.find((d) => d.outcome === 'running')
  if (running) {
    const o = deployOrigin(
      s,
      running,
      opts.cloud?.find((d) => d.id === running.id),
      opts.members,
    )
    if (o.from === 'push') {
      const said = running.commit.message?.split('\n')[0]
      return {
        state: 'elsewhere',
        wait: true,
        primary: true,
        title: `${o.by ?? 'Someone'} pushed to ${name}'s branch, and it's deploying without a check`,
        detail: `${sha7(running.commit.sha)}${said ? ` ${said}` : ''}, as deployment #${running.number}.${serves ? ` ${name} serves #${liveNumber} until it's live.` : ''}`,
        action: {
          label: `Watch deployment #${running.number}`,
          kind: 'go',
          to: { at: 'deploy', env: envId, deploy: running.id },
        },
        elsewhere: { initial: o.by ? o.by.charAt(0).toLowerCase() : null, deployId: running.id },
      }
    }
    // Its progress is the deployment card's strip (canvas Ov2): here, only that nothing is asked of the person.
    const said = running.commit.message?.split('\n')[0]
    return {
      state: 'running',
      wait: false,
      primary: false,
      title: `Deploying ${sha7(running.commit.sha)} to ${name}${said ? ` · ${said}` : ''}`,
      detail: `${o.checked ? 'Checked here and passed. ' : ''}Nothing to do: you can leave this screen, the console tells you when it's live.`,
      action: {
        label: 'Follow',
        kind: 'go',
        to: { at: 'deploy', env: envId, deploy: running.id },
      },
    }
  }

  const c = s.check?.environment_id === envId ? s.check : null
  const branch = p ? sourceLabel(s, name) : null
  // The same list the Deploy screen's title counts.
  const you = c && !c.ready && c.run?.status !== 'running' ? needsYou(s, opts.values ?? null) : null
  const n = you?.count ?? 0
  // Only an agent that works is "fixing": a waiting, stalled or asking one still keeps its `working_on` ids.
  const a = agentWorking(s) ? s.agent : null
  const waiting = s.agent?.state === 'waiting' ? s.agent : null
  const fixing = workingOnIds(s).size
  if (you && n) {
    const first =
      you.items[0]?.title ??
      (you.decide[0]
        ? `${name}'s ${you.decide[0].setting} was changed in iii cloud's console`
        : you.values.length
          ? `Set ${plural(you.values.length, 'value')} for ${name}`
          : (s.agent?.question ?? 'Your agent has a question in its chat.'))
    // A first deploy's count needs the values read (it groups what a .env can fill): without it, no number.
    const title = opts.valuesPending
      ? `Things need you before ${name} can get ${branch ?? 'your changes'}`
      : `${plural(n, 'thing')} ${n === 1 ? 'needs' : 'need'} you before ${name} can get ${branch ?? 'your changes'}`
    return {
      state: 'you',
      wait: true,
      primary: true,
      title,
      detail: `${first.replace(/\.$/, '')}${n > 1 && !opts.valuesPending ? ` and ${n - 1} more` : ''}.${a && fixing ? ` Your agent is fixing ${plural(fixing, 'problem')} meanwhile.` : ''}`,
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }
  // The agent waits for an answer or is stuck: the check needs the person, and a new check would start in its copy.
  if (s.agent && (agentAsks(s) || (s.agent.state === 'stalled' && !chatDidntStart(s)))) {
    return {
      state: 'you',
      wait: true,
      primary: true,
      // A passed check is "Ready to deploy" on the check screen: say the same, with the question beside it.
      title:
        c?.ready && agentAsks(s) ? 'Ready to deploy; your agent has a question' : `The check for ${name} needs you`,
      detail:
        s.agent.state === 'waiting_for_you'
          ? (s.agent.question ?? 'Your agent has a question in its chat.')
          : (s.agent.question ??
            'Your agent made no progress for a while. Open the check to read what it tried, or stop it.'),
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }
  if (waiting) {
    // An ended turn that armed a wake is not work: say what it waits for, and that the chat or a new check moves it.
    return {
      state: 'agent',
      wait: false,
      primary: false,
      title: `Your agent waits${waitsFor(waiting)}`,
      detail: `${waiting.last_activity_at ? `Waiting ${minutesLabel(now - Date.parse(waiting.last_activity_at))}.` : 'Waiting.'} ${c?.run?.status === 'running' ? 'Your agent goes on when the check ends.' : 'Open the check: tell it in the chat, or check again.'}`,
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }
  if (a || c?.run?.status === 'running') {
    return {
      state: 'agent',
      wait: false,
      primary: false,
      title: a
        ? fixing
          ? `Your agent is fixing ${plural(fixing, 'problem')} for ${name}`
          : `Your agent is working on ${name}`
        : `A check of ${name} is running`,
      detail: a
        ? `Working ${minutesLabel(now - Date.parse(a.started_at))} in a separate copy. The check runs again when it commits.`
        : 'It runs on this machine. Open it to follow.',
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }

  const newest = mine[0]
  const failed = newest && isFailedDeploy(newest) ? newest : null
  if (c?.ready && !(live && sameCommit(live.sha, c.commit)) && !(failed && sameCommit(failed.commit.sha, c.commit))) {
    const commits = c.commits?.length ?? 0
    const made = c.plan.confirmations.resources.length
    const facts = [commits ? plural(commits, 'commit') : null, made ? `${plural(made, 'new resource')}` : null]
    return {
      state: 'passed',
      wait: true,
      primary: true,
      title: `${sha7(c.commit)} passed the check at ${clock(c.checked_at)}`,
      detail: `${facts.filter(Boolean).join(', ')}${facts.some(Boolean) ? '. ' : ''}It waits for you.`,
      action: { label: 'Review and deploy', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }

  const files = uncommittedCount(p?.checkout.changed_files ?? [])
  // Secret-like files stay on this machine: counted apart, by number only.
  const secrets = secretsNote(p?.checkout.changed_files ?? [])
  const notServed = p?.checkout.not_served ?? []
  const folderMoved = notServed.length > 0 && !(failed && sameCommit(notServed[0].sha, failed.commit.sha))
  if (failed && !folderMoved) {
    const past = wentLiveOf(mine, 5)
    const [lo, hi] = [Math.min(...past.map((p) => p.total)), Math.max(...past.map((p) => p.total))]
    const mins = (ms: number) => Math.max(1, Math.round(ms / 60_000))
    const typical =
      past.length > 1
        ? ` The last ${FIVE[past.length] ?? past.length} deploys of ${name} took ${mins(lo) === mins(hi) ? `about ${mins(lo)}` : `${mins(lo)} to ${mins(hi)}`} min in all.`
        : ''
    const ran = failed.finished_at ? Date.parse(failed.finished_at) - Date.parse(failed.created_at) : 0
    const cause = failed.failure?.title ?? (failed.error ? failureWords(failed.error) : 'it did not finish')
    return {
      state: 'failed',
      wait: false,
      primary: true,
      deployId: failed.id,
      title: `#${failed.number} failed at ${failedStage(failed)}; ${liveNumber ? `${name} still serves #${liveNumber}` : `nothing is live on ${name}`}`,
      detail: `iii cloud stopped it${ran > 0 ? ` after ${minutesLabel(ran)}` : ''}: ${cause}.${typical}`,
    }
  }

  const block = opts.blocked?.issues.length ? opts.blocked : null
  if (block) return blockedNext(s, envId, block)

  if (!live && env?.production && s.pr?.state === 'OPEN') {
    const role = roleOf(s)
    const merges = role && /^(owner|admin)$/i.test(role)
    return {
      state: 'pull-request',
      wait: false,
      primary: false,
      title: `Nothing is live on ${name} yet`,
      detail: `It deploys when pull request #${s.pr.number} into ${s.pr.base} is merged.${merges ? " You're allowed to merge it." : role ? ` An Owner or Admin merges it; you're ${/^[aeiou]/i.test(role) ? 'an' : 'a'} ${role}.` : ''}`,
      action: { label: `Open pull request #${s.pr.number}`, kind: 'link', href: s.pr.url },
    }
  }

  const pro = opts.promote
  if (pro && env?.production && pro.commits.length) {
    const ran = Math.max(0, now - Date.parse(pro.serving.since))
    const clean =
      pro.restarts == null || pro.errors == null
        ? ''
        : `: ${pro.restarts ? plural(pro.restarts, 'restart') : 'no restarts'}, ${pro.errors ? plural(pro.errors, 'error') : 'no errors'}`
    return {
      state: 'promote',
      wait: true,
      primary: true,
      promote: pro,
      title: `${pro.from.name} has ${plural(pro.commits.length, 'commit')} ${name} doesn't`,
      detail: `${pro.from.name} serves #${pro.serving.number} (${sha7(pro.serving.sha)}) and has run it for ${ran >= 3_600_000 ? `${Math.round(ran / 3_600_000)} h` : minutesLabel(ran)}${clean}. ${pro.target.number ? `${name} serves #${pro.target.number} (${sha7(pro.target.sha)}, ${pro.to.branch}).` : `Nothing is live on ${name}; ${pro.to.branch} is at ${sha7(pro.target.sha)}.`}`,
    }
  }

  if (notServed.length > 0) {
    const top = notServed[0]
    // After a rollback the branch still holds what was rolled away from: deploying it brings that deployment back.
    const liveCloud = live ? opts.cloud?.find((d) => d.id === live.id) : undefined
    const away =
      liveCloud?.type === 'rollback'
        ? opts.cloud
            ?.filter(
              (d) =>
                d.type !== 'rollback' &&
                d.number < liveCloud.number &&
                notServed.some((c) => sameCommit(c.sha, d.commit.sha)),
            )
            .sort((x, y) => y.number - x.number)[0]
        : undefined
    const rest = [files ? stays(files) : secrets ? null : 'nothing uncommitted in your folder', secrets]
      .filter(Boolean)
      .join(' · ')
    return {
      state: 'deploy',
      wait: true,
      primary: true,
      title: `${plural(notServed.length, 'commit')} on ${branch ?? 'your branch'} ${notServed.length === 1 ? "isn't" : "aren't"} on ${name}`,
      detail: `${sha7(top.sha)} ${top.message.split('\n')[0]}${rest ? ` · ${rest}` : ''}${away ? `. Deploying ${branch ?? 'the branch'} brings back deployment #${away.number}, which the rollback replaced.` : ''}`,
      action: { label: `Deploy to ${name}`, kind: 'check' },
    }
  }

  if (!live) {
    return {
      state: 'empty',
      wait: false,
      primary: false,
      title: `Nothing is live on ${name} yet`,
      detail: env?.production
        ? `It deploys when a pull request into ${env.branch} is merged.`
        : 'Deploying puts the first version live. It starts with the check.',
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }
  return {
    state: 'current',
    wait: false,
    primary: false,
    title: `Nothing new to deploy to ${name}`,
    detail: `${name} serves ${branch ?? 'your branch'}${p ? ` at ${sha7(p.checkout.head)}` : ''}, its newest commit.${files ? ` ${stays(files)}: commit to deploy ${files === 1 ? 'it' : 'them'}.` : ' Commit a change to deploy it.'}${secrets ? ` ${secrets}` : ''}`,
  }
}

/** Every bar of the environment's list, drawn to one scale (the Next card's too): the stages, the scale, and the time now. */
export function useBars(status: Status, envId: string) {
  const mine = status.deploys.filter((d) => d.environment_id === envId)
  const now = useNow(mine.some((d) => d.outcome === 'running') ? 1000 : 60_000)
  const usual = usualOf(wentLiveOf(mine))
  const parts = (d: Deploy) => barParts(d, usual, now)
  return {
    now,
    parts,
    scaleMs: barScale(mine.slice(0, LIST_SHOWN).map((d) => barTotal(parts(d)))),
  }
}

/** Each state's round icon, and the mark on it: a failed deployment's red, a held one's amber. */
const NEXT_ICON: Record<NextState, [LucideIcon, ('alert' | 'warn')?]> = {
  held: [CirclePause, 'warn'],
  running: [GitCommitHorizontal],
  you: [Info],
  agent: [Bot],
  passed: [CircleCheck],
  failed: [CircleX, 'alert'],
  blocked: [Ban],
  'pull-request': [GitPullRequest],
  deploy: [GitCommitHorizontal],
  promote: [GitMerge],
  elsewhere: [ArrowUp],
  empty: [Plus],
  current: [Check],
}

/** The next-action card: the title, one sentence, and one action or none. */
export function NextCard({
  host,
  status,
  envId,
  next,
  go,
  aside,
  buttons,
  children,
  again,
  label = 'Next',
}: {
  host: Host
  status: Status
  envId: string
  next: Next
  go: (r: Route) => void
  /** Beside the text, before the action: how the environment gets a deploy, when the strip has no room for it. */
  aside?: ReactNode
  /** Replaces the card's one action: a state with several (a failed deploy) or a write of its own (promote). */
  buttons?: ReactNode
  /** Below the text, the card's full width: what blocks a deploy. */
  children?: ReactNode
  /** A second, plain button that reads again what the card says, and when it was last read. */
  again?: Again
  /** A second card under the Next one is "Also". */
  label?: string
}) {
  const { call } = useActions(host)
  const bars = useBars(status, envId)
  const going = next.elsewhere ? status.deploys.find((d) => d.id === next.elsewhere?.deployId) : undefined
  const parts = going ? bars.parts(going) : []
  const left = barLeft(parts)
  const locked = useLocked(host, status)
  const act = next.action
  const blocked = locked && !!act && (act.kind === 'check' || next.state === 'passed' || next.state === 'held')
  const press = () => {
    if (act?.kind === 'go') return go(act.to)
    if (act?.kind !== 'check') return
    // The check runs on; the Deploy place shows it from the hub's `checking` count.
    // The compose file picked when the project was put on iii cloud, until a newer check answers it.
    void call('check', 'iii-cloud::check', retryPayload(host, status))
    go({ at: 'deploy', env: envId })
  }
  const variant = next.primary ? 'primary' : 'secondary'
  const stage = going ? going.stages.find((x) => x.status === 'in_progress' || x.status === 'running') : undefined
  const [Icon, mark] = NEXT_ICON[next.state]
  // Canvas Ov4: the header, then one row (a round icon, the title and its line, the buttons at the right).
  return (
    <section
      className="iii-cloud-next"
      aria-label={label}
      data-state={next.state}
      data-wait={next.wait ? '' : undefined}
      data-failed={next.state === 'failed' ? '' : undefined}
    >
      <PanelHeader className="iii-cloud-panel-head iii-cloud-next-head">
        <span className="iii-cloud-next-label">{label}</span>
        {again && !again.checking && (again.error || again.at) ? (
          <span className="iii-cloud-desc" role="status">
            {again.error
              ? `Couldn't check again: ${again.error.message || again.error.code}`
              : `Checked ${clock(again.at ?? '')}`}
          </span>
        ) : null}
        {again ? (
          <Button variant="secondary" size="sm" disabled={again.checking} onClick={again.refetch}>
            {again.checking ? 'Checking…' : 'Check again'}
          </Button>
        ) : null}
      </PanelHeader>
      <div className="iii-cloud-next-row">
        {next.elsewhere?.initial ? (
          <span className="iii-cloud-avatar" aria-hidden>
            {next.elsewhere.initial}
          </span>
        ) : (
          <span className="iii-cloud-next-icon" data-mark={mark} aria-hidden>
            <Icon />
          </span>
        )}
        <div className="iii-cloud-next-text">
          <h3 className="iii-cloud-next-title">{monoShas(next.title)}</h3>
          <p className="iii-cloud-desc">{monoShas(next.detail)}</p>
        </div>
        {aside ? <p className="iii-cloud-desc iii-cloud-next-aside">{aside}</p> : null}
        {blocked ? (
          <p className="iii-cloud-desc iii-cloud-next-aside" role="status">
            {LOCKED_WHY}
          </p>
        ) : null}
        {buttons ? (
          <div className="iii-cloud-next-actions">{buttons}</div>
        ) : act?.kind === 'link' ? (
          <Button variant={variant} asChild>
            <a href={act.href} target="_blank" rel="noreferrer">
              {act.label}
              <NewTabHint />
            </a>
          </Button>
        ) : act ? (
          <Button variant={variant} disabled={blocked} onClick={press}>
            {act.label}
          </Button>
        ) : null}
      </div>
      {going ? (
        <div className="iii-cloud-next-bar">
          <StageBar parts={parts} scaleMs={bars.scaleMs} size="card" label={`Stages of deployment #${going.number}`} />
          <span className="iii-cloud-mono iii-cloud-next-so">
            {took(bars.now - Date.parse(going.created_at))} so far
          </span>
          <span className="iii-cloud-desc">
            {stage
              ? `${DOING[stage.name] ?? cloudStageLabel(stage.name)}${stage.detail ? `, ${stage.detail.replace(/ ready$/, ' up')}` : ''}`
              : ''}
          </span>
          <span className="iii-cloud-desc iii-cloud-next-left">
            {left > 0 && parts.some((p) => p.state !== 'done')
              ? `about ${took(Math.max(10_000, Math.round(left / 10_000) * 10_000))} left`
              : ''}
          </span>
        </div>
      ) : null}
      {children ? <div className="iii-cloud-next-more">{children}</div> : null}
    </section>
  )
}

// ---- Live now ----

/** What serves the environment: iii cloud's current deployment, else the worker's newest ready one. */
export function servingOf(s: Status, envId: string, cloud: CloudDeployment[] | null | undefined) {
  const c = cloud?.find((d) => d.current)
  if (c)
    return {
      id: c.id,
      number: c.number,
      sha: c.commit.sha,
      message: c.commit.message ?? null,
      since: c.finished_at ?? c.created_at,
      rollbackOf: c.type === 'rollback' ? (c.rollback_of ?? null) : null,
    }
  const l = servingDeploy(s, envId)
  return l
    ? {
        id: l.id,
        number: l.number,
        sha: l.commit.sha,
        message: l.commit.message,
        since: l.finished_at ?? l.created_at,
        rollbackOf: null as string | null,
      }
    : null
}

/** "deployment #6, since 14:34", and for a rollback "#7, your rollback to #5, since 14:41". */
export function servingLine(
  s: Status,
  serving: NonNullable<ReturnType<typeof servingOf>>,
  feed: DeploymentList | null,
  members: Members | null,
): string {
  const since = `since ${when(serving.since)}`
  if (!serving.rollbackOf) return `deployment #${serving.number}, ${since}`
  const back =
    s.deploys.find((d) => d.id === serving.rollbackOf)?.number ??
    feed?.deployments.find((d) => d.id === serving.rollbackOf)?.number
  const by = deployOrigin(
    s,
    { id: serving.id, type: 'rollback' },
    feed?.deployments.find((d) => d.id === serving.id),
    members,
  ).by
  const whose = by === 'you' ? 'your' : by ? `${by}'s` : 'a'
  return `#${serving.number}, ${whose} rollback${back ? ` to #${back}` : ''}, ${since}`
}

/** How the environment gets a deploy, in two sentences (the strip's cell, or beside the Next card). */
export function deploysFrom(status: Status, env: { name: string; production: boolean; branch: string }) {
  const way = wayOf(status, env)
  // The board's words for an assisted deploy that is already on its branch; the other ways keep theirs.
  const board = way.way === 'assisted' && !way.own
  const value = way.way === 'assisted' ? 'a checked deploy' : 'a pull request'
  const detail =
    way.way === 'pull_request'
      ? `when one into ${status.pr?.base ?? env.branch} is merged`
      : way.own
        ? `the first one moves ${env.name} from ${env.branch} to its own branch, ${way.own}`
        : `to ${env.branch}; a push to it from anywhere else deploys without the check`
  return {
    value,
    detail,
    cell: board
      ? { value: 'This machine, after the check', detail: `a push to ${env.name}'s branch deploys without it` }
      : way.way === 'pull_request'
        ? { value: `A pull request into ${status.pr?.base ?? env.branch}`, detail: 'it deploys when it is merged' }
        : { value: cap(value), detail },
    aside: board
      ? ['Deploys from this machine, after the check.', `A push to ${env.name}'s branch deploys without it.`]
      : [`Deploys from ${value},`, `${detail}.`],
  }
}

/** The environment's reads that the strip and the side share, made once: health, machines, the logs' histogram. */
export function useEnvReads(host: Host, status: Status, envId: string, serving: boolean) {
  const health = useCloud<Health>(host, status, envId, serving ? '/health' : null)
  const machines = useCloud<Machines>(host, status, envId, serving ? '/machines' : null)
  const histogram = useCloud<LogHistogram>(host, status, envId, serving ? '/logs/histogram' : null)
  return { health, machines: machines.data, histogram: histogram.data }
}
export type EnvReads = ReturnType<typeof useEnvReads>

/**
 * Live now: one card of cells. Something serves: what, its health, its machines and its logs. Nothing does: how many
 * deploys there were, how the environment gets one, and its compose file.
 */
export function LiveNow({
  host,
  status,
  envId,
  feed,
  narrow,
  reads,
  go,
}: Pick<EnvTabProps, 'host' | 'status' | 'envId'> & {
  go: (r: Route) => void
  feed: { data: DeploymentList | null; error: WorkerError | null }
  /** A phone: one compact card (chip, address, what serves, how many workers are up). */
  narrow?: boolean
  reads: EnvReads
}) {
  const p = status.project
  const env = p?.environments.find((e) => e.id === envId)
  const serving = servingOf(status, envId, feed.data?.deployments)
  const health = reads.health
  const members = useMembers(host, status, feed.data)
  if (!env) return null
  // The worker names the compose file of the selected environment only.
  const manifest = p?.environment?.id === env.id ? p.environment.manifest : null
  const h = health.data ? healthOf(health.data, env.name) : null
  const from = deploysFrom(status, env)
  // The two sentences of the "Deploys from" cell; a phone's card says them in one line.
  const words = { value: from.value, detail: from.detail }
  if (narrow) {
    const live = liveOf(feed.data?.deployments, feed.data?.next_cursor)
    const url = p?.environment?.id === envId ? p.environment.url : null
    return (
      <Panel className="iii-cloud-panel iii-cloud-livecard" role="region" aria-label="Live now">
        <span className="iii-cloud-row">
          {live ? <StatePill state={live} /> : null}
          {url ? (
            <a className="iii-cloud-mono iii-cloud-url iii-cloud-link" href={url} target="_blank" rel="noreferrer">
              {url.replace(/^https?:\/\//, '')}
              <NewTabHint />
            </a>
          ) : null}
        </span>
        {feed.error ? (
          <ErrorPanel error={feed.error} />
        ) : !feed.data && !serving ? (
          <Skeleton className="iii-cloud-skeleton-row" />
        ) : serving ? (
          <>
            <span className="iii-cloud-text">
              <Mono>{sha7(serving.sha)}</Mono> {serving.message?.split('\n')[0] ?? ''}
            </span>
            <span className="iii-cloud-desc">
              deployment #{serving.number}, since {when(serving.since)}
              {h ? ` · ${h.text}` : ''}
            </span>
          </>
        ) : (
          <span className="iii-cloud-text">Nothing is live yet</span>
        )}
        <span className="iii-cloud-desc">{`Deploys from ${words.value}, ${words.detail}`}</span>
        {serving ? (
          <button
            type="button"
            className="iii-cloud-linkbtn"
            onClick={() => go({ at: 'logs', env: envId, level: 'warn' })}
          >
            Read the logs
          </button>
        ) : null}
      </Panel>
    )
  }
  // iii cloud's list when it is read (the worker's records keep the latest of the project only).
  const mine: { created_at: string }[] =
    feed.data?.deployments ?? status.deploys.filter((d) => d.environment_id === envId)
  const oldest = mine[mine.length - 1]
  const cells = serving
    ? 2 + (reads.machines?.groups.length ? 1 : 0) + (reads.histogram?.buckets.length ? 1 : 0)
    : 2 + (manifest ? 1 : 0)
  return (
    <Panel
      className="iii-cloud-panel iii-cloud-live"
      role="region"
      aria-label="Live now"
      style={{ '--iii-cloud-cells': cells } as CSSProperties}
    >
      <div className="iii-cloud-cell">
        <span className="iii-cloud-cell-label">Serving</span>
        {feed.error ? (
          <ErrorPanel error={feed.error} />
        ) : !feed.data && !serving ? (
          <Skeleton className="iii-cloud-skeleton-row" />
        ) : serving ? (
          <>
            <span className="iii-cloud-cell-value">
              <Mono>{sha7(serving.sha)}</Mono> {serving.message?.split('\n')[0] ?? ''}
            </span>
            <span className="iii-cloud-desc">{servingLine(status, serving, feed.data, members)}</span>
          </>
        ) : (
          <>
            <span className="iii-cloud-cell-value">Nothing is live yet</span>
            {oldest ? (
              <span className="iii-cloud-desc">{`${plural(mine.length, 'deploy')}${feed.data?.next_cursor ? ' or more' : ''} since ${when(oldest.created_at)}; none is live`}</span>
            ) : null}
          </>
        )}
      </div>
      {serving ? (
        <>
          <div className="iii-cloud-cell">
            <span className="iii-cloud-cell-label">Health</span>
            {health.error ? (
              <span className="iii-cloud-cell-value">iii cloud did not answer</span>
            ) : h && health.data ? (
              <>
                <span className="iii-cloud-cell-value">
                  {h.tone === 'ok' ? null : <Dot tone={h.tone} />} {h.text}
                </span>
                <span className="iii-cloud-desc">
                  {health.data.events
                    ? (() => {
                        const last = watchOf(health.data, serving.since).last
                        return last ? `last restart ${clock(last)}` : `no restart since ${clock(serving.since)}`
                      })()
                    : `checked ${clock(health.data.checked_at)}`}
                </span>
              </>
            ) : (
              <Skeleton className="iii-cloud-skeleton-row" />
            )}
          </div>
          <MachinesCell machines={reads.machines} />
          <LogsCell envId={envId} histogram={reads.histogram} go={go} />
        </>
      ) : (
        <>
          <div className="iii-cloud-cell">
            <span className="iii-cloud-cell-label">Deploys from</span>
            <span className="iii-cloud-cell-value">{from.cell.value}</span>
            <span className="iii-cloud-desc">{from.cell.detail}</span>
          </div>
          {manifest ? (
            <div className="iii-cloud-cell">
              <span className="iii-cloud-cell-label">Compose file</span>
              <span className="iii-cloud-cell-value">
                <Mono>{manifest}</Mono>
              </span>
            </div>
          ) : null}
        </>
      )}
    </Panel>
  )
}

// ---- the watch: the first 10 minutes of what went live ----

type Serving = NonNullable<ReturnType<typeof servingOf>>

/**
 * What iii cloud says about the serving deployment's workers for `WATCH_MS` after it went live. The machines come by
 * iii cloud's machines stream, pushed by the worker (a snapshot on every change); the health (restarts, crash loop)
 * is read once and again each time a snapshot arrives, and not at all after the window. The window's end is the one
 * clock here: it only decides what is shown, it reads nothing.
 */
export function useWatch(host: Host, status: Status, envId: string, serving: Serving | null) {
  const now = useNow(5000)
  const until = serving ? Date.parse(serving.since) + WATCH_MS : 0
  const open = !!serving && now < until
  const health = useCloud<Health>(host, status, envId, open ? '/health' : null)
  const read = useCloud<Machines>(host, status, envId, open ? '/machines' : null)
  const live = useMachinesStream(host, envId, open)
  const { refetch: readHealth } = health
  useEffect(() => {
    if (!live.snapshots) return
    const t = setTimeout(readHealth, 300)
    return () => clearTimeout(t)
  }, [live.snapshots, readHealth])
  const seen = serving ? watchOf(health.data, serving.since) : null
  return { open, now, until, serving, health: health.data, machines: live.machines ?? read.data, seen }
}
export type Watch = ReturnType<typeof useWatch>

const listOf = (names: string[]) => (names.length > 2 ? `${names.length} workers` : names.join(' and '))

/** The card at the top while a worker keeps restarting: what it is, and the two ways out. */
export function WatchWarn({
  host,
  status,
  envId,
  watch,
  target,
  onRollback,
  go,
}: {
  host: Host
  status: Status
  envId: string
  watch: Watch
  target: CloudDeployment | null
  onRollback: (to: CloudDeployment) => void
  go: (r: Route) => void
}) {
  const locked = useLocked(host, status)
  const { seen, serving, health } = watch
  if (!seen || !serving || !seen.names.length) return null
  const names = seen.names
  const one = names.length === 1
  const others = (health?.workers ?? []).filter((w) => !names.includes(w.worker) && w.ready).length
  const first = names[0]
  const why = seen.why(first) ?? `${plural(seen.count(first), 'restart')} since #${serving.number} went live.`
  const title = `${listOf(names)} ${one ? 'keeps' : 'keep'} restarting since #${serving.number} went live`
  const detail = `${why} Calls to ${listOf(names)} fail while ${one ? 'it restarts' : 'they restart'}${others ? `; the other ${plural(others, 'worker')} ${others === 1 ? 'is' : 'are'} fine` : ''}.`
  const fix = () => {
    const sentence = `${title} on ${status.project?.environments.find((e) => e.id === envId)?.name ?? 'the environment'}. ${why} Find the cause and fix it.`
    void handOff(host, status, 'deploy_fix', servingDeploy(status, envId) ?? undefined, undefined, sentence).then(
      (ok) => ok && go({ at: 'deploy', env: envId }),
    )
  }
  return (
    <section className="iii-cloud-warncard" aria-label="Next">
      <span className="iii-cloud-warncard-icon" aria-hidden>
        <TriangleAlert size={18} />
      </span>
      <div className="iii-cloud-next-text">
        <h3 className="iii-cloud-warncard-title">{title}</h3>
        <p className="iii-cloud-desc iii-cloud-warncard-detail">{detail}</p>
      </div>
      <Button variant="secondary" disabled={locked || !host.chat?.compose} onClick={fix}>
        {sendLabel(status, 'deploy_fix', 'Fix with your agent')}
      </Button>
      {locked ? (
        <p className="iii-cloud-desc iii-cloud-warncard-detail" role="status">
          {LOCKED_WHY}
        </p>
      ) : null}
      {target ? (
        <Button variant="primary" disabled={locked} onClick={() => onRollback(target)}>
          <RotateCcw size={16} aria-hidden />
          {`Roll back to #${target.number}`}
        </Button>
      ) : null}
    </section>
  )
}

/** "Watching #6 for its first 10 minutes": the timeline with a mark at each restart, and the workers by group. */
export function WatchPanel({ watch }: { watch: Watch }) {
  const { serving, seen, now, until, machines, health } = watch
  if (!serving || !seen) return null
  const since = Date.parse(serving.since)
  const at = (t: number) => `${Math.max(0, Math.min(100, ((t - since) / WATCH_MS) * 100)).toFixed(1)}%`
  const marks = seen.marks.map((m) => ({ ...m, left: at(Date.parse(m.at)) }))
  const nowAt = at(now)
  const left = Math.max(1, Math.ceil((until - now) / 60_000))
  const tile = (w: string) => {
    const state = health?.workers?.find((x) => x.worker === w)
    const n = seen.count(w)
    return { name: w, restarts: n, bad: seen.names.includes(w) || state?.ready === false }
  }
  // The machines say what runs where; before they answer, the health's own groups stand in.
  const groups = machines
    ? machines.groups
        .filter((g) => g.current_workers?.length)
        .map((g) => ({
          name: g.name,
          machines: g.replicas.current,
          size: g.effective_size ?? g.size,
          workers: g.current_workers ?? [],
        }))
    : [...new Set((health?.workers ?? []).map((w) => w.group ?? ''))].map((g) => ({
        name: g,
        machines: null as number | null,
        size: null as string | null,
        workers: (health?.workers ?? []).filter((w) => (w.group ?? '') === g).map((w) => w.worker),
      }))
  return (
    <Section
      title={`Watching #${serving.number} for its first 10 minutes`}
      flush
      note={`${seen.marks.length ? plural(seen.marks.length, 'restart') : 'No restarts'} so far · ${left} min left`}
    >
      <div className="iii-cloud-watch-line">
        <div className="iii-cloud-watch-track">
          {marks.map((m) => (
            <span key={m.at} className="iii-cloud-watch-time" style={{ left: m.left }}>
              {clock(m.at)}
            </span>
          ))}
          <span className="iii-cloud-watch-rail" />
          <span className="iii-cloud-watch-done" style={{ width: nowAt }} />
          <span className="iii-cloud-watch-live" />
          {marks.map((m) => (
            <span
              key={m.at}
              className="iii-cloud-watch-mark"
              style={{ left: m.left }}
              title={`${m.worker} restarted`}
            />
          ))}
          <span className="iii-cloud-watch-now" style={{ left: nowAt }} />
          <span className="iii-cloud-watch-time iii-cloud-watch-low" style={{ left: 0, transform: 'none' }}>
            {clock(serving.since)} live
          </span>
          {/* "now" sits on the row above the rail, so it never meets "live" or the end time; at an edge it stays inside. */}
          <span
            className="iii-cloud-watch-time iii-cloud-watch-low"
            data-now=""
            style={{
              left: nowAt,
              ...(parseFloat(nowAt) < 8
                ? { transform: 'none' }
                : parseFloat(nowAt) > 92
                  ? { transform: 'translateX(-100%)' }
                  : {}),
            }}
          >
            now {clock(new Date(now).toISOString())}
          </span>
          <span
            className="iii-cloud-watch-time iii-cloud-watch-low"
            style={{ right: 0, left: 'auto', transform: 'none' }}
          >
            {clock(new Date(until).toISOString())}
          </span>
        </div>
      </div>
      <div className="iii-cloud-watch-groups">
        {groups.map((g) => (
          <div key={g.name} className="iii-cloud-watch-group">
            <span className="iii-cloud-desc">
              <span className="iii-cloud-watch-gname">{g.name}</span>
              {g.machines != null
                ? ` · ${plural(g.machines, 'machine')}${g.size && g.workers.some((w) => seen.names.includes(w)) ? `, ${SIZE_MEMORY[g.size] ?? g.size}` : ''}`
                : ''}
            </span>
            <div className="iii-cloud-watch-tiles">
              {g.workers.map(tile).map((t) => (
                <span key={t.name} className="iii-cloud-watch-tile" data-bad={t.bad || undefined}>
                  <Dot tone={t.bad ? 'warn' : 'ok'} />
                  <span className="iii-cloud-mono">{t.name}</span>
                  {t.restarts ? <span className="iii-cloud-watch-n">{plural(t.restarts, 'restart')}</span> : null}
                </span>
              ))}
            </div>
          </div>
        ))}
      </div>
    </Section>
  )
}
