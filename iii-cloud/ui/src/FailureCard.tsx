import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ArrowLeft, Bot, Check, RotateCw, Terminal, X } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { AgentBar } from './AgentRow'
import { inlineFailureBar } from './agentView'
import { clock, useLaunch } from './asked'
import { type CheckLine, fixedDeploy, LineList, TextLink } from './CheckStage'
import * as cl from './cloud'
import { FixLineCard, GoesWithButton, turnWord, useGoesWith, useNothingLeft, useTried, useTurn } from './fixLine'
import { handOff, type LiveFix } from './handoff'
import { useLocked } from './hub'
import { NextButton, OnItButton, useNext } from './miniState'
import {
  ANSI,
  activeSameKind,
  cameOf,
  failedStage,
  failureWords,
  fixingThis,
  lapse,
  type Origin,
  sendLabel,
  sha7,
  stageRows,
  wentUp,
  when,
} from './model'
import { openDeploy } from './openDeploy'
import { Mono, PressNote, useNow } from './parts'
import { RetryDialog } from './RetryDialog'
import type { Route } from './route'
import type { Deploy, Status } from './types'

/** Why the agent's button is off, and what to do instead. */
const NO_CHAT =
  'This console has no agent chat. Fix the cause in your files and push it, or tell your agent yourself in its own tool.'

/** The failure in one plain sentence: the worker's title, else the stage and what happened there. */
export function failureTitle(d: Deploy): string {
  // A build names the worker it built ("The build of rbac-auth failed"), also on records stored before it did.
  const worker = d.failure?.worker ?? d.error?.worker
  if ((d.failure?.code ?? d.error?.code) === 'BUILD_FAILED' && worker) return `The build of ${worker} failed`
  if (d.failure?.title) return d.failure.title
  return `The deploy failed at ${failedStage(d)}${d.error ? `: ${failureWords(d.error)}` : ''}`
}

/**
 * The hint where the page offers the agent's fix: the sentences that send the person to fix and push by hand are
 * dropped, and the step says where the cause is instead.
 */
export function agentHint(hint: string | null | undefined, lines: string[]): string | null {
  if (!hint) return null
  const kept = hint.split(/(?<=[.!?])\s+/).filter((x) => !/\bpush\b/i.test(x))
  if (kept.length === hint.split(/(?<=[.!?])\s+/).length) return hint
  // ponytail: iii cloud's hint is matched by its words ("…and push"); a code from it would be sturdier.
  return [...kept, ...(lines.length ? ['The cause is in the lines below.'] : [])].join(' ') || null
}

/** The failing stage's last lines, as the worker kept them. */
export function failureTail(d: Deploy): string[] {
  return d.failure ? d.failure.log_tail : d.log_tail
}

/** The kept lines from the first one that says what broke: the error itself, not only what came after it. */
export function fromFirstError(lines: string[]): string[] {
  const i = lines.findIndex((l) => /\berror\b|ERR_|fatal|panic/i.test(l))
  return i < 0 ? lines : lines.slice(i)
}

/** Log lines in the shared pre, from the top: they start at the error. */
export function LogLines({ lines }: { lines: string[] }) {
  return <pre className="iii-cloud-log">{lines.join('\n').replace(ANSI, '')}</pre>
}

/**
 * The failure handed to the agent: "Fix with your agent" (or `label`). With `go` (a card elsewhere), it then opens the
 * failed deployment's page, where the agent's bar is; without, the person stays where they are. While the agent is on
 * it, the way into its chat.
 */
/** The check of a commit other than the failed one's, made after it failed: its fix's, when there is one. */
export function fixCheck(status: Status, deploy: Deploy) {
  const c = status.check
  return c &&
    c.environment_id === deploy.environment_id &&
    c.commit !== deploy.commit.sha &&
    !wentUp(status, c) &&
    Date.parse(c.checked_at) > Date.parse(deploy.created_at)
    ? c
    : null
}

