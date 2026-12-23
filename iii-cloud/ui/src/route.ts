// Where the iii cloud page is: one page id, five places (projects, first time, check and deploy, an
// environment, its secrets and variables). The route travels as `panelContext.context` (chat cards, the
import { planHeld } from './model'
// palette, deep links) and is kept per pane with `usePaneState`. CloudPage owns the routing; every area gets
// `AreaProps` and calls `go` to move.

import type { Host } from '@iii-dev/console-ui'
import type { Status } from './types'

export type SetupStep = 'signin' | 'confirm'

/** Home's scope tabs, in the order the header shows them. */
export const HOME_TABS = ['projects', 'needs', 'deployments', 'account'] as const
export type HomeTab = (typeof HOME_TABS)[number]

/**
 * `env` names a cloud environment id. `''` means the selected one: old contexts carry no env, and
 * CloudPage fills it in before an area sees the route.
 */
export type Route =
  /**
   * Home, the projects on this machine: where the page opens once one is known, and the way to open or add one.
   * `tab`: Home's scope tab (none: Projects).
   */
  | { at: 'start'; tab?: HomeTab }
  /**
   * First time and Add a project: sign in, then the flow (pick the folder, review, create). `adding`: Start's
   * "Add a project": the flow reads `status.candidate`, and nothing is selected before its button. `newProject`: the
   * review opens with the new cloud project form. `open`: the review row that starts open (Home's "No environment
   * yet" opens `env`); `path` and `cp` read that folder for that cloud project on arrival.
   */
  | {
      at: 'setup'
      step?: SetupStep
      newProject?: boolean
      adding?: boolean
      open?: 'env'
      path?: string
      cp?: string
    }
  /**
   * The check and the deploy of an environment, one screen driven by state; `deploy` follows that deployment.
   * `review`: the held deployment `deploy` opens as Review plan (its plan, what approving creates, Approve and deploy).
   */
  | { at: 'deploy'; env: string; deploy?: string; cancel?: boolean; review?: boolean }
  /** An environment; `deploy` opens that deployment's record. `note`: a line shown on arrival, never in a context. `newEnv`: the sidebar's New environment dialog is open (a string: the name already typed). */
  | {
      at: 'env'
      env: string
      deploy?: string
      note?: string
      newEnv?: boolean | string
      propose?: Proposed
      /** The Overview's second view (the first, Health, has none). */
      view?: OverviewView
      /**
       * Details, in the Console: the iii cloud project its line speaks of, and the deployment by its number (none: the
       * environment's newest). It is read as it is (`LookArea`): nothing is selected, unless it already was.
       */
      of?: { project: string; number?: number }
    }
  /** The environment's resources: what iii cloud made for it (Postgres by server, buckets, queues, caches) and how workers read them. */
  | { at: 'resources'; env: string }
  /** The environment's secrets and variables. */
  | { at: 'secrets'; env: string }
  /** The environment's deployments, newest first; a row opens its record (`env` with `deploy`). */
  | { at: 'deployments'; env: string }
  /** The environment's machines: groups, sizes, replicas and usage; restart, stop and start are the person's. */
  | { at: 'machines'; env: string }
  /** The environment's activity: this machine's check and iii cloud's log of the environment. */
  | { at: 'activity'; env: string }
  /** The environment's settings: its folder on this machine and the way to its settings in iii cloud. */
  | { at: 'settings'; env: string }
  /** The environment's lines, as filtered (`LogsFilter`); `trace` is the lines of one trace id. */
  | ({ at: 'logs'; env: string /** Logs' second view (the first, Console, has none). */; view?: LogsView } & LogsFilter)

/**
 * What an agent proposed (`iii-cloud::propose`) that the person reviews in a dialog on arrival: a rollback to a
 * deployment, or a retry of one. A cancel is the Deploy route's `cancel` (that deployment's screen has its dialog).
 */
export type Proposed = { action: 'rollback' | 'retry'; deploy: string }

/** A page that reads the same data two ways has `view` in its address; the first view has none. */
export const OVERVIEW_VIEWS = ['timeline'] as const
export type OverviewView = (typeof OVERVIEW_VIEWS)[number]
export const LOGS_VIEWS = ['explore'] as const
export type LogsView = (typeof LOGS_VIEWS)[number]

export const LOG_LEVELS = ['debug', 'info', 'warn', 'error'] as const
export const LOG_SOURCES = ['build', 'provisioning', 'release', 'engine', 'worker'] as const
export const LOG_PERIODS = ['live', '1h', '24h', '3d', '7d'] as const

/**
 * What the Logs page asks iii cloud for. `level` is "this level and above"; `deploy` a deployment id; `period` a
 * shortcut ending now (`live`: since the serving deployment went live), `since` / `until` a window of their own
 * (a bar of the histogram, "Lines around it"). No period: 7 days, all that iii cloud keeps.
 */
