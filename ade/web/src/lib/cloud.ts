/**
 * iii Cloud through this ADE's worker (`ade/src/cloud.rs`): the device
 * sign-in, the team's computers and projects, and a computer's engine socket.
 *
 * The worker holds the app session and relays the page's socket with it as
 * `Authorization: Bearer`, which a browser can't put on a WebSocket; the
 * page only ever sees who is signed in. The routes live on the ADE's own
 * origin, so they answer whichever engine this tab is on.
 */

export interface CloudUser {
  id: string
  email: string
  name?: string | null
  github_login?: string | null
}

export interface CloudTeam {
  id: string
  name: string
  slug?: string
  personal?: boolean
  role?: string
}

export interface CloudSignIn {
  user_code: string
  verification_uri: string
  verification_uri_complete?: string | null
  expires_in: number
  /** Why the sign-in stopped without a session. */
  error?: string | null
}

export interface CloudSession {
  signed_in: boolean
  /** iii Cloud's own console, such as `https://cloud.iii.dev`. */
  cloud_url?: string
  user?: CloudUser
  teams?: CloudTeam[]
  team_id?: string | null
  pending?: CloudSignIn | null
}

export type ComputerState =
  | 'creating'
  | 'starting'
  | 'running'
  | 'stopping'
  | 'stopped'
  | 'failed'

export interface CloudComputer {
  id: string
  name: string
  /** Its console, `https://<name>.iii.cloud`. */
  url: string
  /** Its engine, `wss://<name>.iii.cloud/_iii/ws`. */
  engine_url: string
  size?: string
  memory_gib?: number
  state: ComputerState | string
  failure?: { message: string } | null
  can?: { open?: boolean; operate?: boolean; delete?: boolean }
}

/** One environment of a project, as iii Cloud's Projects page reads it. */
export interface CloudEnvironment {
  id: string
  name: string
  production?: boolean
  status: 'active' | 'stopped' | 'deleting' | string
  /** Its live deployment; null while nothing is live. */
  current?: unknown
}

/** An app deployed on iii Cloud. It is not an engine: it opens there. */
export interface CloudProject {
  id: string
  name: string
  /** Its part of a console address, `/<team>/<project>/<environment>`. */
  endpoint_slug: string
  environments: CloudEnvironment[]
}

/** A size name iii Cloud takes, such as `small`. */
export type ComputerSize = string

/** One size a team may create, as iii Cloud lists it. */
export interface ComputerSizeOption {
  size: ComputerSize
  /** Its label, such as `Small`. */
  name: string
  memory_gib: number
  /** vCPU always reserved for it. */
  cpu_guaranteed?: number
  /** vCPU it may burst to. */
  cpu?: number
  /** False when the team can't create it now; `unavailable` says why. */
  available?: boolean
  unavailable?: { code: string; message: string; fix?: string | null } | null
}

export interface ComputerSizes {
  default_size: ComputerSize
  sizes: ComputerSizeOption[]
  disk?: { min_gib: number; max_gib: number; default_gib: number }
}

/**
 * What a cloud without the sizes list creates: its three sizes, as its
 * API reference states them (`ComputerSize`).
 */
export const FALLBACK_SIZES: ComputerSizes = {
  default_size: 'small',
  sizes: [
    { size: 'small', name: 'Small', memory_gib: 2, available: true },
    { size: 'medium', name: 'Medium', memory_gib: 4, available: true },
    { size: 'large', name: 'Large', memory_gib: 6, available: true },
  ],
}

/** A list worth showing: at least one size, each named and sized. */
function validSizes(value: unknown): value is ComputerSizes {
  const v = value as ComputerSizes | null
  return (
    !!v &&
    Array.isArray(v.sizes) &&
    v.sizes.length > 0 &&
    v.sizes.every(
      (s) =>
        typeof s?.size === 'string' &&
        typeof s.name === 'string' &&
        typeof s.memory_gib === 'number',
    )
  )
}

/**
 * The sizes `teamId` may create. A cloud (or ADE worker) without the list
 * answers 404: then the fallback sizes, so creating still works.
 */
export async function computerSizes(teamId: string): Promise<ComputerSizes> {
  try {
    const found = await cloud.sizes(teamId)
    return validSizes(found) ? found : FALLBACK_SIZES
  } catch (error) {
    if (error instanceof CloudError && error.status === 404) {
      return FALLBACK_SIZES
    }
    throw error
  }
}

/** A computer name the cloud takes: small-letter words joined by `-`. */
export const COMPUTER_NAME = /^[a-z0-9]+(-[a-z0-9]+)*$/

export class CloudError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly fix?: string | null,
  ) {
    super(message)
  }

  /** What a banner says: the message, then the fix. */
  get text(): string {
    return this.fix ? `${this.message} ${this.fix}` : this.message
  }
}

function base(): URL {
  return new URL('./', window.location.href)
}