export function FixButton({
  host,
  status,
  deploy,
  go,
  to,
  text,
  live,
  variant = 'primary',
  size,
  disabled = false,
  label = 'Fix with your agent',
  icon,
  note = true,
}: {
  host: Host
  status: Status
  /** The failed deployment to fix; none on a card about what is live (`live`). */
  deploy?: Deploy
  live?: LiveFix
  go?: (r: Route) => void
  /** Where `go` goes after the hand-off; the failed deployment's page by default. */
  to?: Route
  /** The sentence the agent gets instead of the failure's own. */
  text?: string
  variant?: 'primary' | 'secondary'
  size?: 'sm'
  disabled?: boolean
  label?: string
  /** Before the label (the peek's and the notice's buttons carry one). */
  icon?: ReactNode
  /** Say why the button is off when this console has no agent chat (the card that gives its own reason passes false). */
  note?: boolean
}) {
  const launching = useLaunch()?.kind === 'launching'
  const next = useNext(live ? null : deploy)
  const goes = useGoesWith(deploy?.id)
  const turn = useTurn(deploy?.id)
  const nothing = useNothingLeft(deploy?.id)
  const tried = useTried(deploy?.id)
  // Its chat only for the deployment it is on: another failure is handed off too (into the same agent).
  const kind = live ? 'live_fix' : 'deploy_fix'
  if (nothing) return null
  if (goes && deploy) return <GoesWithButton deploy={deploy} />
  if (turn) return <OnItButton status={status} turn={turnWord(turn.position)} />
  if (deploy ? fixingThis(status, deploy) : activeSameKind(status, kind)) {
    return <OnItButton status={status} />
  }
  // Live again: nothing of it is left to fix.
  if (deploy && cameOf(status, deploy)) return null
  // Done: the page's action is the next one, until its work is merged or the person closes the window.
  if (next && !tried) return <NextButton next={next} />
  return (
    <>
      <Button
        variant={variant}
        size={size}
        disabled={disabled || launching || !host.chat?.compose}
        onClick={() => {
          void handOff(host, status, kind, deploy, undefined, text, { live, pressed: true }).then((ok) => {
            if (ok && deploy) go?.(to ?? { at: 'deploy', env: deploy.environment_id, deploy: deploy.id })
            else if (ok && to) go?.(to)
          })
        }}
      >
        {icon}
        {tried ? 'Try again' : sendLabel(status, kind, label)}
      </Button>
      <PressNote host={host} status={status} kind={kind} envId={live?.env ?? deploy?.environment_id} />
      {note && !host.chat?.compose ? <span className="iii-cloud-desc">{NO_CHAT}</span> : null}
    </>
  )
}

/**
 * A failed deployment's ways on, one row for the Next card and the failure page: the agent comes first (a retry
 * doesn't fix a systemic failure), then the check of its fix, the logs and the retry.
 */
export function FailedActions({
  host,
  status,
  deploy,
  go,
  onRetry,
  hideAgent = false,
  agentLabel,
  logsLabel,
  after,
  peek = false,
}: {
  host: Host
  status: Status
  deploy: Deploy
  go?: (r: Route) => void
  onRetry: (d: Deploy) => void
  /** The agent's bar is on this page: its button would repeat it. */
  hideAgent?: boolean
  /** The agent button's words, where the page says it another way ("Ask your agent to fix it"). */
  agentLabel?: string
  /** The logs button's words ("Logs around it"). */
  logsLabel?: string
  /** More buttons after the retry (a row's Roll back, Open in iii cloud). */
  after?: ReactNode
  /** In a row's peek: 28 px outline buttons (deploys.css), no filled primary. */
  peek?: boolean
}) {
  const locked = useLocked(host, status)
  const size = peek ? 'sm' : undefined
  const fix = fixCheck(status, deploy)
  const agent = hideAgent ? null : (
    <FixButton
      host={host}
      status={status}
      deploy={deploy}
      go={go}
      note={false}
      variant={peek ? 'secondary' : 'primary'}
      size={size}
      icon={peek ? <Bot size={16} aria-hidden /> : undefined}
      label={agentLabel}
    />
  )
  return (
    <>
      {agent}
      {fix ? (
        <Button variant="secondary" size={size} onClick={() => go?.({ at: 'deploy', env: deploy.environment_id })}>
          Open the check
        </Button>
      ) : null}
      <Button
        variant="secondary"
        size={size}
        onClick={() => go?.({ at: 'logs', env: deploy.environment_id, deploy: deploy.id })}
      >
        {peek ? <Terminal size={16} aria-hidden /> : null}
        {logsLabel ?? `Read #${deploy.number}'s logs`}
      </Button>
      <Button variant="ghost" size={size} disabled={locked} onClick={() => onRetry(deploy)}>
        <RotateCw size={16} aria-hidden />
        {`Retry #${deploy.number}`}
      </Button>
      {after}
    </>
  )
}