export type LogsFilter = {
  q?: string
  level?: (typeof LOG_LEVELS)[number]
  source?: (typeof LOG_SOURCES)[number]
  worker?: string
  deploy?: string
  trace?: string
  period?: (typeof LOG_PERIODS)[number]
  since?: string
  until?: string
}

export type RouteAt<A extends Route['at']> = Extract<Route, { at: A }>

export const SETUP_STEPS: readonly SetupStep[] = ['signin', 'confirm']

/**
 * What CloudPage hands every area. `paneKey` keys per-pane state (`usePaneState('iii-cloud:<what>:' + paneKey)`).
 * An env, deploy or secrets route may name an environment that is not selected yet: CloudPage selects it
 * (`project::use`) and the area shows a Skeleton until `envState` says `selected` (see there).
 */
export type AreaProps<R extends Route = Route> = {
  host: Host
  status: Status
  route: R
  go: (r: Route) => void
  narrow: boolean
  paneKey: string
  /** The chat's working folder, for the setup folder picker. */
  workingDir?: string | null
}

/** What an environment's pages (`EnvOverview`, `EnvDeploys`, `EnvSettings`) get: `envId` is the selected env. */
export type EnvTabProps = AreaProps<RouteAt<'env' | 'secrets'>> & { envId: string }

const str = (v: unknown) => (typeof v === 'string' && v ? v : undefined)
const oneOf = <T extends string>(v: unknown, of: readonly T[]) => (of.includes(v as T) ? (v as T) : undefined)

/**
 * A route out of a page context: a route as sent, or an old context (a chat card or deep link made before
 * the redesign: `home`, an env `tab`, `new-env`, the seven setup steps, a deploy `step`). Null: the default.
 */
export function routeFromContext(ctx: unknown): Route | null {
  if (!ctx || typeof ctx !== 'object') return null
  const c = ctx as Record<string, unknown>
  switch (c.at) {
    case 'start': {
      const tab = oneOf(c.tab, HOME_TABS)
      return tab && tab !== 'projects' ? { at: 'start', tab } : { at: 'start' }
    }
    case 'setup': {
      // The old steps after Your code and Where it runs are the check and the deploy.
      if (['values', 'check', 'ship', 'live'].includes(c.step as string)) return { at: 'deploy', env: '' }
      return {
        at: 'setup',
        step: c.step === 'code' || c.step === 'target' ? 'confirm' : oneOf(c.step, SETUP_STEPS),
        ...(c.newProject === true ? { newProject: true } : {}),
        ...(c.adding === true ? { adding: true } : {}),
        // The folder of the project it was asked on: read on arrival, and its review opens.
        ...(c.adding === true && str(c.path) ? { path: str(c.path) } : {}),
      }
    }
    case 'home':
    case 'new-env':
      return { at: 'env', env: '' }
    case 'deploy':
      return {
        at: 'deploy',
        env: str(c.env) ?? '',
        deploy: str(c.deploy),
        ...(c.cancel === true ? { cancel: true } : {}),
        ...(c.review === true && str(c.deploy) ? { review: true } : {}),
      }
    case 'secrets':
      return { at: 'secrets', env: str(c.env) ?? '' }
    case 'deployments':
      return { at: 'deployments', env: str(c.env) ?? '' }
    case 'machines':
      return { at: 'machines', env: str(c.env) ?? '' }
    case 'resources':
      return { at: 'resources', env: str(c.env) ?? '' }
    case 'activity':
      return { at: 'activity', env: str(c.env) ?? '' }
    case 'settings':
      return { at: 'settings', env: str(c.env) ?? '' }
    case 'logs':
      return {
        at: 'logs',
        env: str(c.env) ?? '',
        q: str(c.q),
        level: oneOf(c.level, LOG_LEVELS),
        source: oneOf(c.source, LOG_SOURCES),
        worker: str(c.worker),
        deploy: str(c.deploy),
        trace: str(c.trace),
        period: oneOf(c.period, LOG_PERIODS),
        since: str(c.since),
        until: str(c.until),
        ...viewOf(c.view, LOGS_VIEWS),
      }
    case 'env':
      if (c.tab === 'settings') return { at: 'secrets', env: str(c.env) ?? '' }
      return {
        at: 'env',
        env: str(c.env) ?? '',
        deploy: str(c.deploy),
        ...(c.newEnv === true || str(c.newEnv) ? { newEnv: c.newEnv as boolean | string } : {}),
        ...proposed(c.propose),
        ...viewOf(c.view, OVERVIEW_VIEWS),
        ...lookedAt(c),
      }
  }
  return legacyRoute(c)
}

/**
 * An older page context (`{tab, deployId, pr}`, from before the areas) on `env` ('' = the selected one).
 * `overview` and anything unknown are null: the caller's default.
 */
export function legacyRoute(c: { tab?: unknown; deployId?: unknown; pr?: unknown }, env = ''): Route | null {
  if (c.pr === true) return { at: 'deploy', env }
  switch (c.tab) {
    case 'readiness':
    case 'run':
      return { at: 'env', env }
    case 'secrets':
      return { at: 'secrets', env }
    case 'deploys':
      return { at: 'env', env, deploy: str(c.deployId) }
  }
  return null
}

