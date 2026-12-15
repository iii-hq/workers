// Review plan: a deployment iii cloud holds for the person (`needs_action`: its plan creates resources or lists
// overrides) is read, adjusted and approved here, as the console's "Review plan" does. Approving is the person's own
// write (`createDeployment`, with the plan's fingerprint as `If-Match`): nothing here is callable by an agent.
// The route is the Deploy route with `review: true`; the deployment may be only in iii cloud's list.
import { Button, ConfirmDialog } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { cloudWrite, useDeployments } from './api'
import { clock } from './asked'
import { TypedConfirm } from './CheckStage'
import { CloudLink, ReadError, SkelRows } from './CloudBits'
import * as cl from './cloud'
import { approvalOf, createDeployment, setPostgresLayout, setPostgresTier, usePlan } from './cloudData'
import { useMembers } from './EnvDeploys'
import { issueWords } from './EnvSide'
import { dialogWriteKey, hubOf, LOCKED_WHY, settleWriteKey, useLocked } from './hub'
import { deployOrigin, plural, sha7 } from './model'
import { Mono, Notice } from './parts'
import type { AreaProps } from './route'
import type {
  CloudDeployment,
  FullPlan,
  PlanResource,
  PlanReview,
  PostgresLayoutEntry,
  PostgresPlacement,
  PostgresTier,
} from './types'

const DAY = 24 * 3_600_000
/** A plan that waits for a person expires a day after it was made (the console's `expiresIn`). */
export function expiresIn(createdAt: string, now = Date.now()): string {
  const left = Math.max(0, Date.parse(createdAt) + DAY - now)
  const hours = Math.floor(left / 3_600_000)
  return hours > 0 ? `${hours} h` : `${Math.max(1, Math.floor(left / 60_000))} min`
}

const KIND_WORD: Record<string, string> = {
  database: 'Postgres database',
  storage: 'storage bucket',
  queue: 'queue',
  state: 'state store',
}
const TIER_WORD: Record<PostgresTier, string> = { shared: 'Shared', dedicated: 'Dedicated' }
const ACTION_WORD: Record<PlanResource['action'], string> = {
  create: 'Creates',
  reuse: 'Keeps',
  unused: 'Unused',
  rename_candidate: 'Takes over',
}

// ---- The Postgres layout (as the console's `postgres-layout.tsx`, without the own-schema choice it hides) --------

type Place = { placement: PostgresPlacement; anchor?: string }
type Conn = { alias: string; resource: PlanResource; place: Place; locally?: string; locked?: string }
type PresetKey = 'local' | 'one' | 'databases'

const placeOf = (r: PlanResource): Place => {
  const placement = r.postgres?.placement ?? 'database'
  return placement === 'database' ? { placement } : { placement, anchor: r.postgres?.anchor }
}
const samePlace = (a: Place, b: Place) => a.placement === b.placement && a.anchor === b.anchor
const isConnection = (r: PlanResource) =>
  r.kind === 'database' && r.mode === 'managed' && r.postgres != null && r.action !== 'unused'

function lockOf(r: PlanResource, environment: string): string | undefined {
  if (r.action === 'reuse')
    return `${r.alias} already exists in ${environment}: it keeps its place, since an alias's data never moves.`
  if (r.action === 'rename_candidate')
    return `${r.alias} takes the database of ${r.rename_from ?? 'the alias it renames'}: it keeps that place.`
  if (r.postgres?.database === 'attach')
    return `${r.alias} uses a database of the project you attached: it stays there.`
  if (r.postgres?.placement_fixed)
    return `Another environment of the project created ${r.alias} there: every environment places it the same way.`
  return undefined
}