async function request<T>(
  path: string,
  init: { method?: 'GET' | 'POST' | 'DELETE'; body?: unknown } = {},
): Promise<T> {
  let res: Response
  try {
    res = await fetch(new URL(path, base()), {
      method: init.method ?? 'GET',
      credentials: 'same-origin',
      headers: {
        'x-iii-ade': '1',
        accept: 'application/json',
        ...(init.body === undefined
          ? {}
          : { 'content-type': 'application/json' }),
      },
      ...(init.body === undefined ? {} : { body: JSON.stringify(init.body) }),
    })
  } catch {
    throw new CloudError(0, 'OFFLINE', 'This ADE’s worker isn’t answering.')
  }
  const body: unknown = await res.json().catch(() => null)
  if (!res.ok) {
    const b = (body ?? {}) as { code?: string; message?: string; fix?: string }
    if (res.status === 404 && !b.code) {
      throw new CloudError(
        404,
        'NO_CLOUD',
        'This ADE’s worker can’t reach iii Cloud. Update the ade worker.',
      )
    }
    throw new CloudError(
      res.status,
      b.code ?? `HTTP_${res.status}`,
      b.message ?? 'iii Cloud couldn’t do that.',
      b.fix,
    )
  }
  return body as T
}

const team = (t: string) => encodeURIComponent(t)

export const cloud = {
  session: () => request<CloudSession>('cloud/session'),
  signIn: () => request<CloudSession>('cloud/sign-in', { method: 'POST' }),
  cancelSignIn: () =>
    request<CloudSession>('cloud/sign-in/cancel', { method: 'POST' }),
  signOut: () => request<CloudSession>('cloud/sign-out', { method: 'POST' }),
  chooseTeam: (teamId: string) =>
    request<CloudSession>('cloud/team', {
      method: 'POST',
      body: { team_id: teamId },
    }),
  computers: async (teamId: string) =>
    (
      await request<{ computers: CloudComputer[] }>(
        `cloud/teams/${team(teamId)}/computers`,
      )
    ).computers,
  sizes: (teamId: string) =>
    request<ComputerSizes>(`cloud/teams/${team(teamId)}/computer-sizes`),
  projects: async (teamId: string) =>
    (
      await request<{ projects: CloudProject[] }>(
        `cloud/teams/${team(teamId)}/projects`,
      )
    ).projects,
  computer: (teamId: string, id: string) =>
    request<CloudComputer>(`cloud/teams/${team(teamId)}/computers/${team(id)}`),
  create: (teamId: string, name: string, size: ComputerSize) =>
    request<CloudComputer>(`cloud/teams/${team(teamId)}/computers`, {
      method: 'POST',
      body: { name, size },
    }),
  power: (teamId: string, id: string, action: 'start' | 'stop') =>
    request<CloudComputer>(
      `cloud/teams/${team(teamId)}/computers/${team(id)}/power/${action}`,
      { method: 'POST' },
    ),
  /** Deletes it in iii Cloud: it stops now, its disk goes 7 days later. */
  remove: (teamId: string, id: string) =>
    request<{ deleted: boolean }>(
      `cloud/teams/${team(teamId)}/computers/${team(id)}`,
      { method: 'DELETE' },
    ),
}

/** iii Cloud has no such computer: it was deleted there. */
export function computerGone(error: unknown): boolean {
  return (
    error instanceof CloudError &&
    error.status === 404 &&
    error.code === 'NOT_FOUND'
  )
}

/** The page's socket to a computer's engine, through this ADE's worker. */
export function cloudSocketUrl(teamId: string, computerId: string): string {
  const url = new URL(
    `cloud/teams/${team(teamId)}/computers/${team(computerId)}/ws`,
    base(),
  )
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
  return url.href
}

/** Where a computer's injected UI is read, through this ADE's worker. */
export function cloudConsoleBase(teamId: string, computerId: string): string {
  return new URL(
    `cloud/teams/${team(teamId)}/computers/${team(computerId)}/console/`,
    base(),
  ).href
}

/** Between two settled states: keep reading it. */
export function computerSettling(state: string): boolean {
  return state === 'creating' || state === 'starting' || state === 'stopping'
}

/** "Running", "Stopped", "Failed: why". */
export function computerStateLabel(c: CloudComputer): string {
  switch (c.state) {
    case 'running':
      return 'Running'
    case 'creating':
      return 'Creating'
    case 'starting':
      return 'Starting'
    case 'stopping':
      return 'Stopping'
    case 'stopped':
      return 'Stopped'
    case 'failed':
      return c.failure?.message ? `Failed: ${c.failure.message}` : 'Failed'
    default:
      return c.state
  }
}

/** A project's environments, production first. */
export function projectEnvironments(p: CloudProject): CloudEnvironment[] {
  return [...p.environments].sort(
    (a, b) => Number(!!b.production) - Number(!!a.production),
  )
}

/** An environment's state, in the words of iii Cloud's Projects page. */
export function environmentStateLabel(e: CloudEnvironment): string {
  switch (e.status) {
    case 'active':
      return e.current ? 'Running' : 'Nothing is live'
    case 'stopped':
      return 'Stopped'
    case 'deleting':
      return 'Deleting'
    default:
      return e.status
  }
}

/**
 * Where iii Cloud shows a project: its first environment, or the team's
 * Projects page while it has none (a project alone has no page there).
 */
export function projectUrl(
  cloudUrl: string,
  teamSlug: string,
  p: CloudProject,
): string {
  const [first] = projectEnvironments(p)
  const path = first
    ? [teamSlug, p.endpoint_slug, first.name]
    : [teamSlug, 'projects']
  return `${cloudUrl}/${path.map(encodeURIComponent).join('/')}`
}

/** The host a person knows the computer by, `<name>.iii.cloud`. */
export function computerHost(c: Pick<CloudComputer, 'engine_url' | 'url'>) {
  for (const u of [c.engine_url, c.url]) {
    try {
      return new URL(u).hostname
    } catch {
      // try the next
    }
  }
  return ''
}
