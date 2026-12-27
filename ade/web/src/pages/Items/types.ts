/**
 * What a worker answers for the two pages, version 1. Any worker may offer
 * `<worker>::items::sources`, `list`, `choices` and the event `on-change`; a page finds them by these names and knows no worker
 * by its own. A field a service doesn't have is left out, never filled in.
 */

export type ItemKind = 'pull_request' | 'issue'
export type StateCategory = 'open' | 'draft' | 'merged' | 'closed'

/** `id` is what a filter or a write takes. */
export interface Person {
  id: string
  name: string
  avatar_url?: string | null
}

export interface ItemLabel {
  name: string
  /** `#rrggbb`. */
  color?: string | null
}

/** `total` is `passed + failed + running`; `waiting` is never added up. */
export interface CheckCounts {
  total: number
  passed: number
  failed: number
  running: number
  waiting?: number | null
}

export interface Item {
  /** `kind:host/scope#key`, in lower case. */
  id: string
  kind: ItemKind
  provider: string
  host: string
  scope: string
  key: string
  /** `#12`, `!12`, `SHOP-7`. */
  label: string
  url: string
  title: string
  /** `name` is the service's own word for it. */
  state: { category: StateCategory; name?: string | null }
  created_at: string
  updated_at: string
  account?: string | null
  author?: Person | null
  assignees?: Person[] | null
  comments?: number | null
  labels?: ItemLabel[] | null
  checks?: CheckCounts | null
  stack?: { id: string; size: number; position?: number | null } | null
  branch?: {
    head: string
    base: string
    head_sha: string
    base_sha?: string | null
    fork?: boolean | null
  } | null
  review?: {
    state: 'approved' | 'changes_requested' | 'waiting' | 'none'
    left?: number | null
    wants_me?: boolean | null
  } | null
  merge?: {
    state: 'ready' | 'conflict' | 'waiting' | 'blocked' | 'unknown'
    name?: string | null
    /** It goes in by itself once nothing is missing, and how. */
    auto?: { method?: string | null } | null
    /** 1 is next. */
    queue?: { position: number; state: string } | null
  } | null
  size?: { additions: number; deletions: number; files: number } | null
  private?: boolean | null
  fields?: { name: string; value: string }[] | null
}

export type ProblemCode =
  | 'not_signed_in'
  | 'forbidden'
  | 'missing_scope'
  | 'saml'
  | 'not_found'
  | 'rate_limited'
  | 'unavailable'
  | 'timeout'
  | 'unsupported'
  | 'invalid'
  | 'head_moved'
  | 'base_moved'
  /** The first of two steps was done, the second wasn't; `message` says. */
  | 'half_done'
  /** The service doesn't know yet whether it can go in: nothing was merged. */
  | 'merge_unknown'
  /** No connection was made: nothing was sent. */
  | 'offline'
  /** The text says something else by now: nothing was written over it. */
  | 'changed'
  /** The worker says why it failed, but not whether anything was done. */
  | 'unclear'

export interface Problem {
  code: ProblemCode
  /** A sentence for a person. */
  message: string
  source?: string | null
  place?: string | null
  account?: string | null
  /** When it can go on. */
  retry_at?: string | null
  sign_in_url?: string | null
}

/** Why, and since when, an answer is an older one. */
export interface Late {
  since: string
  problem: Problem
}

export type StateFilter = 'open' | 'closed' | 'merged' | 'all'
export type Mine = 'author' | 'review' | 'assignee' | 'any'
export type Sort = 'updated' | 'created' | 'oldest'

export interface ItemFilters {
  author?: string
  assignee?: string
  reviewer?: string
  labels?: string[]
  not_labels?: string[]
  draft?: boolean
  review?: NonNullable<Item['review']>['state']
  checks?: 'passed' | 'failed' | 'running'
}

/** An account on a host. */
export interface Source {
  id: string
  provider: string
  name: string
  host: string
  /** The name of the sign-in; at some services not the person's id. */
  account?: string | null
  /** The `id` this account has as a `Person`: what marks a row as mine. */
  me?: string | null
  kinds: ItemKind[]
  states: string[]
  /** The names of the filters it can apply. */
  filters: string[]
  sorts: string[]
  views?: { id: string; name: string }[] | null
  problem?: Problem | null
}

export interface ListRequest {
  kind: ItemKind
  sources?: string[]
  places?: string[]
  mine?: Mine
  state?: StateFilter
  filters?: ItemFilters
  search?: string
  view?: string
  sort?: Sort
  cursor?: string
  limit?: number
  fresh?: boolean
}

export interface ListAnswer {
  items: Item[]
  next?: string | null
  total?: number | null
  problems: Problem[]
  unsupported?: string[] | null
  read_at: string
  late?: Late | null
  refresh_after_ms: number
}

export interface ChoicesRequest {
  kind: ItemKind
  field: 'author' | 'assignee' | 'reviewer' | 'label' | 'milestone'
  /** For the filter menu, ten at most. */
  places?: string[]
  /** What can be set on this item. */
  id?: string
  search?: string
}

export interface ChoicesAnswer {
  /** `id` is what a filter or a field takes, `name` what a person reads. */
  choices: {
    id: string
    name: string
    avatar_url?: string | null
    color?: string | null
  }[]
  more?: boolean | null
  problems: Problem[]
}

export interface ItemsChanged {
  event_id: string
  at: string
  items: string[]
  places: { host: string; scope: string }[]
  by: 'worker' | 'service'
}

/** A row, and the worker it came from. */
export interface ItemRow extends Item {
  worker: string
}
