// Review plan: a deployment iii cloud holds for the person (`needs_action`: its plan creates resources or lists
// overrides) is read, adjusted and approved here, as the console's "Review plan" does. Approving is the person's own
// write (`createDeployment`, with the plan's fingerprint as `If-Match`): nothing here is callable by an agent.
// The route is the Deploy route with `review: true`; the deployment may be only in iii cloud's list.
import { Button, ConfirmDialog, Skeleton } from '@iii-dev/console-ui'
import { useState } from 'react'
import { cloudWrite, useDeployments } from './api'
import { clock } from './asked'
import * as cl from './cloud'
import { approvalOf, createDeployment, setPostgresLayout, setPostgresTier, usePlan } from './cloudData'
import { useMembers } from './EnvDeploys'
import { issueWords } from './EnvSide'
import { hubOf, LOCKED_WHY, useLocked } from './hub'
import { deployOrigin, plural, sha7 } from './model'
import { LinkButton, Mono, Notice } from './parts'
import type { AreaProps } from './route'
import type {
  CloudDeployment,
  FullPlan,
  PlanResource,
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
  const local = status.deploys.find((d) => d.id === deployId)
  const feed = useDeployments(host, status, envId)
  const members = useMembers(host, status, feed.data ?? null)
  const cloud: CloudDeployment | undefined = feed.data?.deployments.find((d) => d.id === deployId)
  const commit = cloud?.commit.sha ?? local?.commit.sha
  const plan = usePlan(host, status, envId, { commit })
  const locked = useLocked(host, status)
  const [asking, setAsking] = useState<'approve' | 'cancel' | null>(null)
  const [busy, setBusy] = useState(false)
  const [refused, setRefused] = useState<Refusal | null>(null)
  const [failed, setFailed] = useState<Refusal | null>(null)
  const [now] = useState(() => Date.now())
  // One key per plan read: a click repeated after a timeout asks iii cloud once.
  const key = plan.data?.fingerprint ?? ''
  const [keys] = useState(() => new Map<string, string>())
  const keyOf = () => keys.get(key) ?? keys.set(key, crypto.randomUUID()).get(key)

  const env = status.project?.environments.find((e) => e.id === envId)
  const envName = env?.name ?? 'the environment'
  const project = status.project?.cloud_project?.name ?? status.project?.repository ?? 'Project'
  // Held when either record says so: the worker's and iii cloud's list are read apart, and the write itself is checked.
  const state = local?.status === 'needs_action' ? 'needs_action' : (cloud?.status ?? local?.status)
  const number = cloud?.number ?? local?.number
  const consoleUrl = local?.console_url

  if (!state || number === undefined) {
    return feed.loading || feed.data === null ? (
      <Skeleton className="iii-cloud-skeleton" />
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

  const created = cloud?.created_at ?? local?.created_at ?? new Date(now).toISOString()
  const branch = cloud?.commit.branch
  const origin = deployOrigin(status, { id: deployId, type: cloud?.type ?? local?.type }, cloud, members)
  const message = (cloud?.commit.message ?? local?.commit.message)?.split('\n')[0]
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

  // A change of the layout or a tier recomputes the plan: the page reads it again for the new fingerprint.
  const change = async (write: () => Promise<unknown>) => {
    setBusy(true)
    setFailed(null)
    try {
      await write()
      plan.refetch()
    } catch (e) {
      setFailed(refusalOf(e))
    } finally {
      setBusy(false)
    }
  }
  const approve = async () => {
    if (!data || !approval) return
    setRefused(null)
    try {
      const out = await createDeployment(host, status, envId, approval, { commit: approval.commit }, keyOf())
      void hubOf(host).refresh(true)
      go({ at: 'deploy', env: envId, ...(out?.id ? { deploy: out.id } : {}) })
    } catch (e) {
      setRefused(refusalOf(e))
      plan.refetch()
    }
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
            {consoleUrl ? <LinkButton href={consoleUrl}>Open in iii cloud</LinkButton> : null}
            <Button size="sm" variant="secondary" onClick={() => setAsking('cancel')}>
              Cancel this deployment
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!approval || busy || !!why}
              onClick={() => setAsking('approve')}
            >
              Approve and deploy
            </Button>
          </>
        }
      />
      {why ? <p className="iii-cloud-held-why">{why}</p> : null}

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
        <Notice
          variant="warn"
          headline="The plan could not be read"
          detail={plan.error.message}
          action={
            <Button size="sm" variant="secondary" onClick={plan.refetch}>
              Read the plan again
            </Button>
          }
        />
      ) : null}
      {!data && !plan.error ? <Skeleton className="iii-cloud-skeleton" /> : null}

      {p ? (
        <>
          <cl.Panel flush title="What it creates" count={p.resources.filter((r) => r.action === 'create').length}>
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
                      if (k === 'custom' || busy) return
                      const entries = layout.entriesOf(k)
                      if (entries.length) void change(() => setPostgresLayout(host, status, envId, entries))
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
                            const entry: PostgresLayoutEntry =
                              v === 'same'
                                ? { alias: c.alias, placement: 'same', anchor }
                                : { alias: c.alias, placement: 'database' }
                            void change(() => setPostgresLayout(host, status, envId, [entry]))
                          }}
                        />
                      )}
                    </li>
                  )
                })}
              </ul>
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
                    <li key={`${i.code}-${n}`} className="iii-cloud-held-row">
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

      {p ? (
        <ConfirmDialog
          open={asking === 'approve'}
          onOpenChange={(o) => !o && setAsking(null)}
          title={`Approve and deploy #${number} to ${envName}?`}
          description={approvalCopy(p, number, envName)}
          confirmLabel="Approve and deploy"
          cancelLabel="Not yet"
          onConfirm={approve}
        />
      ) : null}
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
  const choosable =
    postgres &&
    (r.action === 'create' || r.action === 'rename_candidate') &&
    r.postgres?.database !== 'attach' &&
    !r.postgres?.tier_fixed &&
    (r.postgres?.placement ?? 'database') === 'database'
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
