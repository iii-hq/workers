// The cloud's reads and changes the cloud-look screens use, typed from cloud-v1.yaml. A read is a hook over
// `useCloud` (GET through `iii-cloud::api`); a change is a function over `cloudWrite` (`iii-cloud::api::write`),
// the person's own: a button on the page, asked first when it stops, restarts, rotates, deletes or creates.
// Never here: a group's size or replicas (the customer's choice, made in iii cloud), temporary credentials,
// usage and billing, API keys, invitations and notifications (the worker's session cannot reach them).
// `GET /events` is a Server-Sent stream `iii-cloud::api` cannot carry: the page follows it through `follow.ts`.

import type { Host } from '@iii-dev/console-ui'
import { cloudWrite, useCloud } from './api'
import type {
  CiRun,
  CloudDeployment,
  CloudResource,
  ConfigDiff,
  ConfigDraftEdit,
  ConfigVersion,
  ConfigVersionList,
  ConfigView,
  DeploymentStats,
  Domain,
  DomainList,
  EnvHealth,
  EnvMachines,
  EnvTraffic,
  LogFacets,
  MachineUsage,
  PlanResult,
  PlanReview,
  PostgresLayoutEntry,
  PostgresTier,
  ProjectsSummary,
  ResourceKind,
  ResourceList,
  ScaleEvents,
  Status,
  TrafficPeriod,
} from './types'

/** `?a=b&c=d` of the params that have a value; empty when none do. */
export function query(params: Record<string, string | number | undefined | null>): string {
  const q = new URLSearchParams()
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== '') q.set(k, String(v))
  const s = q.toString()
  return s ? `?${s}` : ''
}

/** Midnight of the person's day as an ISO instant: what `projects.summary` counts "deployments today" from. */
export const startOfLocalDay = (now: Date = new Date()): string =>
  new Date(now.getFullYear(), now.getMonth(), now.getDate()).toISOString()

/** Minutes east of UTC of the person's time zone, as `deployments.stats` takes `utc_offset`. */
export const utcOffsetMinutes = (now: Date = new Date()): number => -now.getTimezoneOffset()

// ---- Reads ------------------------------------------------------------------------------------------------------
// Each hook reads nothing while `envId` is null (an environment that may not exist yet).

const read = <T>(host: Host, status: Status, envId: string | null, path: string) =>
  useCloud<T>(host, status, envId, envId === null ? null : path)

/** `GET /teams/{team}/projects/summary`: the Projects board; `since` (default: the person's midnight) starts "deployments today". */
export function useProjectsSummary(
  host: Host,
  status: Status,
  period: TrafficPeriod = '24h',
  since: string = startOfLocalDay(),
) {
  return useCloud<ProjectsSummary>(
    host,
    status,
    null,
    `/projects/summary${query({ period, deployments_since: since })}`,
  )
}

/** `GET /traffic`: requests, 5xx and latency bands of the environment, for the Overview's traffic chart. */
export const useTraffic = (host: Host, status: Status, envId: string | null, period: TrafficPeriod = '24h') =>
  read<EnvTraffic>(host, status, envId, `/traffic${query({ period })}`)

/** `GET /health`: the engine and each worker's readiness, restarts and crash loops, with the recent events. */
export const useEnvHealth = (host: Host, status: Status, envId: string | null) =>
  read<EnvHealth>(host, status, envId, '/health')

/** `GET /machines`: the engine, the groups with their sizes and the plan's limits (sizes are shown, never set here). */
export const useEnvMachines = (host: Host, status: Status, envId: string | null) =>
  read<EnvMachines>(host, status, envId, '/machines')

/** `GET /machines/usage`: CPU and memory per group over 48 hours, for the Machines tab's charts. */
export const useMachineUsage = (host: Host, status: Status, envId: string | null) =>
  read<MachineUsage>(host, status, envId, '/machines/usage')