/** What put a failed deployment right, or what serves while nothing did; nothing until iii cloud's list is read. */
function NowLine({
  status,
  deploy,
  env,
  servingNumber,
  go,
}: {
  status: Status
  deploy: Deploy
  env: string
  servingNumber?: number | null
  go?: (r: Route) => void
}) {
  const came = cameOf(status, deploy)
  const link = came ? (
    <button type="button" className="iii-cloud-linkbtn" onClick={() => go?.(openDeploy(came.deploy))}>
      {came.live ? `#${came.deploy.number}` : `Watch deployment #${came.deploy.number}`}
    </button>
  ) : null
  const since = came?.deploy.finished_at ? ` Live since ${when(came.deploy.finished_at)}.` : ''
  if (came?.live)
    return (
      <p className="iii-cloud-desc">
        {came.fix ? 'Fixed by ' : 'Live again since '}
        {link}
        {came.fix ? `.${since}` : '.'}
      </p>
    )
  // When the one that serves is this very deployment (it ended with no route), nothing "still" serves.
  const serves =
    servingNumber === undefined || servingNumber === deploy.number
      ? null
      : servingNumber
        ? servingNumber > deploy.number
          ? `${env} serves #${servingNumber}.`
          : `${env} still serves #${servingNumber}. Nothing changed for your users.`
        : `Nothing was live on ${env} then, so nobody saw an error.`
  return (
    <>
      {serves ? <p className="iii-cloud-desc">{serves}</p> : null}
      {link ? <p className="iii-cloud-desc">Its fix is deploying. {link}</p> : null}
    </>
  )
}

/**
 * A failed deployment's page: the cause as the title with Failed, what it was and what still serves, its action
 * ("Fix with your agent"), the agent's bar instead while it fixes this one (the person stays here), then "Where it
 * stopped" as the check's lines with the failed step open and its lines from the first error. On a narrow pane the
 * action is a bar at the bottom.
 */