/** The plan's managed Postgres aliases with their places, the presets and the entries a preset writes. */
export function layoutOf(plan: FullPlan) {
  const connections: Conn[] = plan.resources.filter(isConnection).map((r) => ({
    alias: r.alias,
    resource: r,
    place: placeOf(r),
    locally: r.postgres?.same_locally_as,
    locked: lockOf(r, plan.environment),
  }))
  const by = new Map(connections.map((c) => [c.alias, c]))
  const own = connections.filter((c) => c.place.placement === 'database')
  const pick = (list: Conn[]) => list.find((c) => c.alias === 'primary') ?? list[0]
  const named = new Set(connections.flatMap((c) => (c.place.anchor ? [c.place.anchor] : [])))
  const local = new Set(connections.flatMap((c) => (c.locally ? [c.locally] : [])))
  const main =
    pick(own.filter((c) => named.has(c.alias))) ??
    pick(own.filter((c) => local.has(c.alias))) ??
    pick(own) ??
    connections[0]
  const holds = (alias: string) => connections.filter((c) => c.place.anchor === alias).map((c) => c.alias)
  const anchorOf = (c: Conn) => {
    const at = c.locally && c.locally !== c.alias ? by.get(c.locally) : undefined
    return c.place.anchor ?? (at?.place.placement === 'database' ? at.alias : undefined) ?? main?.alias
  }
  const movable = connections.filter((c) => c !== main && !c.locked && !holds(c.alias).some((a) => by.get(a)?.locked))
  const keys: PresetKey[] = [...(connections.some((c) => c.locally) ? (['local'] as const) : []), 'one', 'databases']
  const target = (key: PresetKey, c: Conn): Place =>
    key === 'one'
      ? { placement: 'same', anchor: main.alias }
      : key === 'databases'
        ? { placement: 'database' }
        : c.locally && c.locally !== c.alias && by.has(c.locally)
          ? { placement: 'same', anchor: c.locally }
          : { placement: 'database' }
  const preset = movable.length ? keys.find((k) => movable.every((c) => samePlace(c.place, target(k, c)))) : undefined
  const entriesOf = (key: PresetKey): PostgresLayoutEntry[] =>
    movable.filter((c) => !samePlace(c.place, target(key, c))).map((c) => ({ alias: c.alias, ...target(key, c) }))
  return { connections, main, anchorOf, movable, keys, preset, entriesOf }
}

/** The plan has a layout to choose: two managed Postgres aliases or more, one of them new. */
export const hasLayout = (plan: FullPlan) => {
  const rows = plan.resources.filter(isConnection)
  return rows.length > 1 && rows.some((r) => r.action === 'create')
}

const PRESET_NAME: Record<PresetKey, string> = {
  local: 'As on your machine',
  one: 'One database',
  databases: 'A database each',
}
const PRESET_HELP: Record<PresetKey, string> = {
  local: 'Aliases that share a database on your machine share it here too; the others get their own.',
  one: 'Every connection reads and writes the same tables.',
  databases: 'One server; nothing shared but the server. What iii cloud did before.',
}

/** Where a Postgres alias lands, in words. */
function landsIn(r: PlanResource, place: Place, anchor: string | undefined): string {
  if (place.placement === 'same') return `Same data as ${anchor}`
  if (place.placement === 'schema') return `A schema of ${anchor}`
  return r.action === 'create' ? 'A new database of its own' : 'Its database'
}

// ---- What approving says ----------------------------------------------------------------------------------------

/** What approving creates and replaces, one phrase each: the confirmation's list. */
export function approvesWhat(plan: FullPlan): string[] {
  const made = plan.resources
    .filter((r) => r.action === 'create')
    .map((r) => {
      const kind = `a ${KIND_WORD[r.kind] ?? r.kind} named ${r.alias}`
      if (!isConnection(r)) return kind
      const at = placeOf(r)
      return `${kind} (${at.placement === 'database' ? `on the ${TIER_WORD[r.postgres?.tier ?? 'shared']} server` : landsIn(r, at, at.anchor).toLowerCase()})`
    })
  const over = plan.overrides ?? []
  return [
    ...made,
    ...(over.length
      ? [`${plural(over.length, 'setting')} the compose file replaces (${over.map((o) => o.setting).join(', ')})`]
      : []),
  ]
}