const viewOf = <T extends string>(v: unknown, of: readonly T[]): { view?: T } => {
  const view = oneOf(v, of)
  return view ? { view } : {}
}

const lookedAt = (c: Record<string, unknown>): Pick<RouteAt<'env'>, 'of'> => {
  const project = str(c.cloud_project)
  const number = typeof c.deployment === 'number' && c.deployment > 0 ? c.deployment : undefined
  return project ? { of: { project, ...(number ? { number } : {}) } } : {}
}

const proposed = (v: unknown): { propose?: Proposed } => {
  const p = v && typeof v === 'object' ? (v as Record<string, unknown>) : {}
  return (p.action === 'rollback' || p.action === 'retry') && str(p.deploy)
    ? { propose: { action: p.action, deploy: p.deploy as string } }
    : {}
}

/** A project is known on this machine: one in use, one used before, or one a folder is linked to. */
export const known = (s: Status) =>
  !!s.project?.workspace || (s.recent_projects?.length ?? 0) > 0 || !!s.linked_projects?.some((p) => p.path)

/** Where the page opens without a route: the projects once one is known, signed in or not; else setup. */
export function defaultRoute(s: Status): Route {
  return known(s) ? { at: 'start' } : { at: 'setup' }
}

/** The names of an environment's places: the sidebar, the phone menu and the path bar all read this one table. */
export const PLACE_LABEL = {
  env: 'Overview',
  deploy: 'Check',
  deployments: 'Deployments',
  logs: 'Logs',
  machines: 'Machines',
  resources: 'Resources',
  secrets: 'Secrets & variables',
  activity: 'Activity',
  settings: 'Settings',
} as const

export type PathItem = { label: string; to?: Route }

/**
 * The path bar of a route: its ancestors, each with where it goes, then the place itself (`Home`,
 * `Home / registry · dev`, `… / Deploy` (on a phone too), `… / Deployment #6`, `… / Secrets & variables`,
 * `Home / Add a project`). Back goes to the last ancestor with a `to`: always the parent, never the history.
 */
export function pathOf(r: Route, s: Status, _narrow = false): PathItem[] {
  const p = s.project
  const projects: PathItem = { label: 'Home', to: { at: 'start' } }
  const label = (id: string) => {
    const env = p?.environments.find((e) => e.id === id)?.name
    const project = p?.cloud_project?.name ?? p?.repository
    return [project, env].filter(Boolean).join(' · ')
  }
  const env = (id: string): PathItem => ({ label: label(id), to: { at: 'env', env: id } })
  switch (r.at) {
    case 'start':
      return [{ label: 'Home' }]
    case 'env': {
      if (!r.deploy) return [projects, { label: label(r.env) }]
      const n = s.deploys.find((d) => d.id === r.deploy)?.number
      // Back from a deployment opened in the Timeline lands on the Timeline.
      const parent = env(r.env)
      if (r.view) parent.to = { at: 'env', env: r.env, view: r.view }
      return [projects, parent, { label: n ? `Deployment #${n}` : 'Deployment' }]
    }
    case 'deployments': {
      return [projects, env(r.env), { label: PLACE_LABEL.deployments }]
    }
    case 'deploy': {
      if (r.review) return [projects, env(r.env), { label: 'Review plan' }]
      // A failed deployment's page is its record: "Deployment #68", on a phone too.
      const failed = s.deploys.find(
        (d) => d.id === r.deploy && (d.outcome === 'failed' || d.outcome === 'no_route' || planHeld(d)),
      )
      if (failed) return [projects, env(r.env), { label: `Deployment #${failed.number}` }]
      // One label for the place, wide or narrow (the sidebar's table says Check too).
      return [projects, env(r.env), { label: PLACE_LABEL.deploy }]
    }
    case 'secrets':
      return [projects, env(r.env), { label: PLACE_LABEL.secrets }]
    case 'logs':
      return [projects, env(r.env), { label: PLACE_LABEL.logs }]
    case 'machines':
      return [projects, env(r.env), { label: PLACE_LABEL.machines }]
    case 'resources':
      return [projects, env(r.env), { label: PLACE_LABEL.resources }]
    case 'activity':
      return [projects, env(r.env), { label: PLACE_LABEL.activity }]
    case 'settings':
      return [projects, env(r.env), { label: PLACE_LABEL.settings }]
    case 'setup':
      return known(s) || r.adding ? [projects, { label: 'Add a project' }] : [{ label: 'Put a project on iii cloud' }]
  }
}

/**
 * Where an env route stands: the selected environment, one of the project's that CloudPage is
 * selecting, or none of this project's (show an EmptyState).
 */
export function envState(s: Status, envId: string): 'selected' | 'switching' | 'unknown' {
  const p = s.project
  if (p?.environment?.id === envId) return 'selected'
  return p?.environments.some((e) => e.id === envId) ? 'switching' : 'unknown'
}
