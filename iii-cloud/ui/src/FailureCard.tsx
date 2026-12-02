import type { Host } from '@iii-dev/console-ui'
import { Button, Chip, Skeleton } from '@iii-dev/console-ui'
import { Braces, FileCode, RotateCw, Terminal } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { AgentBar, AgentControls, type BarMark } from './AgentRow'
import { useCloud } from './api'
import { clock, useLaunch } from './asked'
import { type CheckLine, fixedDeploy, LineList, TextLink } from './CheckStage'
import { handOff, lostDraft, openAgentChat, reopenDraft } from './handoff'
import { useLocked } from './hub'
import {
  ANSI,
  activeSameKind,
  agentAsks,
  diagnosed,
  failedStage,
  failureWords,
  fixingThis,
  lapse,
  minutesLabel,
  missingVariable,
  type Origin,
  sendLabel,
  sha7,
  stageRows,
  UNSENT,
  unsent,
  waitsFor,
  when,
} from './model'
import { ErrorPanel, Mono, SectionCard, StatePill, useNow } from './parts'
import { RetryDialog } from './RetryDialog'
import type { Route } from './route'
import type { Deploy, DiagnosisEvidence, DiagnosisView, Status, VariableNames } from './types'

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

/** Your agent on this failure: its state, what it says or asks, its chat and Stop; null when it is not on it. */
function fixBar(
  host: Host,
  status: Status,
  now: number,
): { mark: BarMark; title: string; sub?: ReactNode; acts: ReactNode } | null {
  const a = status.agent
  if (!a || (a.kind ?? status.handoff_brief?.kind) !== 'deploy_fix') return null
  const acts = (chat: string) => (
    <AgentControls host={host} agent={a} branch={status.project?.workspace?.branch} chat={chat} />
  )
  if (agentAsks(status))
    return {
      mark: 'warn',
      title: 'Your agent is waiting for your answer',
      sub: a.question ?? 'It has a question in its chat.',
      acts: acts('Answer in the chat'),
    }
  switch (a.state) {
    case 'starting':
      if (lostDraft(status))
        return {
          mark: 'dashed',
          title: "Your agent's message waits in a chat this tab lost",
          sub: 'Open it again to send the message.',
          acts: acts('Open it again'),
        }
      if (unsent(a))
        return { mark: 'dashed', title: 'Send the message in the chat', sub: UNSENT, acts: acts('Open chat') }
      return {
        mark: 'ring',
        title: 'Your agent is starting',
        sub: 'Opening its chat with this failure.',
        acts: acts('Open chat'),
      }
    case 'working':
      return {
        mark: 'live',
        title: 'Your agent is fixing this failure',
        sub: `working ${minutesLabel(now - Date.parse(a.started_at))}, in a separate copy${a.current ? ` · ${a.current}` : ''}`,
        acts: acts('Open chat'),
      }
    case 'waiting':
      return { mark: 'live', title: `Your agent waits${waitsFor(a)}`, acts: acts('Open chat') }
    case 'waiting_for_you':
      return { mark: 'ok', title: "Your agent's part is done", sub: a.question ?? undefined, acts: acts('Open chat') }
    case 'stalled':
      return {
        mark: 'warn',
        title: 'Your agent stopped making progress',
        sub: a.question ?? 'It may be stuck: open its chat, or stop it.',
        acts: acts('Open chat'),
      }
    default:
      return null
  }
}

const seconds = (e: DiagnosisEvidence) =>
  new Date(
    e.locator.kind === 'log' && e.locator.timestamp_ns ? e.locator.timestamp_ns / 1e6 : e.observed_at,
  ).toLocaleTimeString('en-GB', { hour12: false })

