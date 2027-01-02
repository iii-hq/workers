/**
 * What a worker answers for the two pages, version 1. Any worker may offer
 * `<worker>::items::sources`, `list`, `read`, `files`, `file`, `choices` and
 * the event `on-change`; a page finds them by these names and knows no worker
 * by its own. A field a service doesn't have is left out, never filled in.
 * What changes comes as `on-change`. A worker that says in `sources` what it
 * `watches` looks after it at the pace of its `refresh_after_ms` while a page
 * observes that, and the page has no clock for it. Else a list is asked for
 * again no sooner than its `refresh_after_ms`, and so is an item while
 * something on it is under way, otherwise only every few minutes.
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
  /** The service's own lasting id: it stays when the item is moved elsewhere. */
  ref?: string | null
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
  /**
   * One of `WAITS_FOR`, or nothing to say. Left out by a worker that doesn't
   * know the field.
   */
  waits_for?: string | null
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
  /** A click alone isn't enough for it: nothing was sent. */
  | 'needs_approval'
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
  /** The filters somebody has saved at the service itself. */
  views?: { id: string; name: string }[] | null
  /**
   * What the address of one looks like on its host: `/{scope}/changes/{key}`,
   * or `/issue/{key}` where the scope is in the key (`SHOP-7`).
   */
  paths?: Partial<Record<ItemKind, string[]>> | null
  /** Its worker reads the reports attached to a pull request. */
  reports?: boolean | null
  problem?: Problem | null
}

/** Something attached to a pull request besides its code: an artifact. */
export interface ReportCard {
  report: string
  name: string
  /** `page` is HTML: the service shows it, the console doesn't. */
  kind: 'report' | 'page'
  url: string
  by: Person
  updated_at: string
  /** The commit it was made for, and how many came after it. */
  commit?: string | null
  behind?: number | null
  pictures?: number | null
  videos?: number | null
  excerpt?: string | null
}

export interface ReportsAnswer {
  /** The service has none here, or not yet: `why` in its words. */
  available: boolean
  why?: string | null
  reports: ReportCard[]
  problems: Problem[]
  read_at: string
  /** An older answer, when the service gave no new one. */
  late?: Late | null
}