/** `GET /machines/scale-events`: what autoscaling did, newest first (`cursor` reads the next page). */
export const useScaleEvents = (host: Host, status: Status, envId: string | null, cursor?: string) =>
  read<ScaleEvents>(host, status, envId, `/machines/scale-events${query({ cursor })}`)

/** `GET /deployments/stats`: counts by status, days and medians over 7 or 30 days, for the Deployments KPIs. */
export const useDeploymentStats = (
  host: Host,
  status: Status,
  envId: string | null,
  period: '7d' | '30d' = '7d',
  utcOffset: number = utcOffsetMinutes(),
) => read<DeploymentStats>(host, status, envId, `/deployments/stats${query({ period, utc_offset: utcOffset })}`)

/** The filters `logs.facets` takes (those of `logs.query`); each facet counts with every filter but its own. */
export type LogFilters = {
  deployment_id?: string
  source?: string
  worker?: string
  level?: string
  since?: string
  until?: string
  q?: string
  trace_id?: string
}
/** `GET /logs/facets`: how many lines each level, source, worker and deployment would leave, for the Logs filters. */
export const useLogFacets = (host: Host, status: Status, envId: string | null, filters: LogFilters = {}) =>
  read<LogFacets>(host, status, envId, `/logs/facets${query(filters)}`)

/** `GET /config`: every worker's config fields with source, apply mode and draft, for Secrets & variables. */
export const useConfig = (host: Host, status: Status, envId: string | null) =>
  read<ConfigView>(host, status, envId, '/config')

/** `GET /config/versions`: the applied versions, newest first, with status and the groups each restarted. */
export const useConfigVersions = (host: Host, status: Status, envId: string | null) =>
  read<ConfigVersionList>(host, status, envId, '/config/versions')

/** `GET /config/versions/{v}/diff`: what a version changed against the one before it (or `against`). */
export const useConfigDiff = (
  host: Host,
  status: Status,
  envId: string | null,
  version: number | null,
  against?: number,
) =>
  read<ConfigDiff>(
    host,
    status,
    version === null ? null : envId,
    `/config/versions/${version}/diff${query({ against })}`,
  )

/** `GET /domains`: the environment's custom domains with the TXT record each one needs. */
export const useDomains = (host: Host, status: Status, envId: string | null) =>
  read<DomainList>(host, status, envId, '/domains')

/** `GET /resources`: what iii cloud made for the environment, with state, readings and credential rotation (no passwords). */
export const useResources = (host: Host, status: Status, envId: string | null) =>
  read<ResourceList>(host, status, envId, '/resources')

/** The code a plan is read for: a commit, or code a CI sent (`upload`); neither is the branch head. */
export type PlanTarget = { commit?: string; upload?: string }
/** `GET /plan`: the plan with its fingerprint, for the Check and for a held (`needs_action`) deployment's review. */
export const usePlan = (host: Host, status: Status, envId: string | null, target: PlanTarget = {}) =>
  read<PlanReview>(
    host,
    status,
    envId,
    `/plan${query(target.upload ? { upload: target.upload } : { commit: target.commit })}`,
  )

// ---- Changes (the person's) ----------------------------------------------------------------------------------------
// `key` is the change's idempotency key: pass the same one when a click may repeat (a retry after a timeout).

const resourcePath = (resourceId: string) => `/resources/${encodeURIComponent(resourceId)}`

/** `POST /machines/engine/restart` (202): the engine restarts; workers reconnect on their own. */
export const restartEngine = (host: Host, status: Status, envId: string, key?: string) =>
  cloudWrite<void>(host, status, envId, 'POST', '/machines/engine/restart', undefined, key)

/** `POST /machines/groups/{group}/restart` (202): every worker of the group restarts and reads its variables again. */
export const restartGroup = (host: Host, status: Status, envId: string, group: string, key?: string) =>
  cloudWrite<void>(host, status, envId, 'POST', `/machines/groups/${encodeURIComponent(group)}/restart`, undefined, key)