/** One step of the evidence chain: its mark, what it is, and what it shows. */
function Evidence({ icon, label, children }: { icon: ReactNode; label: ReactNode; children: ReactNode }) {
  return (
    <li className="iii-cloud-diag-step">
      <span className="iii-cloud-diag-mark">{icon}</span>
      <span className="iii-cloud-diag-what">
        <span className="iii-cloud-diag-label">{label}</span>
        {children}
      </span>
    </li>
  )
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
  variant = 'primary',
  disabled = false,
  label = 'Fix with your agent',
  note = true,
}: {
  host: Host
  status: Status
  /** The deployment to fix; none (a card about what serves) when the serving one is not in the worker's records. */
  deploy?: Deploy
  go?: (r: Route) => void
  /** Where `go` goes after the hand-off; the failed deployment's page by default. */
  to?: Route
  /** The sentence the agent gets instead of the failure's own. */
  text?: string
  variant?: 'primary' | 'secondary'
  disabled?: boolean
  label?: string
  /** Say why the button is off when this console has no agent chat (the card that gives its own reason passes false). */
  note?: boolean
}) {
  const launching = useLaunch()?.kind === 'launching'
  // Its chat only for the deployment it is on: another failure is handed off too (into the same agent).
  if (deploy ? fixingThis(status, deploy) : activeSameKind(status, 'deploy_fix')) {
    return (
      <Button
        variant="secondary"
        onClick={() => {
          // A draft this tab lost has no chat to open: hand off again, into a new draft.
          if (lostDraft(status)) void reopenDraft(host, status)
          else openAgentChat(host, status)
        }}
      >
        Open your agent's chat
      </Button>
    )
  }
  return (
    <>
      <Button
        variant={variant}
        disabled={disabled || launching || !host.chat?.compose}
        onClick={() => {
          void handOff(host, status, 'deploy_fix', deploy, undefined, text).then((ok) => {
            if (ok && deploy) go?.(to ?? { at: 'deploy', env: deploy.environment_id, deploy: deploy.id })
            else if (ok && to) go?.(to)
          })
        }}
      >
        {sendLabel(status, 'deploy_fix', label)}
      </Button>
      {note && !host.chat?.compose ? <span className="iii-cloud-desc">{NO_CHAT}</span> : null}
    </>
  )
}

/** iii cloud's diagnosis of a failed deployment, and the variable it says is missing (or was, and is now set). */
export function useFailureCause(host: Host, status: Status, deploy: Deploy) {
  const diagnosis = useCloud<DiagnosisView>(host, status, deploy.environment_id, `/deployments/${deploy.id}/diagnoses`)
  const diag = diagnosed(diagnosis.data)
  const names = useCloud<VariableNames>(host, status, deploy.environment_id, diag ? '/variables' : null)
  const have = (names.data?.variables ?? []).map((v) => v.name)
  const missing = diag ? missingVariable(diag, have) : null
  // The diagnosis named a variable, and the environment has it now: only a retry of the same commit fixes this.
  const isSet = !!diag && !missing && !!names.data && missingVariable(diag, []) !== null
  return { diagnosis, names, diag, missing, isSet }
}

/**
 * A failed deployment's ways on, one row for the Next card and the failure page. A missing variable is the person's:
 * "Set X" leads, with the retry beside it. Once it is set, the retry leads and the agent follows. Otherwise the agent
 * comes first (a retry doesn't fix a systemic failure), then the logs, the retry, and the check of its fix.
 */