/** The confirmation's sentence: exactly what gets created, and that it deploys. */
export function approvalCopy(plan: FullPlan, number: number, env: string): string {
  const list = approvesWhat(plan)
  const makes = list.length ? `Approving creates ${list.join(', and ')}. ` : 'Approving creates nothing new. '
  return `${makes}It then deploys commit ${sha7(plan.source.commit)} to ${env} as a new deployment that replaces #${number}. Once it is live, ${env} serves it.`
}

/** A 409 that says the plan changed since it was read (not a full queue). */
export const stalePlan = (e: { status?: number; message?: string }) =>
  e.status === 409 && /plan changed/i.test(e.message ?? '')

type Refusal = { message: string; status?: number }
const refusalOf = (e: unknown): Refusal => ({
  message: (e as Error)?.message || 'iii cloud refused it.',
  status: (e as { status?: number })?.status,
})

export function HeldReview({
  host,
  status,
  envId,
  deployId,
  go,
  narrow,
}: Pick<AreaProps, 'host' | 'status' | 'go' | 'narrow'> & { envId: string; deployId: string }) {
  // The record of this environment only: a context with another environment's deployment id plans nothing here.
  const local = status.deploys.find((d) => d.id === deployId && d.environment_id === envId)
  const feed = useDeployments(host, status, envId)
  const members = useMembers(host, status, feed.data ?? null)
  const cloud: CloudDeployment | undefined = feed.data?.deployments.find((d) => d.id === deployId)
  // Uploaded code is approved in iii cloud: the repository's commit is not what it deploys.
  const upload = cloud?.source?.kind === 'upload'
  const commit = cloud ? cloud.commit?.sha : local?.commit.sha
  // The plan waits for iii cloud's list: it says whether the code is an upload, which this page cannot plan.
  const listed = feed.data !== null || !!feed.error
  const plan = usePlan(host, status, upload || !listed ? null : envId, { commit })
  const locked = useLocked(host, status)
  const [asking, setAsking] = useState<'approve' | 'cancel' | null>(null)
  const [busy, setBusy] = useState(false)
  const [refused, setRefused] = useState<Refusal | null>(null)
  const [failed, setFailed] = useState<Refusal | null>(null)
  const [now] = useState(() => Date.now())
  // The plan the confirmation was opened on: its copy and its request are this one, whatever is read meanwhile.
  const [snap, setSnap] = useState<PlanReview | null>(null)
  const [changed, setChanged] = useState(false)
  // After a tier or layout write the plan is read again: Approve waits until that read lands.
  const [reread, setReread] = useState<'no' | 'wait' | 'loading'>('no')
  const [layoutAsk, setLayoutAsk] = useState<PostgresLayoutEntry[] | null>(null)
  useEffect(() => {
    if (reread === 'wait' && plan.loading) setReread('loading')
    else if (reread === 'loading' && !plan.loading) setReread('no')
  }, [reread, plan.loading])
  const fingerprint = plan.data?.fingerprint
  useEffect(() => {
    if (asking === 'approve' && snap && fingerprint && fingerprint !== snap.fingerprint) {
      setAsking(null)
      setSnap(null)
      setChanged(true)
    }
  }, [asking, snap, fingerprint])

  const env = status.project?.environments.find((e) => e.id === envId)
  const envName = env?.name ?? 'the environment'
  const project = status.project?.cloud_project?.name ?? status.project?.repository ?? 'Project'
  // iii cloud's answer wins over the worker's record: a deployment it canceled or replaced is no longer held.
  const state = cloud?.status ?? local?.status
  const number = cloud?.number ?? local?.number
  const consoleUrl = local?.console_url

  if (!state || number === undefined) {
    return feed.loading || feed.data === null ? (
      <div className="iii-cloud-held" data-narrow={narrow ? '' : undefined}>
        <cl.PageHead eyebrow={`${project} · ${envName}`} title="Review plan" />
        <cl.Panel flush title="What it creates" role="region" aria-label="What it creates">
          <SkelRows rows={2} />
        </cl.Panel>
      </div>
    ) : (
      <Notice
        variant="info"
        headline="Deployment not found"
        detail={`It isn't a deployment of ${envName} iii cloud lists.`}
        action={
          <Button size="sm" variant="secondary" onClick={() => go({ at: 'deployments', env: envId })}>
            Back to Deployments
          </Button>
        }
      />
    )
  }
  if (state !== 'needs_action') {
    return (
      <Notice
        variant="info"
        headline={`#${number} no longer waits for you`}
        detail="iii cloud is not holding it any more: it was approved, canceled or replaced."
        action={
          <Button size="sm" variant="secondary" onClick={() => go({ at: 'env', env: envId, deploy: deployId })}>
            Open deployment #{number}
          </Button>
        }
      />
    )
  }

  if (upload) {
    return (
      <div className="iii-cloud-held" data-narrow={narrow ? '' : undefined}>
        <cl.PageHead
          eyebrow={`${project} · ${envName}`}
          title={`#${number} waits for you`}
          pill={<cl.StatePill tone="warn">Needs you</cl.StatePill>}
          sub={
            <span className="iii-cloud-held-facts">
              {`Code your CI uploaded${cloud?.commit?.sha ? ` · commit ${sha7(cloud.commit.sha)}` : ''}`}
            </span>
          }
          actions={consoleUrl ? <CloudLink href={consoleUrl}>Plan in iii cloud</CloudLink> : null}
        />
        <p className="iii-cloud-held-why">
          Its code came from your CI, not from the repository, so it is approved in iii cloud, where its own plan is
          read.
        </p>
      </div>
    )
  }

  const created = cloud?.created_at ?? local?.created_at ?? new Date(now).toISOString()
  const branch = cloud?.commit?.branch
  const origin = deployOrigin(status, { id: deployId, type: cloud?.type ?? local?.type }, cloud, members)
  const message = (cloud?.commit?.message ?? local?.commit.message)?.split('\n')[0]
  const data = plan.data
  const p = data?.plan
  const approval = data ? approvalOf(data) : null
  const blocked = !!data && !data.can_deploy
  const why = locked
    ? LOCKED_WHY
    : blocked
      ? "The plan has blocking issues: iii cloud won't start it until a fixed commit replaces it."
      : null
  const layout = p && hasLayout(p) ? layoutOf(p) : null
  const saved = `Saved at once for ${project}: every environment's next deploy uses it.`

  // A change of the layout or a tier recomputes the plan: the page reads it again for the new fingerprint.
  const change = async (write: () => Promise<unknown>) => {
    setBusy(true)
    setFailed(null)
    try {
      await write()
      setReread('wait')
      plan.refetch()
    } catch (e) {
      setFailed(refusalOf(e))
    } finally {
      setBusy(false)
    }
  }
  const approve = async () => {
    if (!snap) return
    const approved = approvalOf(snap)
    const ask: [string, string] = [`approve-held:${deployId}`, snap.fingerprint]
    setRefused(null)
    try {
      const out = await createDeployment(
        host,
        status,
        envId,
        approved,
        { commit: approved.commit },
        dialogWriteKey(...ask),
      )
      settleWriteKey(...ask)
      // The new deployment is in the page's list before the page opens it.
      await hubOf(host).refresh(true)
      go({ at: 'deploy', env: envId, ...(out?.id ? { deploy: out.id } : {}) })
    } catch (e) {
      settleWriteKey(...ask, e)
      setRefused(refusalOf(e))
      plan.refetch()
    }
  }
  const onLayout = (entries: PostgresLayoutEntry[]) => {
    if (!entries.length || busy) return
    // The layout is the project's: with other environments, saying yes is a choice for their next deploys too.
    if ((status.project?.environments.length ?? 0) > 1) setLayoutAsk(entries)
    else void change(() => setPostgresLayout(host, status, envId, entries))
  }
  const cancel = async () => {
    await cloudWrite(host, status, envId, 'POST', `/deployments/${deployId}/cancel`)
    void hubOf(host).refresh(true)
    go({ at: 'deployments', env: envId })
  }

  const facts = [
    `Commit ${sha7(commit ?? '')}${message ? ` · ${message}` : ''}`,
    origin.origin ? `Started by ${origin.origin}` : null,
    `waiting since ${clock(created)}, expires in ${expiresIn(created, now)}`,
    branch ? `a push to ${branch} replaces it` : null,
  ].filter(Boolean)

  return (
    <div className="iii-cloud-held" data-narrow={narrow ? '' : undefined}>
      <cl.PageHead
        eyebrow={`${project} · ${envName}`}
        title={`Review plan for #${number}`}
        pill={<cl.StatePill tone="warn">Needs you</cl.StatePill>}
        sub={<span className="iii-cloud-held-facts">{facts.join(' · ')}</span>}
        actions={
          <>
            {consoleUrl ? <CloudLink href={consoleUrl}>Plan in iii cloud</CloudLink> : null}
            <Button size="sm" variant="secondary" onClick={() => go({ at: 'deploy', env: envId })}>
              Go to the check
            </Button>
            <Button size="sm" variant="secondary" onClick={() => setAsking('cancel')}>
              Cancel this deployment
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!approval || busy || plan.loading || reread !== 'no' || !!why}
              onClick={() => {
                setChanged(false)
                setSnap(data ?? null)
                setAsking('approve')
              }}
            >
              Approve and deploy
            </Button>
          </>
        }
      />
      {why ? <p className="iii-cloud-held-why">{why}</p> : null}

      {changed ? (
        <Notice
          variant="warn"
          headline="The plan changed while you were reviewing it"
          detail="What approving creates may be different now. Read what it creates below, then approve again."
        />
      ) : null}
      {refused ? (
        <Notice
          variant="warn"
          headline={stalePlan(refused) ? 'The plan changed since you opened it' : "iii cloud didn't approve it"}
          detail={refused.message}
          action={
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                setRefused(null)
                plan.refetch()
              }}
            >
              Read the plan again
            </Button>
          }
        />
      ) : null}
      {plan.error && !data ? (
        <ReadError headline="The plan could not be read" detail={plan.error.message} retry={plan.refetch} />
      ) : null}
      {!data && !plan.error ? (
        <cl.Panel flush title="What it creates" role="region" aria-label="What it creates">
          <SkelRows rows={2} />
        </cl.Panel>
      ) : null}

      {p ? (
        <>
          <cl.Panel flush title="What it creates" count={p.resources.length}>
            {p.resources.length ? (
              <ul className="iii-cloud-held-rows" aria-label="Resources">
                {p.resources.map((r) => (
                  <ResourceRow
                    key={`${r.kind}:${r.alias}`}
                    r={r}
                    anchor={(() => {
                      const c = layout?.connections.find((x) => x.resource === r)
                      return c && layout ? layout.anchorOf(c) : r.postgres?.anchor
                    })()}
                    busy={busy}
                    onTier={(tier) => change(() => setPostgresTier(host, status, envId, r.alias, tier))}
                  />
                ))}
              </ul>
            ) : (
              <p className="iii-cloud-held-none">The plan creates no resources.</p>
            )}
            {p.resources.some(choosableTier) ? <p className="iii-cloud-held-help">{saved}</p> : null}
          </cl.Panel>

          {layout ? (
            <cl.Panel title="Postgres layout" count={plural(layout.connections.length, 'connection')}>
              {layout.movable.length ? (
                <div className="iii-cloud-held-presets">
                  <cl.Segmented<PresetKey | 'custom'>
                    label="Postgres layout"
                    value={layout.preset ?? 'custom'}
                    options={layout.keys.map((k) => ({ value: k, label: PRESET_NAME[k] }))}
                    onChange={(k) => {
                      if (k !== 'custom') onLayout(layout.entriesOf(k))
                    }}
                  />
                  <span className="iii-cloud-held-help">
                    {layout.preset
                      ? PRESET_HELP[layout.preset]
                      : 'A custom layout: each alias below has its own choice.'}
                  </span>
                </div>
              ) : null}
              <ul className="iii-cloud-held-alias" aria-label="Where each alias lands">
                {layout.connections.map((c) => {
                  const anchor = layout.anchorOf(c)
                  const isMain = c === layout.main
                  return (
                    <li key={c.alias}>
                      <Mono>{c.alias}</Mono>
                      {isMain || c.locked || !anchor ? (
                        <span className="iii-cloud-held-help">
                          {landsIn(c.resource, c.place, anchor)}
                          {c.locked ? `. ${c.locked}` : ''}
                        </span>
                      ) : (
                        <cl.Segmented<'same' | 'database'>
                          label={`Where ${c.alias} lands`}
                          value={c.place.placement === 'same' ? 'same' : 'database'}
                          options={[
                            { value: 'same', label: `Same data as ${anchor}` },
                            { value: 'database', label: 'Own database' },
                          ]}
                          onChange={(v) => {
                            if (busy || v === (c.place.placement === 'same' ? 'same' : 'database')) return
                            onLayout([
                              v === 'same'
                                ? { alias: c.alias, placement: 'same', anchor }
                                : { alias: c.alias, placement: 'database' },
                            ])
                          }}
                        />
                      )}
                    </li>
                  )
                })}
              </ul>
              <p className="iii-cloud-held-help">{saved}</p>
              <p className="iii-cloud-held-help">
                Connections in the same database share its migrations and triggers; each has a login of its own. An
                alias's place stays once an environment creates it, in every environment.
              </p>
            </cl.Panel>
          ) : null}
          {failed ? (
            <Notice
              variant="warn"
              headline="That change was not made"
              detail={failed.message}
              action={
                <Button size="sm" variant="secondary" onClick={plan.refetch}>
                  Read the plan again
                </Button>
              }
            />
          ) : null}

          {p.overrides?.length ? (
            <cl.Panel flush title="Settings the compose file replaces" count={p.overrides.length}>
              <ul className="iii-cloud-held-rows" aria-label="Overrides">
                {p.overrides.map((o) => (
                  <li key={o.setting} className="iii-cloud-held-row">
                    <Mono>{o.setting}</Mono>
                    <span className="iii-cloud-held-cols">
                      <span>
                        <span className="iii-cloud-held-help">Set in iii cloud</span>
                        <cl.CodeLine>{JSON.stringify(o.console)}</cl.CodeLine>
                      </span>
                      <span>
                        <span className="iii-cloud-held-help">The compose file says</span>
                        <cl.CodeLine>{JSON.stringify(o.file)}</cl.CodeLine>
                      </span>
                    </span>
                  </li>
                ))}
              </ul>
            </cl.Panel>
          ) : null}

          {p.issues.length ? (
            <cl.Panel flush title="Plan issues" count={p.issues.length}>
              <ul className="iii-cloud-held-rows" aria-label="Plan issues">
                {p.issues.map((i, n) => {
                  const w = issueWords(i)
                  return (
                    <li key={`${i.code}-${n}`} className="iii-cloud-held-row" data-issue="">
                      <cl.Stamp tone={i.severity === 'block' ? 'alert' : 'warn'}>
                        {i.severity === 'block' ? 'Blocks' : 'Warns'}
                      </cl.Stamp>
                      <span className="iii-cloud-held-issue">
                        {w.where ? <Mono>{w.where}</Mono> : null} {w.what}
                        {i.fix ? <span className="iii-cloud-held-help"> {i.fix}</span> : null}
                      </span>
                    </li>
                  )
                })}
              </ul>
            </cl.Panel>
          ) : null}
        </>
      ) : null}

      {snap && env?.production ? (
        <TypedConfirm
          open={asking === 'approve'}
          onOpenChange={(o) => !o && setAsking(null)}
          name={envName}
          title={`Approve and deploy #${number} to ${envName}?`}
          description={approvalCopy(snap.plan, number, envName)}
          confirmLabel="Approve and deploy"
          onConfirm={approve}
        />
      ) : snap ? (
        <ConfirmDialog
          open={asking === 'approve'}
          onOpenChange={(o) => !o && setAsking(null)}
          title={`Approve and deploy #${number} to ${envName}?`}
          description={approvalCopy(snap.plan, number, envName)}
          confirmLabel="Approve and deploy"
          cancelLabel="Not yet"
          onConfirm={approve}
        />
      ) : null}
      <ConfirmDialog
        open={layoutAsk !== null}
        onOpenChange={(o) => !o && setLayoutAsk(null)}
        title={`Change the Postgres layout of ${project}?`}
        description={`It is saved at once, before anything is approved, and every environment of ${project} uses it on its next deploy.`}
        confirmLabel="Change the layout"
        cancelLabel="Not yet"
        onConfirm={async () => {
          const entries = layoutAsk
          if (entries) await change(() => setPostgresLayout(host, status, envId, entries))
        }}
      />
      <ConfirmDialog
        open={asking === 'cancel'}
        onOpenChange={(o) => !o && setAsking(null)}
        title={`Cancel deployment #${number}?`}
        description="iii cloud drops it. What serves now keeps serving. Nothing is deleted."
        confirmLabel={`Cancel deployment #${number}`}
        cancelLabel="Keep it"
        tone="danger"
        onConfirm={cancel}
      />
    </div>
  )
}