/** `POST /machines/stop` (202): every group and the engine stop; resources and data stay. */
export const stopEnvironment = (host: Host, status: Status, envId: string, key?: string) =>
  cloudWrite<void>(host, status, envId, 'POST', '/machines/stop', undefined, key)

/** `POST /machines/start` (202): the engine and the current release start again. */
export const startEnvironment = (host: Host, status: Status, envId: string, key?: string) =>
  cloudWrite<void>(host, status, envId, 'POST', '/machines/start', undefined, key)

/** `PATCH /config/draft`: sets fields by worker and key (`null` resets one); nothing applies until `applyConfig`. */
export const saveConfigDraft = (host: Host, status: Status, envId: string, workers: ConfigDraftEdit, key?: string) =>
  cloudWrite<ConfigView>(host, status, envId, 'PATCH', '/config/draft', { workers }, key)

/** `POST /config/apply`: the draft becomes a new version; a 409 means someone applied after `expectedVersion`. */
export const applyConfig = (host: Host, status: Status, envId: string, expectedVersion: number, key?: string) =>
  cloudWrite<ConfigVersion>(host, status, envId, 'POST', '/config/apply', { expected_version: expectedVersion }, key)

/** `POST /config/versions/{v}/restore`: a Good version's values become a new version (same check as apply). */
export const restoreConfigVersion = (
  host: Host,
  status: Status,
  envId: string,
  version: number,
  expectedVersion: number,
  key?: string,
) =>
  cloudWrite<ConfigVersion>(
    host,
    status,
    envId,
    'POST',
    `/config/versions/${version}/restore`,
    { expected_version: expectedVersion },
    key,
  )

/** `POST /domains` (201): the domain, waiting for its TXT record. */
export const addDomain = (host: Host, status: Status, envId: string, hostname: string, key?: string) =>
  cloudWrite<Domain>(host, status, envId, 'POST', '/domains', { hostname: hostname.trim().toLowerCase() }, key)

/** `POST /domains/{id}/check`: reads the TXT record now and answers the domain with its new status. */
export const checkDomain = (host: Host, status: Status, envId: string, domainId: string, key?: string) =>
  cloudWrite<Domain>(host, status, envId, 'POST', `/domains/${encodeURIComponent(domainId)}/check`, undefined, key)

/** `DELETE /domains/{id}` (204): the domain stops serving at once. */
export const removeDomain = (host: Host, status: Status, envId: string, domainId: string, key?: string) =>
  cloudWrite<void>(host, status, envId, 'DELETE', `/domains/${encodeURIComponent(domainId)}`, undefined, key)

/** What a rotation may carry; `force` revokes the old credential early and needs `confirm_impact` with the exact `affected_deployment_ids`. */
export type RotateOptions = {
  credential_id?: string
  force?: boolean
  confirm_impact?: boolean
  affected_deployment_ids?: string[]
}
/** `POST /resources/{id}/rotate-credentials` (202): a managed Postgres gets a new login; answers the rotation's id. */
export const rotateCredentials = (
  host: Host,
  status: Status,
  envId: string,
  resourceId: string,
  options?: RotateOptions,
  key?: string,
) =>
  cloudWrite<{ id: string }>(
    host,
    status,
    envId,
    'POST',
    `${resourcePath(resourceId)}/rotate-credentials`,
    options,
    key,
  )

/** `POST /resources/{id}/bind`: an Unused resource keeps its data under a new alias (`credentialId` when it has several). */
export const bindResource = (
  host: Host,
  status: Status,
  envId: string,
  resourceId: string,
  alias: string,
  credentialId?: string,
  key?: string,
) =>
  cloudWrite<CloudResource>(
    host,
    status,
    envId,
    'POST',
    `${resourcePath(resourceId)}/bind`,
    { alias, ...(credentialId ? { credential_id: credentialId } : {}) },
    key,
  )

