/** The calls the page makes to `control-plane::*`, each typed by ARCHITECTURE §4.2. */

import type { ExtensionIii } from '@iii-dev/console-ui'
import type { CloudChoice } from './cloud-links'
import type { Fix } from './fix-ready'
import { isTogether } from './model'
import type {
  ActivitySummary,
  AttentionItem,
  CloudConnection,
  Command,
  Explain,
  Federation,
  FederationChange,
  GetResponse,
  GraphResponse,
  HistoryEntry,
  HistoryPage,
  Lease,
  PoliciesResponse,
  ListResponse,
  Preview,
  PreviewTarget,
  ProjectRow,
  RemoteRequest,
  ResourcesSummary,
  StatusResponse,
  ThreadAnswer,
  UsagePoint,
} from './types'

/** Every function and event the page watches, by id. */
export const LIVE_EVENTS = [
  'control-plane::on-activity-created',
  'control-plane::on-activity-changed',
  'control-plane::on-activity-finished',
  'control-plane::on-attention-required',
  'control-plane::on-federation-changed',
] as const

/** The Sharing read also follows iii cloud: it removes a machine on its own. */
export const FEDERATION_EVENTS = [...LIVE_EVENTS, 'iii-cloud::on-change'] as const

export const SAMPLE_EVENTS = ['control-plane::on-resources-sampled', 'control-plane::on-resource-pressure'] as const

export interface WorkSnapshot {
  active: ActivitySummary[]
  completed: ActivitySummary[]
  /** What is asked, is stuck or went wrong. */
  attention: AttentionItem[]
  /** Works in the same folder: said on their row, and nowhere else (D-184). */
  together: AttentionItem[]
  openAttention: number
  projects: ProjectRow[]
  status: StatusResponse
  at: number
}

const LIMIT = 500

const ENDED = new Set(['stopped', 'completed', 'failed'])

/**
 * The whole Work view in one pass. A part that does not answer never fails the page, nor takes away what is still
 * there: it stays as it was `before`.
 */
export async function fetchWork(iii: ExtensionIii, before: WorkSnapshot | null = null, now = Date.now()): Promise<WorkSnapshot> {
  // One round trip: each read stands alone.
  const [active, status, completed, attention, projects, containers] = await Promise.all([
    iii.call<ListResponse>('control-plane::activities::list', { filter: { state: 'active' }, limit: LIMIT }),
    iii.call<StatusResponse>('control-plane::status', {}),
    iii
      .call<ListResponse>('control-plane::activities::list', {
        filter: { state: 'terminal' },
        order: 'recent',
        limit: 20,
      })
      .catch(() => null),
    iii
      .call<{ items: AttentionItem[]; open_count: number }>('control-plane::attention::list', {
        state: 'open',
        limit: 100,
      })
      .catch(() => null),
    iii.call<{ projects: ProjectRow[] }>('control-plane::projects::list', {}).catch(() => null),
    // A stopped container is kept 24 h with Restart only; the default list hides it, so ask for it by provider.
    iii.call<ListResponse>('control-plane::activities::list', { filter: { state: 'all', provider: 'containers' }, limit: LIMIT }).catch(() => null),
  ])
  const seen = new Set(active.activities.map((a) => a.id))
  // One that left Docker (`removed`, a `--rm` run) has nothing to restart: it leaves the list.
  const hadStopped = () => (before?.active ?? []).filter((a) => a.provider === 'containers' && ENDED.has(a.observed_state))
  const stoppedContainers = (containers?.activities ?? hadStopped()).filter((a) => !seen.has(a.id) && a.reason !== 'removed')
  return {
    active: [...active.activities, ...stoppedContainers],
    // A worker that stopped cleanly is not news; one that failed still is.
    completed: (completed?.activities ?? before?.completed ?? []).filter((a) => !(a.kind.startsWith('worker.') && a.observed_state !== 'failed')),
    attention: attention?.items?.filter((i) => !isTogether(i)) ?? before?.attention ?? [],
    together: attention?.items?.filter(isTogether) ?? before?.together ?? [],
    openAttention: attention?.open_count ?? before?.openAttention ?? 0,
    projects: projects?.projects ?? before?.projects ?? [],
    status: { ...status, state: active.status ?? status.state },
    at: now,
  }
}

export function fetchResources(iii: ExtensionIii): Promise<ResourcesSummary> {
  return iii.call<ResourcesSummary>('control-plane::resources::summary', {})
}

/** Each core's own load, from the system worker. A core with no second reading yet makes the ruler wait. */
export async function fetchCores(iii: ExtensionIii): Promise<number[] | null> {
  const { cpu } = await iii.call<{ cpu: { cores?: (number | null)[] } }>('system::snapshot', {})
  const cores = cpu.cores ?? []
  return cores.length > 0 && cores.every((c): c is number => c != null) ? (cores as number[]) : null
}