export interface ReportAnswer {
  report: string
  text?: ItemText | null
  read_at: string
  /** It is what the worker still had, since the service didn't answer. */
  late?: Late | null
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

export interface ItemText {
  markup: string
  value: string
  /** What a relative link starts from. */
  base_url?: string | null
  /**
   * What a link that begins with `/uploads/` is put behind. Where it is there,
   * any other that begins with `/` starts from `base_url`, not from the host.
   */
  uploads_url?: string | null
  /** Only the start of a very long one. */
  cut?: boolean | null
}

/** One answer to a question, in words. */
export interface NamedValue {
  id: string | boolean
  name: string
}

export interface Need {
  /** With dots it is a field within another. */
  field: string
  name: string
  required: boolean
  /** With names it is a question: nothing is taken for an answer. */
  values?: (string | NamedValue)[] | null
  /** What it starts with. */
  value?: unknown
  /** What is named here is taken away, not added. */
  removes?: boolean | null
  /** `text` when missing. The last four are filled from `items::choices`. */
  of?:
    | 'text'
    | 'boolean'
    /** YYYY-MM-DD. */
    | 'date'
    | 'number'
    | 'line'
    | 'line_comments'
    | 'people'
    /** One of them, by its id alone. */
    | 'person'
    | 'labels'
    | 'milestone'
    | null
}

/** What this account can do now. What isn't listed can't be done. */
export interface ItemAction {
  action: string
  function_id: string
  /** The fixed part of the function's input. */
  input: Record<string, unknown>
  /** The person is asked first, and only for what they saw. */
  asks: boolean
  blocked?: { why: string; name?: string | null } | null
  /** A merge that only joins the branch's merge queue. */
  queues?: boolean | null
  /** Its worker says what it will write (`items::merge-message`). */
  message?: boolean | null
  /** What else happens with it, such as a deployment: sentences to show as
   * they are, before the person decides. */
  also?: string[] | null
  choices?:
    | {
        id: string
        name: string
        /** Its own part of the input; without it the `id` goes into the first
         * of `needs`. */
        input?: Record<string, unknown> | null
        needs?: Need[] | null
        /** This one can't be chosen here, the others can. */
        blocked?: { why: string } | null
      }[]
    | null
  needs?: Need[] | null
}

/** What a merge writes; `field` is the one of its input that replaces it. */
export interface MergeMessageAnswer {
  head_sha: string
  messages: { field: string; name: string; value: string }[]
}

/**
 * The lines a thread is about, and what a new comment on a line sends back as
 * it is: an added line has `new_line`, a removed one `old_line`, an unchanged
 * one both. `start_…` is the first of several lines of one hunk; it may be on
 * the other side.
 */
export interface OnLines {
  path: string
  old_path?: string | null
  old_line?: number | null
  new_line?: number | null
  start_old_line?: number | null
  start_new_line?: number | null
  /** Its lines are gone; the numbers are those it was written on. */
  outdated?: boolean | null
  /** Both as the answer of `items::files` had them. */
  head_sha: string
  version?: string | null
}

/** One comment on a line; a review sends several. */
export interface LineComment {
  on: OnLines
  body: string
}

export interface TalkReply {
  id: string
  at: string
  who?: Person | null
  body?: ItemText | null
  /** Why the service holds it back. `internal`: only some people can read it,
   * this account is one of them. */
  hidden?: string | null
  can?: ItemAction[] | null
}

/** One entry of the conversation. Its order is the service's: never sort it. */
export interface Talk {
  id: string
  at: string
  kind: 'comment' | 'review' | 'event' | 'thread' | 'commit'
  who?: Person | null
  body?: ItemText | null
  /** What happened, or how a review ended. */
  name?: string | null
  /** Of a commit, whole. */
  sha?: string | null
  hidden?: string | null
  on?: OnLines | null
  resolved?: boolean | null
  replies?: TalkReply[] | null
  more?: number | null
  can?: ItemAction[] | null
}

export type CheckState = 'passed' | 'failed' | 'running' | 'waiting' | 'skipped'

export interface Check {
  id: string
  name: string
  group?: string | null
  state: CheckState
  name_of_state?: string | null
  optional?: boolean | null
  required?: boolean | null
  url?: string | null
  /** `log` reads what it printed, `rerun_check` runs this one again. */
  can?: ItemAction[] | null
}

/** One step of a check, with the end of what it printed. */
export interface CheckStep {
  job: string
  step?: string | null
  /** Those of its lines that report an error. */
  errors: string[]
  lines: string[]
  /** How many lines came before those. */
  left_out?: number | null
}

/** What a check's `log` answers; no steps when there is none (any more). */
export interface CheckLog {
  steps: CheckStep[]
}

export interface TiedItem {
  relation:
    | 'closes'
    | 'closed_by'
    | 'blocks'
    | 'blocked_by'
    | 'parent'
    | 'child'
    | 'relates'
  item: Pick<Item, 'id' | 'label' | 'url' | 'title'> & Partial<Item>
}

export interface ItemAnswer {
  item: Item
  body: ItemText
  talk: Talk[]
  /** Send it back as `before` for the part before this one. */
  earlier?: string | null
  checks?: Check[] | null
  approvals?:
    | { name?: string | null; needed?: number | null; by: Person[] }[]
    | null
  reviewers?: { who: Person; state?: string | null }[] | null
  ties?: TiedItem[] | null
  can: ItemAction[]
  /** What is missing, by name. */
  unread: string[]
  /** How many threads are missing. */
  more?: number | null
  milestone?: { id: string; title: string } | null
  problems: Problem[]
  read_at: string
  late?: Late | null
  refresh_after_ms: number
}

export interface ChangedFile {
  path: string
  /** Its name before, when it moved. */
  was?: string | null
  status: 'added' | 'removed' | 'modified' | 'renamed' | 'copied' | 'changed'
  /** Missing where the service doesn't count them. */
  additions?: number | null
  deletions?: number | null
  patch?: string | null
  /**
   * `none`: the service gives none, for a picture, a file only moved or a
   * changed mode. `too_big`: it is asked for by its `path`.
   */
  no_patch?: 'none' | 'too_big' | null
  viewed?: boolean | null
  /** It was ticked, and changed afterwards. */
  changed_since?: boolean | null
  open_threads?: number | null
  /** The file on the service, at this commit. */
  url?: string | null
  can?: ItemAction[] | null
}

export interface FilesAnswer {
  head_sha: string
  /** Which diff of this head it is, where a service has several. */
  version?: string | null
  files: ChangedFile[]
  /** Of one commit only known with its last part. */
  total?: number | null
  next?: string | null
  /** All of them in the first part, none in later ones. */
  threads: Talk[]
  /** How many threads are neither here nor counted. */
  more_threads?: number | null
  problems: Problem[]
  read_at: string
  late?: Late | null
  refresh_after_ms: number
}

export interface FileAnswer {
  /** `missing` on the side where it doesn't exist. */
  kind:
    | 'text'
    | 'missing'
    | 'binary'
    | 'folder'
    | 'other_encoding'
    | 'too_big'
    | 'lfs'
    | 'link'
    | 'submodule'
  text?: string | null
  size?: number | null
  executable?: boolean | null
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