/** `POST /resources/{id}/detach`: only this alias goes; data and the other bindings stay (the resource becomes Unused). */
export const detachResource = (
  host: Host,
  status: Status,
  envId: string,
  resourceId: string,
  alias: string,
  key?: string,
) => cloudWrite<CloudResource>(host, status, envId, 'POST', `${resourcePath(resourceId)}/detach`, { alias }, key)

/** `POST /resources` (201) with `placement: schema`: Add schema, a schema named `alias` in `anchor`'s database. */
export const addSchema = (host: Host, status: Status, envId: string, alias: string, anchor: string, key?: string) =>
  cloudWrite<CloudResource>(
    host,
    status,
    envId,
    'POST',
    '/resources',
    { kind: 'database' satisfies ResourceKind, alias, placement: 'schema', anchor },
    key,
  )

/** `POST /plan/use-existing`: a resource goes between Managed and Use existing; answers the recomputed plan. */
export const setUseExisting = (
  host: Host,
  status: Status,
  envId: string,
  kind: ResourceKind,
  alias: string,
  existing: boolean,
  key?: string,
) => cloudWrite<PlanResult>(host, status, envId, 'POST', '/plan/use-existing', { kind, alias, existing }, key)

/** `POST /plan/postgres-layout`: where each Postgres alias goes (one call with every alias that changes). */
export const setPostgresLayout = (
  host: Host,
  status: Status,
  envId: string,
  aliases: PostgresLayoutEntry[],
  key?: string,
) => cloudWrite<PlanResult>(host, status, envId, 'POST', '/plan/postgres-layout', { aliases }, key)

/** `POST /plan/postgres-tier`: the tier a database not created yet is created on. */
export const setPostgresTier = (
  host: Host,
  status: Status,
  envId: string,
  alias: string,
  tier: PostgresTier,
  key?: string,
) => cloudWrite<PlanResult>(host, status, envId, 'POST', '/plan/postgres-tier', { alias, tier }, key)

/**
 * What approving a held plan covers: new resources and settings the compose file replaces. `fingerprint` and
 * `commit` are the plan on screen: the approval applies that plan and no other (`If-Match`).
 */
export type Approval = { resources: boolean; overrides: boolean; fingerprint?: string; commit?: string }

/** One approval is everything the plan waits for: creating resources, replacing settings (as the console's `approvalOf`). */
export const approvalOf = ({ plan, fingerprint }: PlanReview): Approval => ({
  resources: plan.resources.some((r) => r.action === 'create'),
  overrides: (plan.overrides?.length ?? 0) > 0,
  fingerprint,
  commit: plan.source.commit,
})

/** The `POST /deployments` body and `If-Match` of an approval (pure, so the page and the tests agree). */
export function deploymentRequest(approval: Approval, target: PlanTarget & { ci?: CiRun } = {}) {
  const needs = approval.resources || approval.overrides
  return {
    body: {
      confirm_resources: approval.resources,
      confirm_overrides: approval.overrides,
      // An upload's plan names `upload:…` as its commit, which is no commit to send.
      ...(target.upload
        ? { upload: target.upload, ...(target.ci ? { ci: target.ci } : {}) }
        : { commit: target.commit ?? approval.commit }),
    },
    ifMatch: needs ? approval.fingerprint : undefined,
  }
}

/**
 * `POST /deployments`: creates the deployment of a held plan, confirming what the plan lists. A plan that
 * changed since it was read is refused (409 `stalePlan`): read `usePlan` again and ask the person again.
 */
export function createDeployment(
  host: Host,
  status: Status,
  envId: string,
  approval: Approval,
  target: PlanTarget & { ci?: CiRun } = {},
  key?: string,
) {
  const { body, ifMatch } = deploymentRequest(approval, target)
  return cloudWrite<CloudDeployment>(host, status, envId, 'POST', '/deployments', body, key, ifMatch)
}