export function FailedActions({
  host,
  status,
  deploy,
  go,
  onRetry,
  hideAgent = false,
}: {
  host: Host
  status: Status
  deploy: Deploy
  go?: (r: Route) => void
  onRetry: (d: Deploy) => void
  /** The agent's bar is on this page: its button would repeat it. */
  hideAgent?: boolean
}) {
  const locked = useLocked(host, status)
  const { missing, isSet } = useFailureCause(host, status, deploy)
  const fix = fixCheck(status, deploy)
  const env = status.project?.environments.find((e) => e.id === deploy.environment_id)?.name ?? 'the environment'
  const retry = (variant: 'primary' | 'secondary' | 'ghost') => (
    <Button variant={variant} disabled={locked} onClick={() => onRetry(deploy)}>
      <RotateCw size={16} aria-hidden />
      {`Retry #${deploy.number}`}
    </Button>
  )
  if (missing) {
    return (
      <>
        <Button variant="primary" onClick={() => go?.({ at: 'secrets', env: deploy.environment_id })}>
          {`Set ${missing} in ${env}`}
        </Button>
        {retry('secondary')}
      </>
    )
  }
  const agent = hideAgent ? null : (
    <FixButton
      host={host}
      status={status}
      deploy={deploy}
      go={go}
      note={false}
      variant={isSet ? 'secondary' : 'primary'}
    />
  )
  if (isSet) {
    return (
      <>
        {retry('primary')}
        {agent}
      </>
    )
  }
  return (
    <>
      {fix ? (
        <Button variant="secondary" onClick={() => go?.({ at: 'deploy', env: deploy.environment_id })}>
          Open the check
        </Button>
      ) : null}
      <Button variant="secondary" onClick={() => go?.({ at: 'logs', env: deploy.environment_id, deploy: deploy.id })}>
        {`Read #${deploy.number}'s logs`}
      </Button>
      {agent}
      {retry('ghost')}
    </>
  )
}

