import type { Host } from '@iii-dev/console-ui'
import { Button, Eyebrow, PanelHeader } from '@iii-dev/console-ui'
import { Rocket, RotateCcw, TriangleAlert } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { AutoButton, PUBLISH, PublishButton } from './AutoButton'
import { useCloud } from './api'
import { clock } from './asked'
import { retryPayload } from './CheckStage'
import * as cl from './cloud'
import { aheadOf, leavesOut, sameCommit, yours } from './commits'
import type { Again } from './EnvSide'
import { FixButton } from './FailureCard'
import { needsYou, valuesLine } from './findings'
import type { FixWaits } from './fixWaits'
import { useMachinesStream } from './follow'
import { handOff } from './handoff'
import { LOCKED_WHY, useActions, useLocked } from './hub'
import { type IdeContext, OpenInIde } from './ide'
import { useNext } from './miniState'
import {
  agentAsks,
  agentOn,
  agentWorking,
  barLeft,
  barParts,
  barPartsOfCloud,
  barTotal,
  cap,
  chatDidntStart,
  cloudStageLabel,
  composeFile,
  DOING,
  deployOrigin,
  draftFirst,
  envPageUrl,
  failedStage,
  failureWords,
  healthNow,
  heldCall,
  isFailedDeploy,
  LIST_SHOWN,
  minutesLabel,
  needsAction,
  planHeld,
  plural,
  projectName,
  promotedBy,
  publishAllows,
  roleOf,
  sendingTo,
  sendLabel,
  servingDeploy,
  sha7,
  sourceLabel,
  type Tone,
  took,
  unsent,
  usualOf,
  WATCH_MS,
  waitsFor,
  wantsTo,
  watchOf,
  wentLiveOf,
  wentUp,
  when,
  workingOnIds,
} from './model'
import { openDeploy } from './openDeploy'
import {
  Dot,
  Mono,
  monoShas,
  NewTabHint,
  PressNote,
  SectionCard as Section,
  StatePill,
  secretsNote,
  uncommittedCount,
  useNow,
} from './parts'
import type { Route } from './route'
import { barScale, StageBar } from './StageBar'
import type {
  CloudCommit,
  CloudDeployment,
  CloudPlan,
  CommitLine,
  Deploy,
  DeploymentList,
  Health,
  LogHistogram,
  Machines,
  Members,
  PlanIssue,
  Status,
  Values,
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

// ---- the next-action card ----

/** What the card at the top of an environment says, one at a time. */
export type NextState =
  | 'held'
  | 'running'
  | 'fix'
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
  /** The commits of the person's folder go to production (`PublishButton`). */
  | { label: string; kind: 'publish' }

/** What a promotion carries: the environment it comes from, its serving deployment and the commits the target lacks. */
export type Promote = {
  from: { id: string; name: string; branch: string }
  to: { id: string; name: string; branch: string }
  serving: { number: number; sha: string; since: string }
  /** The target's serving deployment. */
  /** What production serves, or while nothing does (`number` null) the head of its branch. */
  target: { number: number | null; sha: string }
  commits: CloudCommit[]
  /** The person's commits that only their folder has: not on the branch of `from`, so the pull request goes without them. */
  leaves: CommitLine[]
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
  /** A command the person runs in their folder, after the sentence. */
  run?: string
  action?: NextButton
  /** `failed`: the deployment whose actions the card offers (logs, retry, the agent). */
  deployId?: string
  /** `promote`: what the environment would take from the other, for the button and the list under it. */
  promote?: Promote
  /** `deploy`: the folder has uncommitted changes the sentence counts; the IDE shows them. */
  ide?: IdeContext
  /** `empty`, a new environment before its first check (canvas Ov18): "Do it for me" stands beside "Check now". */
  first?: boolean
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
    action: { label: 'Fix with your agent', kind: 'check' },
  }
}

/** The newest deployment, when it failed. */
const failedOf = (mine: Deploy[]) => (mine[0] && isFailedDeploy(mine[0]) ? mine[0] : null)

/** The number of the deployment that serves the environment. */
const servesNumber = (mine: Deploy[], opts: { live?: { id: string } | null; cloud?: CloudDeployment[] | null }) =>
  opts.live
    ? (mine.find((d) => d.id === opts.live?.id)?.number ?? opts.cloud?.find((d) => d.id === opts.live?.id)?.number)
    : null