export function FailureCard({
  host,
  status,
  deploy,
  servingNumber,
  narrow = false,
  go,
  origin,
}: {
  host: Host
  status: Status
  deploy: Deploy
  /** The number of the deployment that still serves, by iii cloud's list; null: nothing does; undefined: not read yet. */
  servingNumber?: number | null
  narrow?: boolean
  go?: (r: Route) => void
  /** Who started it and from where. */
  origin?: Origin
}) {
  const f = deploy.failure
  const rawHint = f ? f.hint : deploy.error?.hint
  const envRow = status.project?.environments.find((e) => e.id === deploy.environment_id)
  const env = envRow?.name ?? 'the environment'
  const lines = failureTail(deploy)
  const now = useNow(15_000)
  const nothing = useNothingLeft(deploy.id)
  // Its fix is ready, here or with another one: there is nothing to say of how the agent would work.
  const done = [useGoesWith(deploy.id), useNext(deploy)].some(Boolean)
  const [opened, setOpened] = useState<Record<string, boolean>>({})
  const [retrying, setRetrying] = useState(false)
  // Where the agent's fix is offered, the step doesn't also say "fix it by hand and push".
  const hint = agentHint(rawHint, lines)
  // The window says the agent works; a bar stays here only for what the window does not show (a message to send).
  const fixing = fixedDeploy(status, deploy.environment_id)?.id === deploy.id
  const bar = fixing ? inlineFailureBar(host, status, now) : null
  // One row of actions, the Next card's too.
  const act = (
    <span className="iii-cloud-fail-actions">
      <FailedActions
        host={host}
        status={status}
        deploy={deploy}
        go={go}
        onRetry={() => setRetrying(true)}
        hideAgent={!!bar}
      />
    </span>
  )
  // Production deploys through a pull request: the person merges it here.
  const yours = envRow?.production ? 'you merge its pull request here' : 'you confirm the deploy'
  const why = `Your agent gets these log lines and works in a separate copy. Its fix goes through the check, and ${yours}.`
  const actNote = host.chat?.compose ? why : NO_CHAT
  const noteLine = fixing || nothing || done ? null : <p className="iii-cloud-desc">{actNote}</p>
  // A check of another commit made after the failure is its fix's: the line leads to it, with or without the agent.
  const fix = fixCheck(status, deploy)
  const line = fix ? (
    <>
      Its fix <Mono>{sha7(fix.commit)}</Mono>
      {fix.run?.status === 'running' ? ' is being checked. ' : ` was checked at ${clock(fix.checked_at)}. `}
      <button
        type="button"
        className="iii-cloud-linkbtn"
        onClick={() => go?.({ at: 'deploy', env: deploy.environment_id })}
      >
        See the check
      </button>
      {fixing ? `, then ${yours}.` : '.'}
    </>
  ) : fixing ? (
    `Next: its fix is checked, then ${yours}.`
  ) : null
  const came = !!cameOf(status, deploy)
  const next = line && !came ? <p className="iii-cloud-desc">{line}</p> : null
  const readLines = go ? (
    <button
      type="button"
      className="iii-cloud-linkbtn iii-cloud-small"
      onClick={() => go({ at: 'logs', env: deploy.environment_id, deploy: deploy.id })}
    >
      {`Open #${deploy.number}'s lines in Logs`}
    </button>
  ) : null
  // What went wrong, with its lines and the way to the whole log: in the failed step, or under the steps when none is
  // marked failed (a deployment that served no route, a stage iii cloud left unmarked).
  const detail = (
    <>
      <div className="iii-cloud-stopped">
        {f?.silent ? <p className="iii-cloud-text">The command exited without printing an error.</p> : null}
        {hint ? <p className="iii-cloud-text">{hint}</p> : null}
        {f?.release_command ? (
          <p className="iii-cloud-text">
            Release command: <Mono>{f.release_command}</Mono>
          </p>
        ) : null}
        {lines.length ? <LogLines lines={fromFirstError(lines)} /> : null}
      </div>
      <div className="iii-cloud-stopped-foot">
        {readLines}
        <TextLink href={deploy.console_url}>Full log in iii cloud</TextLink>
      </div>
    </>
  )
  const rows = stageRows(deploy)
  const failedRows = rows.filter((r) => r.tone === 'alert')
  const notRun = rows.filter((r) => r.tone === 'edge')
  const steps: CheckLine[] = [
    ...rows
      .filter((r) => r.tone !== 'edge')
      .map(
        (r): CheckLine => ({
          key: r.key,
          name: r.short,
          mark: r.tone === 'ok' ? 'ok' : r.tone === 'alert' ? 'bad' : r.tone === 'live' ? 'work' : 'wait',
          // The detail once, beside the name; the time alone on the right, in one format.
          sub: r.detail ?? '',
          state:
            r.tone === 'alert'
              ? `failed${r.ms != null ? ` · ${lapse(r.ms)}` : ''}`
              : r.tone === 'live'
                ? 'running'
                : r.ms != null
                  ? lapse(r.ms)
                  : '',
          opens: r.tone === 'alert',
          foot: null,
          body: r.tone === 'alert' ? detail : null,
        }),
      ),
    ...(notRun.length
      ? [
          {
            key: 'not-run',
            name: notRun.map((r) => r.short).join(' · '),
            mark: 'wait' as const,
            sub: "Didn't run",
            state: 'not run',
            opens: false,
            foot: null,
            body: null,
          },
        ]
      : []),
  ]
  const ended = deploy.finished_at ? ` · ended ${clock(deploy.finished_at)}` : ''
  const project = status.project?.cloud_project?.name ?? status.project?.repository ?? 'Project'
  return (
    <div className="iii-cloud-failure iii-cloud-cs" data-place="" data-narrow={narrow ? '' : undefined}>
      {go ? (
        <button
          type="button"
          className="iii-cloud-linkbtn iii-cloud-small iii-cloud-cs-back"
          onClick={() => go({ at: 'deployments', env: deploy.environment_id })}
        >
          <ArrowLeft aria-hidden />
          Deployments
        </button>
      ) : null}
      <cl.PageHead
        eyebrow={`${project} · ${env}`}
        title={`#${deploy.number}`}
        pill={<cl.StatePill tone="alert">Failed</cl.StatePill>}
        sub={
          <>
            <span className="iii-cloud-cs-verdict">
              <span>{failureTitle(deploy)}</span>
            </span>
            <span className="iii-cloud-cs-sub">
              <Mono>{sha7(deploy.commit.sha)}</Mono>
              {` · started ${when(deploy.created_at)}${origin ? ` · ${origin.origin}` : ''}${origin ? (origin.checked ? ' · checked first' : ' · deployed without a check') : ''}`}
            </span>
            <NowLine status={status} deploy={deploy} env={env} servingNumber={servingNumber} go={go} />
            {narrow || came ? null : noteLine}
          </>
        }
        actions={narrow ? null : act}
      />
      {bar ? <AgentBar {...bar} /> : null}
      <FixLineCard host={host} status={status} here={deploy.id} />
      {next}
      <cl.Panel
        title="Where it stopped"
        aria-label="Where it stopped"
        role="region"
        end={
          failedRows.length
            ? `${failedRows.length} of ${rows.length} steps failed${ended}`
            : `${rows.length} steps, none marked failed${ended}`
        }
        flush
      >
        <LineList lines={steps} opened={opened} setOpened={setOpened} />
        {failedRows.length ? null : detail}
      </cl.Panel>
      {narrow ? (
        <div className="iii-cloud-recbar">
          {act}
          {came ? null : noteLine}
        </div>
      ) : null}
      {retrying ? (
        <RetryDialog
          host={host}
          status={status}
          deploy={deploy}
          onClose={() => setRetrying(false)}
          onDone={(id) => {
            setRetrying(false)
            if (id) go?.({ at: 'deploy', env: deploy.environment_id, deploy: id })
          }}
        />
      ) : null}
    </div>
  )
}