/**
 * A failed deployment's page: the cause as the title with Failed, what it was and what still serves, its action
 * ("Fix with your agent", or setting a missing variable), the agent's bar instead while it fixes this one (the person
 * stays here), then "Where it stopped" as the check's lines with the failed step open and its lines from the first
 * error, and iii cloud's diagnosis when it has one. On a narrow pane the action is a bar at the bottom.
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
  const [opened, setOpened] = useState<Record<string, boolean>>({})
  const { diagnosis, names, diag, missing } = useFailureCause(host, status, deploy)
  const [retrying, setRetrying] = useState(false)
  const worker = deploy.error?.worker ?? f?.worker
  // Where the agent's fix is offered, the step doesn't also say "fix it by hand and push".
  const hint = missing ? rawHint : agentHint(rawHint, lines)
  const secrets = () => go?.({ at: 'secrets', env: deploy.environment_id })
  // The agent's bar only on the deployment it fixes: the page stays (it never jumps to an older check); another
  // failure keeps its own button.
  const bar = fixedDeploy(status, deploy.environment_id)?.id === deploy.id ? fixBar(host, status, now) : null
  // One row of actions, the Next card's too: a missing variable is the person's alone, never the agent's.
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
  const only = 'Only you set variables. Your agent never sets or reads their values.'
  const actNote = missing ? only : host.chat?.compose ? why : NO_CHAT
  const noteLine = bar ? null : <p className="iii-cloud-desc">{actNote}</p>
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
      {bar ? `, then ${yours}.` : '.'}
    </>
  ) : bar ? (
    `Next: its fix is checked, then ${yours}.`
  ) : null
  const next = line ? <p className="iii-cloud-desc">{line}</p> : null
  // From iii cloud's list (the worker keeps only its latest records): until it is read, no line says either way.
  // When the one that serves is this very deployment (it ended with no route), nothing "still" serves.
  const servingLine =
    servingNumber === undefined || servingNumber === deploy.number ? null : (
      <p className="iii-cloud-desc">
        {servingNumber
          ? `${env} still serves #${servingNumber}. Nothing changed for your users.`
          : `Nothing was live on ${env} then, so nobody saw an error.`}
      </p>
    )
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
  const log = diag?.evidence.find((e) => e.locator.kind === 'log')
  const file = diag?.evidence.find((e) => e.locator.kind === 'file')
  const count = names.data?.variables.length
  return (
    <div className="iii-cloud-failure iii-cloud-cs" data-narrow={narrow ? '' : undefined}>
      <div className="iii-cloud-rec-head">
        <div className="iii-cloud-rec-title">
          <span className="iii-cloud-row">
            <h2 className="iii-cloud-h">
              {missing
                ? `${worker ?? 'The deploy'} stops at start: it needs ${missing}, and ${env} doesn't have it`
                : failureTitle(deploy)}
            </h2>
            <StatePill state={{ label: 'Failed', tone: 'alert' }} />
          </span>
          <p className="iii-cloud-desc">
            {`#${deploy.number} · `}
            <Mono>{sha7(deploy.commit.sha)}</Mono>
            {` · started ${when(deploy.created_at)}${origin ? ` · ${origin.origin}` : ''}${origin ? (origin.checked ? ' · checked first' : ' · deployed without a check') : ''}`}
          </p>
          {servingLine}
          {narrow ? null : noteLine}
        </div>
        {narrow ? null : act}
      </div>
      {bar ? <AgentBar {...bar} /> : null}
      {next}
      <SectionCard
        title="Where it stopped"
        note={
          failedRows.length
            ? `${failedRows.length} of ${rows.length} steps failed${ended}`
            : `${rows.length} steps, none marked failed${ended}`
        }
        flush
      >
        <LineList lines={steps} opened={opened} setOpened={setOpened} />
        {failedRows.length ? null : detail}
      </SectionCard>
      {!diag && diagnosis.loading ? (
        <SectionCard title="Likely cause" flush>
          <Skeleton className="iii-cloud-skeleton" aria-busy />
        </SectionCard>
      ) : null}
      {!diag && diagnosis.error ? (
        <ErrorPanel
          error={diagnosis.error}
          variant="warn"
          action={
            <Button size="sm" variant="secondary" onClick={diagnosis.refetch}>
              Try again
            </Button>
          }
        />
      ) : null}
      {diag ? (
        <SectionCard title="Likely cause" end={<Chip className="iii-cloud-diag-pill">Not confirmed</Chip>} flush>
          <div className="iii-cloud-diag-cols">
            <div className="iii-cloud-diag-cause">
              <p className="iii-cloud-desc">
                iii cloud's guess from the log and your code. Nothing was tried to confirm it.
              </p>
              <p className="iii-cloud-text">{diag.cause}</p>
              <ol className="iii-cloud-diag-chain" aria-label="Evidence">
                {log ? (
                  <Evidence icon={<Terminal aria-hidden />} label={`In the log, ${seconds(log)}`}>
                    <span className="iii-cloud-diag-line">{log.excerpt}</span>
                  </Evidence>
                ) : null}
                {file && file.locator.kind === 'file' ? (
                  <Evidence
                    icon={<FileCode aria-hidden />}
                    label={
                      <>
                        {`In ${sha7(file.locator.commit)}, `}
                        <Mono>{file.locator.path}</Mono>
                      </>
                    }
                  >
                    <span className="iii-cloud-diag-code">
                      {(file.excerpt ?? '').split('\n').map((l, i) => (
                        <span key={i} className="iii-cloud-diag-codeline">
                          <span>{file.locator.kind === 'file' ? file.locator.lines.start + i : ''}</span>
                          <span>{l}</span>
                        </span>
                      ))}
                    </span>
                  </Evidence>
                ) : null}
                {missing && count != null ? (
                  <Evidence icon={<Braces aria-hidden />} label={`In ${env}'s variables`}>
                    <span className="iii-cloud-diag-names">
                      {`${count} names, none of them ${missing}`}
                      <button type="button" className="iii-cloud-linkbtn iii-cloud-small" onClick={secrets}>
                        See them
                      </button>
                    </span>
                  </Evidence>
                ) : null}
              </ol>
            </div>
            <div className="iii-cloud-diag-todo">
              <span className="iii-cloud-lbl iii-cloud-faint">What to do</span>
              <p className="iii-cloud-diag-step-text">
                {missing ? `Set ${missing} in ${env}, then deploy #${deploy.number} again.` : diag.nextStep}
              </p>
              {missing || bar ? null : (
                <p className="iii-cloud-desc">Your agent can do this: use Fix with your agent.</p>
              )}
            </div>
          </div>
        </SectionCard>
      ) : null}
      {narrow ? (
        <div className="iii-cloud-recbar">
          {act}
          {noteLine}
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