export function fetchGraph(iii: ExtensionIii, activityId: string): Promise<GraphResponse> {
  return iii.call<GraphResponse>('control-plane::activities::graph', { activity_id: activityId, depth: 2 })
}

export interface DetailSnapshot {
  get: GetResponse
  explain: Explain
  history: HistoryEntry[]
  usage: UsagePoint[]
  /** What a fix did here with no approval, the newest 500; null when it couldn't be read. */
  alone: { entries: HistoryEntry[]; cursor: string | null } | null
}

/** The entries of what a fix did with no approval. */
const DONE_ALONE = ['file_changed_by_the_fix', 'sent_by_the_fix']

export async function fetchDetail(iii: ExtensionIii, activityId: string): Promise<DetailSnapshot> {
  const [get, explain, history, usage, alone] = await Promise.all([
    iii.call<GetResponse>('control-plane::activities::get', { activity_id: activityId }),
    iii.call<Explain>('control-plane::activities::explain', { activity_id: activityId }),
    iii
      .call<{ entries: HistoryEntry[] }>('control-plane::activities::history', { activity_id: activityId, limit: 100 })
      .catch(() => null),
    iii
      .call<{ series: UsagePoint[] }>('control-plane::resources::usage', { activity_id: activityId, window: '30m' })
      .catch(() => null),
    iii
      .call<NonNullable<DetailSnapshot['alone']>>('control-plane::activities::history', { activity_id: activityId, types: DONE_ALONE, limit: 500 })
      .catch(() => null),
  ])
  return { get, explain, history: history?.entries ?? [], usage: usage?.series ?? [], alone }
}

export function requestPreview(
  iii: ExtensionIii,
  action: string,
  target: PreviewTarget,
  includeShared: boolean,
): Promise<Preview> {
  return iii.call<Preview>('control-plane::commands::preview', {
    action,
    target,
    include_shared: includeShared,
  })
}

export type StaleAnswer = { status: 'preview_stale'; preview: Preview }
export type ExecuteResponse = Command | StaleAnswer

/**
 * The plan changed while the person decided. A command also carries a `preview` (the id and hash it ran from), so
 * only the status tells a stale answer from a command.
 */
export function isStale(answer: ExecuteResponse): answer is StaleAnswer {
  return answer.status === 'preview_stale'
}

export function executePreview(iii: ExtensionIii, previewId: string, key: string): Promise<ExecuteResponse> {
  return iii.call<ExecuteResponse>('control-plane::commands::execute', { preview_id: previewId, idempotency_key: key })
}

export function getCommand(iii: ExtensionIii, id: string): Promise<Command> {
  return iii.call<Command>('control-plane::commands::get', { command_id: id })
}

/** One item with what its list leaves out: the arguments of a call, all a command would touch. */
export function fetchItem(iii: ExtensionIii, itemId: string): Promise<AttentionItem> {
  return iii.call('control-plane::attention::get', { item_id: itemId })
}

interface Responded {
  status: string
  reason?: string
  message?: string
  preview?: Preview
}

/** The control plane says in words why an answer was not taken. When nothing came from it, these do: never the engine's error. */
export function respond(iii: ExtensionIii, itemId: string, actionId: string, input?: unknown): Promise<Responded> {
  return iii.call<Responded>('control-plane::attention::respond', { item_id: itemId, action_id: actionId, input }).catch((cause: unknown) => {
    const code = String((cause as { code?: unknown } | null)?.code).toLowerCase()
    if (code === 'timeout' || code === 'invocation_stopped')
      throw new Error('The machine did not respond in time: your answer may or may not have counted. If this stays open, try again.')
    if (code === 'function_not_found') throw new Error('Nothing was decided: the machine did not respond. Try again.')
    throw cause
  })
}

export function fetchResolved(iii: ExtensionIii): Promise<AttentionItem[]> {
  return iii
    .call<{ items: AttentionItem[] }>('control-plane::attention::list', { state: 'resolved', limit: 50 })
    .then((r) =>
      r.items
        .filter((i) => !isTogether(i))
        // They come by when they were asked: a person looks for what was answered last.
        .sort((a, b) => (b.resolved_at ?? 0) - (a.resolved_at ?? 0))
        .slice(0, 12),
    )
}

/** What the machine recorded of these items: open again, or closed, how and by whom. */
export function fetchRecords(iii: ExtensionIii, ids: readonly string[]): Promise<AttentionItem[]> {
  return iii
    .call<{ items: AttentionItem[] }>('control-plane::attention::list', { state: 'all', limit: 200 })
    .then((r) => r.items.filter((i) => ids.includes(i.id)))
}

export interface ResourcesView {
  summary: ResourcesSummary
  cpu: UsagePoint[]
  leases: Lease[]
}