/** A new Postgres database whose tier the person can pick. */
const choosableTier = (r: PlanResource) =>
  isConnection(r) &&
  (r.action === 'create' || r.action === 'rename_candidate') &&
  r.postgres?.database !== 'attach' &&
  !r.postgres?.tier_fixed &&
  (r.postgres?.placement ?? 'database') === 'database'

/** One resource of the plan: what it is, what happens to it, and for a new Postgres database its place and tier. */
function ResourceRow({
  r,
  anchor,
  busy,
  onTier,
}: {
  r: PlanResource
  anchor: string | undefined
  busy: boolean
  onTier: (t: PostgresTier) => void
}) {
  const tier = r.postgres?.tier ?? 'shared'
  const postgres = isConnection(r)
  const choosable = choosableTier(r)
  return (
    <li className="iii-cloud-held-row">
      <span className="iii-cloud-held-name">
        <Mono>{r.alias}</Mono>
        <cl.Chip>{KIND_WORD[r.kind] ?? r.kind}</cl.Chip>
        <cl.Stamp tone={r.action === 'create' ? 'warn' : undefined}>{ACTION_WORD[r.action]}</cl.Stamp>
        {r.mode === 'external' ? <cl.Stamp>Your own</cl.Stamp> : null}
      </span>
      <span className="iii-cloud-held-where">
        {postgres ? <span>{landsIn(r, placeOf(r), anchor)}</span> : null}
        {r.binding ? <Mono>{r.binding}</Mono> : null}
      </span>
      <span className="iii-cloud-held-tier">
        {choosable ? (
          <cl.Segmented<PostgresTier>
            label={`Tier of ${r.alias}`}
            value={tier}
            options={(['shared', 'dedicated'] as const).map((t) => ({ value: t, label: TIER_WORD[t] }))}
            onChange={(t) => !busy && t !== tier && onTier(t)}
          />
        ) : postgres ? (
          <cl.Chip>{r.postgres?.database === 'attach' ? 'Attached' : TIER_WORD[tier]}</cl.Chip>
        ) : null}
      </span>
    </li>
  )
}