/**
 * A failed row opened in place (the cloud's peek): why it failed, the stages, the lines from the error, then its ways
 * on. The same content as the record's page, on the list; the record keeps its own route for links and chat cards.
 */
export function FailurePeek({
  host,
  status,
  deploy,
  servingNumber,
  go,
  onRetry,
  after,
}: {
  host: Host
  status: Status
  deploy: Deploy
  /** The number of the deployment that still serves; null: nothing does; undefined: not read yet. */
  servingNumber?: number | null
  go: (r: Route) => void
  onRetry: (d: Deploy) => void
  /** Buttons after the ways on: the row's Roll back, Open in iii cloud. */
  after?: ReactNode
}) {
  const f = deploy.failure
  const env = status.project?.environments.find((e) => e.id === deploy.environment_id)?.name ?? 'the environment'
  const lines = failureTail(deploy)
  const now = useNow(15_000)
  const rawHint = f ? f.hint : deploy.error?.hint
  const hint = agentHint(rawHint, lines)
  const rows = stageRows(deploy).filter((r) => r.tone !== 'edge')
  const fixing = fixedDeploy(status, deploy.environment_id)?.id === deploy.id
  const bar = fixing ? inlineFailureBar(host, status, now) : null
  return (
    <>
      {bar ? <AgentBar {...bar} /> : null}
      <cl.PeekColumns>
        <cl.PeekColumn label="Why it failed">
          <p className="iii-cloud-text">{failureTitle(deploy)}</p>
          {f?.silent ? <p className="iii-cloud-desc">The command exited without printing an error.</p> : null}
          {hint ? <p className="iii-cloud-desc">{hint}</p> : null}
          {f?.release_command ? (
            <p className="iii-cloud-desc">
              Release command: <Mono>{f.release_command}</Mono>
            </p>
          ) : null}
          <NowLine status={status} deploy={deploy} env={env} servingNumber={servingNumber} go={go} />
        </cl.PeekColumn>
        <cl.PeekColumn label="Stages">
          <ul className="iii-cloud-peek-stages">
            {rows.map((r) => (
              <li key={r.key} data-tone={r.tone}>
                {r.tone === 'alert' ? <X size={16} aria-hidden /> : <Check size={16} aria-hidden />}
                <span>{r.short}</span>
                <span className="iii-cloud-mono iii-cloud-faint">
                  {r.tone === 'alert' ? (r.detail ?? 'failed') : r.ms != null ? lapse(r.ms) : ''}
                </span>
              </li>
            ))}
          </ul>
        </cl.PeekColumn>
        <cl.PeekColumn label="The lines from the error">
          {lines.length ? (
            <LogLines lines={fromFirstError(lines)} />
          ) : (
            <p className="iii-cloud-desc">No lines were kept.</p>
          )}
        </cl.PeekColumn>
      </cl.PeekColumns>
      <cl.PeekActions>
        <FailedActions
          host={host}
          status={status}
          deploy={deploy}
          go={go}
          onRetry={onRetry}
          hideAgent={!!bar}
          agentLabel="Ask your agent to fix it"
          logsLabel="Logs around it"
          after={after}
          peek
        />
      </cl.PeekActions>
    </>
  )
}