export async function fetchResourcesView(iii: ExtensionIii): Promise<ResourcesView> {
  const [summary, usage, leases] = await Promise.all([
    fetchResources(iii),
    iii.call<{ series: UsagePoint[] }>('control-plane::resources::usage', { window: '30m' }).catch(() => null),
    iii.call<{ leases: Lease[] }>('control-plane::resources::reservations', {}).catch(() => null),
  ])
  return { summary, cpu: usage?.series ?? [], leases: leases?.leases ?? [] }
}

export function fetchHistoryPage(iii: ExtensionIii, types: string[] | null, cursor: string | null): Promise<HistoryPage> {
  return iii.call<HistoryPage>('control-plane::activities::history', { types: types ?? undefined, cursor: cursor ?? undefined, limit: 50 })
}

export function fetchPolicies(iii: ExtensionIii): Promise<PoliciesResponse> {
  return iii.call<PoliciesResponse>('control-plane::policies::get', {})
}

// --- sharing ---------------------------------------------------------------------

/** The fixes of this machine, as iii cloud's worker says them. Without it, or with an older one, there are none. */
export function fetchFixes(iii: ExtensionIii): Promise<Fix[]> {
  // Each folder asked for would have its projects read too; the fixes are of every folder.
  return iii.call<{ fixes?: Fix[] }>('iii-cloud::project::status', { folders: [] }).then((s) => s?.fixes ?? [], () => [])
}

export function fetchFederation(iii: ExtensionIii): Promise<Federation> {
  return iii.call<Federation>('control-plane::federation::get', {})
}

/** Only a person's click calls this: the console's calls are local. */
export function setFederation(iii: ExtensionIii, change: FederationChange): Promise<Federation> {
  return iii.call<Federation>('control-plane::federation::set', { ...change })
}

export interface SharedViewAnswer {
  contract: number
  revision: number
  generated_at: number
  machine: Record<string, unknown>
  projects: Record<string, unknown>[]
  activities: Record<string, unknown>[]
  attention: Record<string, unknown>[]
}

export function fetchSharedView(iii: ExtensionIii): Promise<SharedViewAnswer> {
  return iii.call<SharedViewAnswer>('control-plane::federation::view', {})
}

export function fetchCloudRequests(iii: ExtensionIii): Promise<RemoteRequest[]> {
  return iii
    .call<{ commands: RemoteRequest[] }>('control-plane::commands::list', { origin: 'cloud', limit: 20 })
    .then((r) => r.commands)
}

export function connectCloud(iii: ExtensionIii): Promise<CloudConnection> {
  return iii.call<CloudConnection>('iii-cloud::connect', { method: 'browser' })
}

export function cloudConnection(iii: ExtensionIii): Promise<CloudConnection> {
  return iii.call<{ connection: CloudConnection }>('iii-cloud::status', {}).then((s) => s.connection)
}

/** The projects of every team the person is in now, read as the person: `connection.teams` may be older than a team. */
export async function fetchCloudChoices(iii: ExtensionIii): Promise<CloudChoice[]> {
  const connection = await cloudConnection(iii)
  if (connection.status !== 'connected') throw new Error('Sign in to iii cloud to choose a project.')
  const { teams } = await readCloud<{ teams?: CloudChoice['team'][] }>(iii, '/me')
  const projects = await Promise.all(
    (teams ?? []).map(async ({ id, name, slug }) => {
      const board = await readCloud<{ projects?: CloudProjectRow[] }>(iii, `/teams/${id}/projects`)
      return (board.projects ?? []).filter((p) => !p.delete_after).map((p) => ({ id: p.id, name: p.name, team: { id, name, slug }, repository: p.repository?.full_name ?? null }))
    }),
  )
  return projects.flat()
}

async function readCloud<T>(iii: ExtensionIii, path: string): Promise<T> {
  const answer = await iii.call<{ status: number; body: T }>('iii-cloud::api', { method: 'GET', path })
  if (answer.status >= 400) throw new Error("iii cloud didn't answer. Try again in a moment.")
  return answer.body
}

interface CloudProjectRow {
  id: string
  name: string
  repository?: { full_name: string } | null
  delete_after?: string | null
}

// --- messages (A24, A26, A30) ------------------------------------------------------

/** The thread of a message: its newest messages, or those just before `before`, and what the panel needs to answer it. */
export function fetchThread(iii: ExtensionIii, threadId: string, before?: string): Promise<ThreadAnswer> {
  return iii.call<ThreadAnswer>('control-plane::messages::thread', { thread_id: threadId, limit: 100, newest: true, ...(before ? { before } : {}) })
}

/** After the item is closed, the box sends through the thread. A refusal comes back in the answer. */
export function sendToThread(iii: ExtensionIii, threadId: string, text: string): Promise<{ status?: string; refused?: { reason?: string } | null; reason?: string }> {
  return iii.call('control-plane::messages::send', { thread_id: threadId, text })
}