/** The newest deployment of `envId` failed: what is said of it, whatever else is next. Null when the folder moved past it. */
export function failedNext(
  s: Status,
  envId: string,
  opts: { live?: { id: string } | null; cloud?: CloudDeployment[] | null },
): Next | null {
  const mine = s.deploys.filter((d) => d.environment_id === envId)
  const failed = failedOf(mine)
  // The folder moved past the failure only when the failed commit is in the list and is not its newest entry; a commit
  // that isn't there (the agent's fix branch, a teammate's push) is still the newest failure.
  const notServed = s.project?.checkout.not_served ?? []
  if (!failed || notServed.findIndex((x) => sameCommit(x.sha, failed.commit.sha)) > 0) return null
  const name = s.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const liveNumber = servesNumber(mine, opts)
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

/** A deploy that was pressed, until its deployment is this worker's by the record. */
const sendingNext = (commit: string, name: string, serves: string | null): Next => ({
  state: 'running',
  wait: false,
  primary: false,
  title: 'Deploying…',
  detail: `Sending ${sha7(commit)} to ${name}.${serves ? ` ${serves} until it's live.` : ''} Nothing to do: you can leave this screen.`,
})

/** For how long what was sent is still said to be, once nothing says that it is being sent. */
const SENT_FOR = 15_000

/**
 * The commit that goes to `envId`, and for a moment after it was last said to go: its deployment is listed, as a push
 * of nobody's, before it is known to be of that press, and a status read a little earlier knows of neither (D-318).
 */
export function useSent(status: Status, envId: string, fix: FixWaits | null): string | null {
  const going = sendingTo(status, envId) ?? (fix?.going ? fix.commit : null)
  const [last, setLast] = useState<{ envId: string; commit: string } | null>(null)
  useEffect(() => {
    if (going) return setLast({ envId, commit: going })
    const t = setTimeout(() => setLast(null), SENT_FOR)
    return () => clearTimeout(t)
  }, [envId, going])
  return going ?? (last?.envId === envId ? last.commit : null)
}

/** Of `commits`, those that what serves `envId` took: its check has them, whatever the folder was last read to lack. */
function tookLive(s: Status, envId: string, live: string | undefined, commits: CommitLine[]): CommitLine[] {
  const c = s.check?.environment_id === envId ? s.check : null
  if (!c || !live || s.deploys.find((d) => d.id === live)?.check_id !== c.id) return []
  // One that the agent brought has its own identifier in `unsent`.
  const has = [c.commit, ...[...(c.commits ?? []), ...(c.unsent ?? [])].map((x) => x.sha)]
  return commits.filter((x) => has.some((sha) => sameCommit(sha, x.sha)))
}

/**
 * The one thing to do next in the selected environment `envId`, the first that holds, in this order:
 *  1. held: a deployment iii cloud holds for the person's approval
 *  2. running: a deployment is going (`elsewhere` when a push from another machine started it)
 *  2a. a deploy was pressed and its deployment is not there yet: also `running`
 *  2b. fix: a fix, or commits of the person's, is checked and waits to go live: the item of Needs you, in its words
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
    /** What waits in Needs you to go live here. */
    fix?: FixWaits | null
    /** The commit of a deploy that was pressed a moment ago (`useSent`). */
    sent?: string | null
  } = {},
): Next {
  const now = opts.now ?? Date.now()
  const p = s.project
  const env = p?.environments.find((e) => e.id === envId)
  const name = env?.name ?? 'this environment'
  const mine = s.deploys.filter((d) => d.environment_id === envId)
  const live = opts.live ?? null
  const liveNumber = servesNumber(mine, opts)
  const serves = liveNumber ? `${name} serves #${liveNumber}` : null

  const held = mine.find(needsAction)
  if (held) {
    return {
      state: 'held',
      wait: true,
      primary: true,
      title: planHeld(held) ? `Deployment #${held.number} can't start` : `Deployment #${held.number} needs your action`,
      detail: `${planHeld(held) ? "iii cloud's plan blocks it: a fixed commit replaces it." : 'iii cloud holds it until you approve what it would change.'}${serves ? ` ${serves} until then.` : ''}`,
      action: { label: 'Review it', kind: 'go', to: openDeploy(held) },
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
    // The merge of the person's own press, before the worker has it as its own; somebody else's push is said at once.
    const mineToo = !o.by || o.by === 'you'
    if (o.from === 'push' && opts.sent && mineToo) return sendingNext(opts.sent, name, serves)
    if (o.from === 'push') {
      const said = running.commit.message?.split('\n')[0]
      const takes = promotedBy(s, running)
      const who = o.by === 'you' ? 'You' : (o.by ?? 'Someone')
      return {
        state: 'elsewhere',
        wait: true,
        primary: true,
        title: takes
          ? `${who} merged pull request #${takes.pr}, which takes ${takes.from} to ${name}`
          : `${who} pushed to ${name}'s branch, and it's deploying without a check`,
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
      detail: `${o.checked ? 'Checked here and passed. ' : ''}Nothing to do: you can leave this screen, this page tells you when it's live.`,
      action: {
        label: 'Follow',
        kind: 'go',
        to: { at: 'deploy', env: envId, deploy: running.id },
      },
    }
  }

  // Sent, from here or from Needs you, and its deployment isn't in the list yet: nothing offers it again (D-169).
  const sending = sendingTo(s, envId) ?? (opts.fix?.going ? opts.fix.commit : null)
  if (sending) return sendingNext(sending, name, serves)

  const c = s.check?.environment_id === envId ? s.check : null
  const left = leavesOut(s, c)
  if (opts.fix) {
    // The item says what stays behind by itself (D-261). When it doesn't, as in a refusal, the check on this page
    // knows it, and only when the fix is that one.
    const said = opts.fix.detail.includes('Leaves out')
    const its = left && !said && c && sameCommit(c.commit, opts.fix.commit) ? ` ${left}.` : ''
    return { state: 'fix', wait: true, primary: true, title: opts.fix.title, detail: `${opts.fix.detail}${its}` }
  }

  const branch = p ? sourceLabel(s, name) : null
  // The same list the Deploy screen's title counts.
  const you = c && !c.ready && c.run?.status !== 'running' ? needsYou(s, opts.values ?? null) : null
  const n = you?.count ?? 0
  // Only an agent that works is "fixing": a waiting, stalled or asking one still keeps its `working_on` ids.
  const a = agentWorking(s) && !s.agent?.unreachable ? s.agent : null
  const waiting = s.agent?.state === 'waiting' ? s.agent : null
  const fixing = workingOnIds(s).size
  if (you && n) {
    const first =
      you.items[0]?.title ??
      (you.decide[0]
        ? `${name}'s ${you.decide[0].setting} was changed in iii cloud's website`
        : you.values.length
          ? valuesLine(you)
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
  // Its call is held: the button beside this is the agent's window, which takes the answer on this page.
  const call = heldCall(s.agent)
  if (call)
    return {
      state: 'you',
      wait: true,
      primary: true,
      title: 'Your agent waits for your OK',
      detail: `It ${wantsTo(call)}.`,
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
    // An ended turn that left the agent observing is not work: say what it waits for, and that the chat or a new check moves it.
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
    const ran = a ? now - Date.parse(a.started_at) : 0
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
        ? `Working ${ran < 60_000 ? '' : `${minutesLabel(ran)} `}in a separate copy. The check runs again when it commits.`
        : 'It runs on this machine. Open it to follow.',
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }

  const failed = failedOf(mine)
  // A stale check is refused by Deploy: the next state applies instead.
  if (
    c?.ready &&
    !wentUp(s, c) &&
    !s.check_stale &&
    !s.check_values_changed &&
    !(live && sameCommit(live.sha, c.commit)) &&
    !(failed && sameCommit(failed.commit.sha, c.commit))
  ) {
    const commits = c.commits?.length ?? 0
    const made = c.plan.confirmations.resources.length
    const facts = [commits ? plural(commits, 'commit') : null, made ? `${plural(made, 'new resource')}` : null]
    return {
      state: 'passed',
      wait: true,
      primary: true,
      title: `${sha7(c.commit)} passed the check at ${when(c.checked_at)}`,
      detail: `${facts.filter(Boolean).join(', ')}${facts.some(Boolean) ? '. ' : ''}${left ? `${left}. ` : ''}It waits for you.`,
      action: { label: 'Review and deploy', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }

  const files = uncommittedCount(p?.checkout.changed_files ?? [])
  // Secret-like files stay on this machine: counted apart, by number only.
  const secrets = secretsNote(p?.checkout.changed_files ?? [])
  const listed = p?.checkout.not_served ?? []
  // The folder is read after the deployment ends: until then it lacks what has just gone live.
  const justLive = tookLive(s, envId, live?.id, listed)
  const notServed = listed.filter((x) => !justLive.includes(x))
  const failure = failedNext(s, envId, opts)
  if (failure) return failure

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
    const stay = yours(pro.leaves)
    return {
      state: 'promote',
      wait: true,
      primary: true,
      promote: pro,
      title: `${pro.from.name} has ${plural(pro.commits.length, 'commit')} ${name} doesn't`,
      detail: `${pro.from.name} serves #${pro.serving.number} (${sha7(pro.serving.sha)}) and has run it for ${ran >= 3_600_000 ? `${Math.round(ran / 3_600_000)} h` : minutesLabel(ran)}${clean}. ${pro.target.number ? `${name} serves #${pro.target.number} (${sha7(pro.target.sha)}, ${pro.to.branch}).` : `Nothing is live on ${name}; ${pro.to.branch} is at ${sha7(pro.target.sha)}.`}${stay ? ` Leaves out ${stay}.` : ''}`,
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
                notServed.some((c) => sameCommit(c.sha, d.commit?.sha ?? '')),
            )
            .sort((x, y) => y.number - x.number)[0]
        : undefined
    const rest = [files ? stays(files) : secrets ? null : 'nothing uncommitted in your folder', secrets]
      .filter(Boolean)
      .join(' · ')
    const [it, one] = notServed.length === 1 ? ['it', true] : ['them', false]
    const title = `${plural(notServed.length, 'commit')} on ${branch ?? 'your branch'} ${one ? "isn't" : "aren't"} on ${name} · ${sha7(top.sha)} ${top.message.split('\n')[0]}`
    // A check of production is of what its branch has: it takes nothing from the folder, and ends on what is live.
    if (env?.production && aheadOf(s, envId))
      return {
        state: 'deploy',
        wait: true,
        primary: true,
        title,
        detail: `${publishAllows(it)}${files || secrets ? ` ${cap(rest)}.` : ''}`,
        action: { label: PUBLISH, kind: 'publish' },
        ...(files && p ? { ide: { type: 'source-control', cwd: p.path } as const } : {}),
      }
    return {
      state: 'deploy',
      wait: true,
      primary: true,
      title,
      detail: `${rest ? `${cap(rest)}. ` : ''}The check runs it here first, the way iii cloud will.${away ? ` Deploying ${branch ?? 'the branch'} brings back deployment #${away.number}, which the rollback replaced.` : ''}`,
      action: { label: `Deploy to ${name}`, kind: 'check' },
      ...(files && p ? { ide: { type: 'source-control', cwd: p.path } as const } : {}),
    }
  }

  const inOwn = !!live && justLive.some((x) => sameCommit(x.sha, live.sha))
  const another = [...(inOwn ? [] : justLive), ...(p?.checkout.live_as_another ?? [])]
  if (live && another.length) {
    // The folder's own way back to GitHub, whatever its `pull` is set to: a rebase would stop at commits of the same line.
    const one = another.length === 1
    return {
      state: 'current',
      wait: false,
      primary: false,
      title: `Your ${one ? 'commit is' : `${another.length} commits are`} live${liveNumber ? ` in #${liveNumber}` : ''}`,
      detail: `${name} serves ${one ? `“${another[0].message}”` : 'them'} in ${sha7(live.sha)}, a commit from GitHub that your folder doesn't have yet. To bring it, run this there: `,
      run: `git pull --no-rebase origin ${env?.branch ?? 'main'}`,
    }
  }

  if (!live && !c && env && !env.production && !mine.length && !opts.cloud?.length) {
    // Nothing deployed, nothing checked (a branch with commits to deploy was the case above): the first check is next.
    return {
      state: 'empty',
      first: true,
      wait: true,
      primary: true,
      title: `Check ${projectName(s)} before its first deploy`,
      detail: `The check reads ${composeFile(p?.environment?.id === envId ? p.environment.manifest : null)}, the values it needs and the build, the way iii cloud runs it. A few minutes the first time.`,
      action: { label: 'Check now', kind: 'check' },
    }
  }
  if (!live) {
    return {
      state: 'empty',
      wait: false,
      primary: false,
      title: `Nothing is live on ${name} yet`,
      detail: env?.production
        ? s.pr?.state === 'OPEN'
          ? `It deploys when a pull request into ${env.branch} is merged.`
          : `Nothing is waiting to be merged into ${env.branch}. Check it, then deploy what it holds.`
        : 'Deploying puts the first version live. It starts with the check.',
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: envId } },
    }
  }
  // What is live here has production ahead of it: that page takes it as a pull request; a project without one adds it
  // in iii cloud's website (a new environment here is never production).
  const prod = p?.environments.find((e) => e.production)
  const add = prod ? null : envPageUrl(s, 'new-environment', env?.name)
  const later: { line: string; action: Next['action'] } | null =
    !env || env.production
      ? null
      : prod
        ? sameCommit(servingDeploy(s, prod.id)?.commit.sha ?? '', live.sha)
          ? null
          : {
              line: '',
              action: { label: `Go to ${prod.name}`, kind: 'go', to: { at: 'env', env: prod.id } },
            }
        : add
          ? {
              line: ' Production comes next: add it in iii cloud, and what is live here goes there as a pull request.',
              action: { label: 'Add production', kind: 'link', href: add },
            }
          : null
  return {
    state: 'current',
    wait: false,
    primary: false,
    title: `Nothing new to deploy to ${name}`,
    // What serves is the live commit, on the branch it was deployed to (an assisted deploy: the agent's copy), never the
    // person's checkout: that is named only when the live commit is that very one.
    detail: `${
      p && sameCommit(live.sha, p.checkout.head)
        ? `${name} serves ${branch ?? 'your branch'} at ${sha7(p.checkout.head)}, its newest commit.`
        : `${name} serves ${sha7(live.sha)} on ${opts.cloud?.find((d) => d.id === live.id)?.commit?.branch ?? env?.branch ?? `${name}'s branch`}.`
    }${files ? ` ${stays(files)}: commit to deploy ${files === 1 ? 'it' : 'them'}.` : ' Commit a change to deploy it.'}${secrets ? ` ${secrets}` : ''}${later?.line ?? ''}`,
    ...(later ? { action: later.action } : {}),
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
    cloudParts: (c: CloudDeployment) => barPartsOfCloud(c, usual, now),
    scaleMs: barScale(mine.slice(0, LIST_SHOWN).map((d) => barTotal(parts(d)))),
  }
}

/** The dot each state wears on the Next panel: what it waits for is amber, a failure red, a deploy going blue. */
const NEXT_TONE: Record<NextState, cl.CloudTone> = {
  held: 'warn',
  running: 'info',
  fix: 'warn',
  you: 'warn',
  agent: 'info',
  passed: 'ok',
  failed: 'alert',
  blocked: 'alert',
  'pull-request': 'info',
  deploy: 'info',
  promote: 'info',
  elsewhere: 'info',
  empty: 'idle',
  current: 'ok',
}

/** The states whose primary action ships something: it carries the rocket (canvas b03). */
const RUNS = new Set<Next['state']>(['passed', 'deploy', 'promote'])

/** The next-action card: the title, one sentence, and one action or none. */
export function NextCard({
  host,
  status,
  envId,
  next,
  go,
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
  // "Fix with your agent": with no automatic fix, nothing asks it but this hand-off of the check's problems.
  const fixes = act?.kind === 'check' && next.state === 'blocked' && !status.auto_fix
  const press = () => {
    if (act?.kind === 'go') return go(act.to)
    if (act?.kind !== 'check') return
    if (fixes) {
      void handOff(host, status, 'ready', undefined, undefined, undefined, { pressed: true }).then(
        (ok) => ok && go({ at: 'deploy', env: envId }),
      )
      return
    }
    // The check runs on; the Deploy place shows it from the hub's `checking` count.
    // The compose file picked when the project was put on iii cloud, until a newer check answers it.
    void call('check', 'iii-cloud::check', retryPayload(host, status))
    go({ at: 'deploy', env: envId })
  }
  const variant = next.primary ? 'primary' : 'ghost'
  // "Do it for me" in the states of the Next card with something to do (it says "Your agent is on it" while one is at
  // work). With nothing new to deploy it has only what an agent already left; a failed deployment has "Fix with your
  // agent" instead (FailedActions), and what waits in Needs you its own button; the "Also" card only shows what else
  // blocks.
  const leaves = useNext()
  const idle = next.state === 'current' && !leaves
  // Nothing is asked of the person while it goes: only an agent at work, or what one left, has its button.
  const onItsWay = next.state === 'running' && !(act && (leaves || agentOn(status) || unsent(status.agent)))
  // While a message waits to be sent, the check's own button is the way to it; and publishing is all of the way already.
  const sameWay = (fixes && draftFirst(status, 'ready')) || act?.kind === 'publish'
  const auto =
    label === 'Next' && !idle && !onItsWay && !sameWay && !['failed', 'fix'].includes(next.state) ? (
      <AutoButton host={host} status={status} />
    ) : null
  const stage = going ? going.stages.find((x) => x.status === 'in_progress' || x.status === 'running') : undefined
  // Canvas b03: the header band, then one row (a state dot, the title and its line, the buttons at the right).
  return (
    <section
      className="iii-cloud-next"
      aria-label={label}
      data-state={next.state}
      data-wait={next.wait ? '' : undefined}
      data-failed={next.state === 'failed' ? '' : undefined}
      data-first={next.first ? '' : undefined}
    >
      <PanelHeader className="iii-cloud-panel-head iii-cloud-next-head">
        <Eyebrow className="iii-cloud-next-label">{label}</Eyebrow>
        {again && !again.checking && (again.error || again.at) ? (
          <span className="iii-cloud-desc" role="status">
            {again.error
              ? `Couldn't check again: ${again.error.message || again.error.code}`
              : `Checked ${clock(again.at ?? '')}`}
          </span>
        ) : null}
        {label === 'Next' && status.refreshed_at ? (
          <span className="iii-cloud-desc">{`as of ${clock(status.refreshed_at)}`}</span>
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
          <cl.Dot tone={next.first ? 'info' : NEXT_TONE[next.state]} />
        )}
        <div className="iii-cloud-next-text">
          <h3 className="iii-cloud-next-title">{monoShas(next.title)}</h3>
          <p
            className={`iii-cloud-desc${next.promote || next.run || act?.kind === 'publish' ? '' : ' iii-cloud-clamp4'}`}
            title={`${next.detail}${next.run ?? ''}`}
          >
            {monoShas(next.detail)}
            {next.run ? <Mono>{next.run}</Mono> : null}
          </p>
          {fixes && !buttons ? <PressNote host={host} status={status} kind="ready" envId={envId} /> : null}
          <OpenInIde host={host} context={next.ide ?? null} what="the uncommitted changes" />
        </div>
        {blocked ? (
          <p className="iii-cloud-desc iii-cloud-next-aside" role="status">
            {LOCKED_WHY}
          </p>
        ) : null}
        {buttons || act || auto ? (
          <div className="iii-cloud-next-actions" data-auto={auto ? '' : undefined}>
            {auto}
            {buttons ??
              (act?.kind === 'publish' ? (
                <PublishButton host={host} status={status} size="sm" />
              ) : act?.kind === 'link' ? (
                <Button variant={variant} size="sm" asChild>
                  <a href={act.href} target="_blank" rel="noreferrer">
                    {act.label}
                    <NewTabHint />
                  </a>
                </Button>
              ) : act ? (
                <Button variant={variant} size="sm" disabled={blocked} onClick={press}>
                  {RUNS.has(next.state) ? <Rocket aria-hidden /> : null}
                  {fixes ? sendLabel(status, 'ready', act.label) : act.label}
                </Button>
              ) : null)}
          </div>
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

/**
 * What serves the environment: iii cloud's current deployment, else the worker's newest ready one. The worker follows a
 * deployment and says it is live before the list is read again: until then that one serves, not the one it replaced.
 */
export function servingOf(s: Status, envId: string, cloud: CloudDeployment[] | null | undefined) {
  const c = cloud?.find((d) => d.current)
  const l = servingDeploy(s, envId)
  const listed = cloud?.find((d) => d.id === l?.id)
  if (c && !(l && l.number > c.number && !listed?.finished_at))
    return {
      id: c.id,
      number: c.number,
      sha: c.commit?.sha ?? '',
      message: c.commit?.message ?? null,
      since: c.finished_at ?? c.created_at,
      rollbackOf: c.type === 'rollback' ? (c.rollback_of ?? null) : null,
    }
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

/** The environment's reads that the strip and the side share, made once: health, machines, the logs' histogram. */
export function useEnvReads(host: Host, status: Status, envId: string, serving: boolean, logs = serving) {
  const health = useCloud<Health>(host, status, envId, serving ? '/health' : null)
  const machines = useCloud<Machines>(host, status, envId, serving ? '/machines' : null)
  const histogram = useCloud<LogHistogram>(host, status, envId, logs ? '/logs/histogram' : null)
  return { health, machines: machines.data, histogram: histogram.data }
}

// ---- the watch: the first 10 minutes of what went live ----

type Serving = NonNullable<ReturnType<typeof servingOf>>

/**
 * What iii cloud says about the serving deployment's workers for `WATCH_MS` after it went live. The machines come by
 * iii cloud's machines stream, pushed by the worker (a snapshot on every change); the health (restarts, crash loop)
 * is read once and again each time a snapshot arrives, and not at all after the window. The clock here decides what is
 * shown, and reads only until iii cloud has looked at what went live (`healthNow`).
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
  // iii cloud looks at it some seconds after it went live, and no snapshot says so.
  const unseen = open && !!health.data && !healthNow(health.data, serving?.since)
  useEffect(() => {
    if (unseen) readHealth()
  }, [unseen, now, readHealth])
  const seen = serving ? watchOf(health.data, serving.since) : null
  // `healthError` and `readHealth`: Manage says a health read that failed, not "no workers".
  return {
    open,
    now,
    until,
    serving,
    health: health.data,
    healthError: health.error,
    readHealth,
    machines: live.machines ?? read.data,
    seen,
  }
}
export type Watch = ReturnType<typeof useWatch>

/**
 * A worker that keeps restarting outside the watch window: only iii cloud's own word for it (a crash loop in its
 * health) counts, as the 10-minute window's "twice since it went live" does not apply any more.
 */
export function crashLoopOf(health: Health | null | undefined, since: string): Watch['seen'] {
  if (!health) return null
  const seen = watchOf(health, since)
  const looping = (health.workers ?? []).filter((w) => w.crashloop).map((w) => w.worker)
  return { ...seen, names: seen.names.filter((n) => looping.includes(n)) }
}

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
  const sentence = `${title} on ${status.project?.environments.find((e) => e.id === envId)?.name ?? 'the environment'}. ${why} Find the cause and fix it.`
  return (
    <section className="iii-cloud-warncard" aria-label="Next">
      <span className="iii-cloud-warncard-icon" aria-hidden>
        <TriangleAlert size={18} />
      </span>
      <div className="iii-cloud-next-text">
        <h3 className="iii-cloud-warncard-title">{title}</h3>
        <p className="iii-cloud-desc iii-cloud-warncard-detail">{detail}</p>
      </div>
      <FixButton
        host={host}
        status={status}
        live={{ env: envId, worker: first }}
        text={sentence}
        variant="secondary"
        disabled={locked}
        to={{ at: 'deploy', env: envId }}
        go={go}
        note={false}
      />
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

/**
 * "Watching #6 for its first 10 minutes" as one strip in the deployment card: the window as a thin bar with a mark at
 * each restart, and only the workers that restarted (the Workers panel lists the rest).
 */
export function WatchStrip({ watch }: { watch: Watch }) {
  const { serving, seen, now, until } = watch
  if (!serving || !seen) return null
  const since = Date.parse(serving.since)
  const at = (t: number) => `${Math.max(0, Math.min(100, ((t - since) / WATCH_MS) * 100)).toFixed(1)}%`
  const title = `Watching #${serving.number} for its first 10 minutes`
  const left = Math.max(1, Math.ceil((until - now) / 60_000))
  // Quiet, in the deployment's tile: a hairline bar with a mark at each restart, one faint line, who restarted.
  return (
    <section className="iii-cloud-watch" aria-label={title}>
      <span
        className="iii-cloud-watch-bar"
        title={`${clock(serving.since)} live, ${clock(new Date(until).toISOString())} the end`}
      >
        <span className="iii-cloud-watch-done" style={{ width: at(now) }} />
        {seen.marks.map((m) => (
          <span
            key={m.at}
            className="iii-cloud-watch-mark"
            style={{ left: at(Date.parse(m.at)) }}
            title={`${m.worker} restarted at ${clock(m.at)}`}
          />
        ))}
      </span>
      <span className="iii-cloud-desc">
        {`Watching its first 10 minutes · ${seen.marks.length ? plural(seen.marks.length, 'restart') : 'no restarts'} · ${left} min left`}
      </span>
      {seen.names.length ? (
        <ul className="iii-cloud-wchips">
          {seen.names.map((n) => (
            <li key={n} className="iii-cloud-wchip">
              <Dot tone="warn" />
              {`${n} · ${plural(seen.count(n), 'restart')}`}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  )
}
