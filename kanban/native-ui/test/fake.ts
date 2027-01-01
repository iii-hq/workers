/**
 * A fake kanban worker behind the test host: columns, tickets with comments
 * and activity, agents, projects and releases that the calls read and
 * change the way kanban/src/board.rs and milestones.rs do (a move renumbers its column and
 * compacts the one it left; a create or a status change goes to the end),
 * the `kanban::on-change` calls those writes make, the questions agents ask
 * and how they end (kanban/src/questions.rs), and a way to hold a call open
 * or to answer it otherwise.
 */

import { createTestHost, type Env, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'

export type Payload = Record<string, any>

export const HOUR = 3_600_000

/** The host holds a bound enum field as its index (catalog.json › enums). */
export const HUE = { none: 0, blue: 1, purple: 2, teal: 3, green: 4, amber: 5, rose: 6 }
export const TONE = { default: 0, muted: 2, danger: 7, attention: 9 }
/** Timestamps are real time (the VM's `Date.now` is): `T(-2 * HOUR)` is two hours ago. */
export const T = (offset = 0) => new Date(Date.now() + offset).toISOString()

export interface FakeTicket {
  id: string
  key: string
  title: string
  description: string
  status: string
  priority: string
  assignee: string | null
  labels: string[]
  pills: { icon: string; text: string }[]
  order: number
  created_at: string
  updated_at: string
  deleted_at: string | null
  created_by: string
  assignee_owner?: string | null
  claim?: Payload | null
  parent_id: string | null
  project_id: string | null
  release_id: string | null
  milestone_ids: string[]
  /** The tickets it comes after, the deleted ones too. */
  after_ids: string[]
  due_at: string | null
  /** The whole list, or only its counts (a row of the fixtures). */
  criteria: Payload[] | Payload
  plan: Payload | null
  comments: Payload[]
  activity: Payload[]
}

export interface Held {
  resolve(value: unknown): void
  reject(err: Error): void
  payload: Payload
}

export const COLUMNS = [
  { id: 'backlog', label: 'Backlog' },
  { id: 'todo', label: 'To do' },
  { id: 'in_progress', label: 'In progress' },
  { id: 'in_review', label: 'In review' },
  { id: 'done', label: 'Done' },
  { id: 'canceled', label: 'Canceled' },
]

export const AGENTS = [
  { id: 'tech-lead', name: 'Tech Lead', color: 'purple' },
  { id: 'backend-engineer', name: 'Backend Engineer', color: 'teal' },
  { id: 'frontend-engineer', name: 'Frontend Engineer', color: 'not-a-hue' },
]

export class FakeKanban {
  columns = COLUMNS.map((c) => ({ ...c }))
  priorities = ['low', 'medium', 'high', 'urgent']
  prefix = 'KAN'
  tickets: FakeTicket[] = []
  agents: Payload[] = AGENTS.map((a) => ({ ...a }))
  projects: Payload[] = [
    { id: 'p1', name: 'Webhooks v2', color: 'blue', lead: 'tech-lead', archived_at: null },
    { id: 'p2', name: 'Old site', color: 'rose', lead: null, archived_at: T(-100 * HOUR) },
  ]
  /** The milestones of the projects, as `board::get` gives them. */
  milestones: Payload[] = []
  releases: Payload[] = [
    { id: 'r1', name: 'Phase 2', target_at: '2026-10-30', released_at: null },
    { id: 'r0', name: 'Phase 1', target_at: '2026-09-01', released_at: T(-200 * HOUR) },
  ]
  next = 1
  seq = 1
  /** The team's board: another one, which answers the calls that name it. */
  team: FakeKanban | null = null
  /** `config::info`'s `remote`; null without a team's board. */
  remote: Payload | null = null
  /** Who is on this board (`member::list`); none = only oneself. */
  people: Payload[] = []
  invites: Payload[] = []
  teamLink: string | null = null
  notices: Payload[] = []
  /** The host that delivers `kanban::on-change` calls, when set (`emit`). */
  host: TestHost | null = null
  /** The events of the writes from now on are lost on their way. */
  deaf = false
  /** What `overview::get` answers; null: a worker older than it. */
  overview: ((payload: Payload) => unknown) | null = null
  /** The dispatch rules that name a project, by its id: the agents of each. */
  rules: Record<string, { agent: string; max: number }[]> = {}
  /** Whether the worker knows what comes after what. */
  ties = true
  /** Answers by function id (without `kanban::`) that win over the fake's own. */
  overrides: Record<string, (payload: Payload) => unknown> = {}
  private held = new Map<string, Held[]>()
  private holding = new Set<string>()
  private clock = Date.now() - 1000 * HOUR

  /** A write's timestamp: strictly increasing, like `next_at`. */
  stamp(): string {
    this.clock = Math.max(this.clock + 1000, Date.now() - 1000)
    return new Date(this.clock).toISOString()
  }

  add(fields: Partial<FakeTicket> & { title: string }): FakeTicket {
    const n = this.next++
    const status = fields.status ?? 'backlog'
    const at = fields.updated_at ?? this.stamp()
    const t: FakeTicket = {
      id: `t${n}`,
      key: `${this.prefix}-${n}`,
      description: '',
      status,
      priority: 'medium',
      assignee: null,
      labels: [],
      pills: [],
      order: this.max(status) + 1,
      created_at: at,
      updated_at: at,
      deleted_at: null,
      created_by: 'user',
      parent_id: null,
      project_id: null,
      release_id: null,
      milestone_ids: [],
      after_ids: [],
      due_at: null,
      criteria: [],
      plan: null,
      comments: [],
      activity: [
        {
          id: `a${this.seq++}`,
          ticket_id: `t${n}`,
          seq: 1,
          type: 'ticket.created',
          actor: 'user',
          at,
          changes: [{ field: 'status', from: null, to: status }],
        },
      ],
      ...fields,
    }
    this.tickets.push(t)
    return t
  }

  get(ref: string): FakeTicket | undefined {
    const r = ref.toLowerCase()
    return this.tickets.find((t) => t.id === ref || t.key.toLowerCase() === r)
  }

  private max(status: string): number {
    return this.tickets.filter((t) => t.status === status && !t.deleted_at).reduce((m, t) => Math.max(m, t.order), 0)
  }

  /** A column as the worker orders it. */
  column(status: string): FakeTicket[] {
    return this.tickets
      .filter((t) => t.status === status && !t.deleted_at)
      .sort((a, b) => a.order - b.order || (a.created_at < b.created_at ? -1 : 1))
  }

  /** What `ids` name, as `after` and `waited_by` give it: without the deleted ones. */
  tied(ids: string[]): Payload[] {
    return ids.flatMap((id) => {
      const t = this.tickets.find((x) => x.id === id && !x.deleted_at)
      return t ? { id, key: t.key, title: t.title, done: ['done', 'canceled'].includes(t.status) } : []
    })
  }

  /** The same on a ticket's own page, with what each one's column stands for. */
  private whole(ids: string[]): Payload[] {
    const stages: Record<string, string> = {
      in_progress: 'doing',
      in_review: 'review',
      done: 'done',
      canceled: 'canceled',
    }
    return this.tied(ids).map((x) => {
      const { status } = this.get(x.id) as FakeTicket
      return { ...x, status, stage: stages[status] ?? 'todo' }
    })
  }

  /** What a write makes of the ones before a ticket, as ids; refused in the worker's own words (kanban/src/after.rs `set`). */
  private afterOf({ after, remove_after = [], add_after = [] }: Payload, own?: FakeTicket): string[] {
    const who = own?.key ?? 'the new ticket'
    const fail = (why: string, how = "can't come after"): never => {
      throw new HostError('invocation_failed', `handler error: ${who} ${how} ${why}`)
    }
    const had = own?.after_ids ?? []
    /** The id `ref` names; one the ticket has may no longer be on the board. */
    const idOf = (ref: string, how?: string): string => {
      if (!ref.trim()) return fail('a ticket without a key', how)
      const id = this.get(ref)?.id ?? had.find((x) => x === ref)
      return id ?? fail(`${ref}: there is no such ticket`, how)
    }
    const isSeen = (id: string) => this.get(id)?.deleted_at === null
    /** The keys between `t` and this ticket, the nearest way; null when it doesn't come after it. */
    const between = (t: FakeTicket): string[] | null => {
      const ways: [FakeTicket, string[]][] = [[t, []]]
      const seen = new Set([t.id])
      for (const [at, way] of ways)
        for (const id of at.deleted_at ? [] : at.after_ids) {
          if (id === own?.id) return way
          const next = this.get(id)
          if (next && !seen.has(id)) ways.push([next, [...way, next.key]])
          seen.add(id)
        }
      return null
    }
    /** `ids`, and at their end the ones `wanted` names. The ones the ticket has already aren't checked again. */
    const enter = (ids: string[], wanted: string[]): string[] => {
      let added = false
      for (const ref of wanted) {
        const id = idOf(ref)
        if (ids.includes(id)) continue
        const t = this.get(id)
        if (t && !had.includes(id)) {
          if (t === own) return fail('itself')
          if (t.deleted_at) return fail(`${t.key}: it is deleted`)
          const way = own ? between(t) : null
          if (way)
            return fail(
              `${t.key}: ${t.key} already comes after ${who}${way.length ? `, through ${way.join(', ')}` : ''}`,
            )
          added = true
        }
        ids.push(id)
        // A deleted one takes no place.
        if (added && ids.filter(isSeen).length > 10) return fail('more than 10 tickets')
      }
      return ids
    }
    let ids = [...had]
    if (after) {
      ids = enter([], after)
      // Nobody saw the deleted ones to leave them out: only an empty list takes them away.
      const unseen = had.filter((id) => !isSeen(id) && !ids.includes(id))
      const same = had.filter((id) => !unseen.includes(id)).join() === ids.join()
      if (ids.length) ids = same ? [...had] : [...unseen, ...ids]
    }
    const gone = remove_after.map((ref: string) => idOf(ref, "doesn't come after"))
    return enter(
      ids.filter((id) => !gone.includes(id)),
      add_after,
    )
  }

  summary(t: FakeTicket): Payload {
    const { description: _d, comments, activity: _a, created_by: _c, criteria, plan, claim: _l, after_ids, ...rest } = t
    const counts = Array.isArray(criteria)
      ? { met: criteria.filter((c) => c.met).length, total: criteria.length }
      : criteria
    const steps: Payload[] | undefined = plan?.steps
    const how = steps
      ? { done: steps.filter((s) => s.state === 'done').length, total: steps.length, doing: plan?.doing ?? null }
      : plan
    return {
      ...rest,
      criteria: counts,
      plan: how,
      // An empty one is left out.
      ...(this.ties && after_ids.length ? { after_ids, after: this.tied(after_ids) } : {}),
      comment_count: comments.length,
      open_questions: this.open(t).length,
      ...(this.isTeam ? { board: 'team' } : {}),
    }
  }

  /** The questions no reply closed yet. */
  private open(t: FakeTicket): Payload[] {
    return t.comments.filter(
      (c) => c.question && !c.recorded_by && !t.comments.some((r) => r.parent_id === c.id && r.answer),
    )
  }

  /** The replies the harness has already taken, by the question's comment: they are refused (`already answered by …`). */
  taken = new Map<string, string>()

  /** An agent asks on a ticket, an option being its label or all of it (`questions.rs` mirrors the harness's card): the question's comment. */
  ask(
    ref: string,
    questions: Payload | Payload[],
    more: { why?: string; author?: string; owner?: string; at?: number } = {},
  ): Payload {
    const t = this.get(ref) as FakeTicket
    const n = this.seq
    const at = this.stamp()
    const asked = more.at ?? Date.parse(at)
    return this.append(t, {
      author: more.author ?? t.assignee ?? 'sess_1',
      ...(more.owner ? { owner: more.owner } : {}),
      body: '⛔ Needs you',
      created_at: new Date(asked).toISOString(),
      question: {
        session_id: 'sess_1',
        question_id: `q${n}`,
        questions: (Array.isArray(questions) ? questions : [questions]).map((q) => ({
          header: 'Choice',
          multi_select: false,
          ...q,
          options: (q.options ?? []).map((o: unknown) => (typeof o === 'string' ? { label: o } : o)),
        })),
        ...(more.why ? { about: { why: more.why } } : {}),
        blocking: true,
        asked_at: asked,
      },
    })
  }

  /** Somebody writes on a ticket. */
  comment(ref: string, body: string, author: string): Payload {
    return this.append(this.get(ref) as FakeTicket, { body, author })
  }

  /** A question ends: answered in the Chat, withdrawn by its agent, or by the clock. */
  settleAsk(comment: Payload, outcome: string, text: string, by = 'chat'): Payload {
    const t = this.get(comment.ticket_id) as FakeTicket
    return this.append(t, {
      parent_id: comment.id,
      author: outcome === 'withdrawn' ? 'harness' : by,
      body: text,
      answer: { answer_text: text, outcome, by: { channel: by } },
    })
  }

  private append(t: FakeTicket, fields: Payload): Payload {
    const at = this.stamp()
    const comment: Payload = { id: `c${this.seq}`, ticket_id: t.id, parent_id: null, created_at: at, ...fields }
    t.comments.push(comment)
    t.updated_at = at
    this.record(t, 'comment.created', comment.author, at, [], comment.id)
    void this.emit('comment.created', t, at, comment)
    return comment
  }

  /** Who waits for it, by number: only a ticket read alone says so. */
  private waitedBy(t: FakeTicket): Payload {
    if (!this.ties) return {}
    const number = (x: FakeTicket) => Number(x.key.slice(4))
    const by = this.tickets.filter((x) => x.after_ids.includes(t.id) && !x.deleted_at)
    const waited_by = this.whole(by.sort((a, b) => number(a) - number(b)).map((x) => x.id)).slice(0, 50)
    return { waited_by, ...(by.length > 50 && { waited_by_total: by.length }) }
  }

  view(t: FakeTicket): Payload {
    const children = this.tickets.filter((c) => c.parent_id === t.id && !c.deleted_at)
    const parent = t.parent_id ? this.tickets.find((p) => p.id === t.parent_id) : undefined
    const brief = (b: FakeTicket) => ({
      id: b.id,
      key: b.key,
      title: b.title,
      status: b.status,
      priority: b.priority,
      assignee: b.assignee,
      deleted_at: b.deleted_at,
      project_id: b.project_id,
      release_id: b.release_id,
    })
    const { after_ids, ...own } = t
    return {
      ...own,
      ...(this.ties ? { after_ids, after: this.whole(after_ids) } : {}),
      open_questions: this.open(t).length,
      comment_count: t.comments.length,
      ...(this.isTeam ? { board: 'team' } : {}),
      parent: parent ? brief(parent) : null,
      children: children.map(brief),
      progress: {
        done: children.filter((c) => c.status === 'done').length,
        total: children.filter((c) => c.status !== 'canceled').length,
      },
      activity_total: t.activity.length,
    }
  }

  private record(t: FakeTicket, type: string, actor: string, at: string, changes: Payload[] = [], comment?: string) {
    t.activity.push({
      id: `a${this.seq++}`,
      ticket_id: t.id,
      // Counted in each ticket from 1, like board.rs `record`.
      seq: t.activity.length + 1,
      type,
      actor,
      at,
      ...(changes.length ? { changes } : {}),
      ...(comment ? { comment_id: comment } : {}),
    })
  }

  /** Set on a team's board: what it answers says so. */
  isTeam = false

  /** Deliveries in flight (`elsewhere` waits for them). */
  private sending: Promise<unknown>[] = []

  /** The `kanban::on-change` call of a write, delivered by the host when one is attached. */
  emit(event: string, t: FakeTicket, at = t.updated_at, comment: Payload | null = null): Promise<void> {
    return this.post({
      event,
      ...(this.isTeam ? { board: 'team' } : {}),
      ticket_id: t.id,
      ticket_key: t.key,
      ticket: this.summary(t),
      comment,
      activity: t.activity[t.activity.length - 1] ?? null,
      at,
    })
  }

  /** An event that names no ticket (`plan.updated`), delivered and drawn. */
  async announce(event: string): Promise<void> {
    void this.post({ event, at: new Date().toISOString() })
    await this.told()
  }

  /** To the observers that asked for it: events.rs `selects_event`. */
  private post(payload: Payload): Promise<void> {
    const { host } = this
    if (!host || this.deaf) return Promise.resolve()
    const heard = [...(host.subscriptions?.values() ?? [])].some(({ fn, args }) => {
      if (fn !== 'kanban::on-change') return false
      const { events } = (args ?? {}) as { events?: string[] }
      const asked = ['ticket.progress', 'plan.updated', 'working.updated']
      return events?.length ? events.includes(payload.event) : !asked.includes(payload.event)
    })
    if (host.subscriptions && !heard) return Promise.resolve()
    const sent = host.emitObserved('kanban::on-change', payload)
    this.sending.push(sent)
    return sent.then(() => {})
  }

  /** A write made by someone else (an agent, the console): the worker's answer, its events delivered. */
  async elsewhere(fn: string, payload: Payload): Promise<unknown> {
    const result = this.answer(`kanban::${fn}`, { actor: 'backend-engineer', ...payload })
    await this.told()
    return result
  }

  /** What someone else does, its events still on their way: the result delivers them, when the test wants. */
  later(work: () => unknown): () => Promise<void> {
    const { host } = this
    const calls: string[] = []
    const post = (_fn: string, args: Payload) => {
      calls.push(JSON.stringify(args))
      return Promise.resolve([])
    }
    this.host = { emitObserved: post } as never
    work()
    this.host = host
    return async () => {
      for (const args of calls) await host?.emitObserved('kanban::on-change', JSON.parse(args))
      await host?.settle()
    }
  }

  /** The events of the writes so far, delivered and drawn. */
  async told(): Promise<void> {
    await Promise.all(this.sending.splice(0))
    await this.host?.settle()
  }

  hold(fn: string): void {
    this.holding.add(`kanban::${fn}`)
  }

  waiting(fn: string): Held[] {
    return this.held.get(`kanban::${fn}`) ?? []
  }

  release(fn: string, value?: unknown): void {
    const id = `kanban::${fn}`
    this.holding.delete(id)
    const h = this.held.get(id)?.shift()
    if (h) h.resolve(value === undefined ? this.answer(id, h.payload) : value)
  }

  calls(): TestHostOptions['calls'] {
    const ids = [
      'config::info',
      'board::get',
      'ticket::list',
      'ticket::get',
      'ticket::lookup',
      'ticket::links',
      'ticket::create',
      'ticket::update',
      'ticket::move',
      'ticket::delete',
      'ticket::restore',
      'comment::create',
      'question::list',
      'question::answer',
      'agent::list',
      'project::list',
      'project::create',
      'project::agents',
      'project::options',
      'milestone::options',
      'release::list',
      'member::list',
      'member::invite',
      'member::remove',
      'team::join',
      'inbox::list',
      'inbox::read',
      'overview::get',
      'ticket::criterion',
      'milestone::get',
      'milestone::create',
      'milestone::update',
      'milestone::complete',
      'milestone::reopen',
      'milestone::delete',
    ]
    const out: Record<string, (payload: any) => unknown> = {}
    for (const id of ids) {
      const fn = `kanban::${id}`
      out[fn] = (payload) => {
        const p = (payload ?? {}) as Payload
        if (this.holding.has(fn)) {
          return new Promise((resolve, reject) => {
            const list = this.held.get(fn) ?? []
            list.push({ resolve, reject: (err) => reject(asSent(err)), payload: p })
            this.held.set(fn, list)
          })
        }
        try {
          const said = this.answer(fn, p)
          return said instanceof Promise
            ? said.catch((err) => {
                throw asSent(err)
              })
            : said
        } catch (err) {
          throw asSent(err as Error)
        }
      }
    }
    return out
  }

  /** By its id: a deleted one isn't there. */
  private milestone(id: string): Payload {
    const m = this.milestones.find((x) => x.id === id)
    if (!m) throw new HostError('invocation_failed', `milestone not found: ${id}`)
    return m
  }

  /** A project's milestones, in order. */
  stepsOf(project: string): Payload[] {
    return this.milestones.filter((m) => m.project_id === project).sort((a, b) => a.n - b.n)
  }

  /** Puts one at a place of its project (from 0): the others move over. */
  private place(m: Payload, at: number): void {
    const steps = this.stepsOf(m.project_id).filter((x) => x !== m)
    steps.splice(at, 0, m)
    steps.forEach((x, i) => {
      x.n = i + 1
    })
    this.milestones = [...this.milestones.filter((x) => x.project_id !== m.project_id), ...steps]
  }

  private page<T>(rows: T[], p: Payload): T[] {
    const from = p.offset ?? 0
    return p.limit ? rows.slice(from, from + p.limit) : rows.slice(from)
  }

  private plan() {
    const live = this.tickets.filter((t) => !t.deleted_at)
    const tally = (keep: (t: FakeTicket) => boolean) => {
      const mine = live.filter(keep)
      return {
        total: mine.filter((t) => t.status !== 'canceled').length,
        done: mine.filter((t) => t.status === 'done').length,
      }
    }
    return {
      projects: this.projects.map((p) => ({
        ...p,
        status: p.archived_at ? 'archived' : 'active',
        ...tally((t) => t.project_id === p.id),
      })),
      releases: this.releases.map((r) => ({
        ...r,
        status: r.released_at ? 'released' : 'planned',
        ...tally((t) => t.release_id === r.id),
      })),
    }
  }

  /** A ticket, a project or a milestone of this board. */
  has(ref: string): boolean {
    return !!this.get(ref) || [...this.projects, ...this.milestones].some((x) => x.id === ref)
  }

  answer(fn: string, p: Payload): unknown {
    const name = fn.slice('kanban::'.length)
    if (p.board === 'team') {
      const { board: _b, ...payload } = p
      if (!this.team) throw new HostError('invocation_failed', 'NO_TEAM_BOARD: this machine has no team board')
      return this.team.answer(fn, payload)
    }
    // One that names no board goes where what it names is, like route.rs.
    const named = [p.id, p.ticket_id, p.project, p.milestone].find((ref) => typeof ref === 'string' && ref)
    if (named && this.team && !this.has(named) && this.team.has(named)) return this.team.answer(fn, p)
    const override = this.overrides[name]
    if (override) return override(p)
    const fail = (message: string) => {
      throw new HostError('invocation_failed', message)
    }
    const found = (ref: string) => this.get(String(ref ?? '')) ?? fail(`ticket not found: ${ref}`)
    switch (name) {
      case 'config::info':
        return {
          remote: this.remote,
          columns: this.columns,
          priorities: this.priorities,
          default_status: 'backlog',
          done_status: 'done',
          canceled_status: 'canceled',
          id_prefix: this.prefix,
        }
      case 'board::get':
        return {
          columns: this.columns.flatMap((c) => {
            if (p.statuses && !p.statuses.includes(c.id)) return []
            const rows = this.column(c.id)
            return {
              id: c.id,
              label: c.label,
              tickets: this.page(rows, p).map((t) => this.summary(t)),
              total: rows.length,
            }
          }),
          ticket_count: this.tickets.filter((t) => !t.deleted_at).length,
          deleted_count: this.tickets.filter((t) => t.deleted_at).length,
          priorities: this.priorities,
          default_status: 'backlog',
          done_status: 'done',
          canceled_status: 'canceled',
          id_prefix: this.prefix,
          updated_at: new Date(Math.max(Date.now(), this.clock)).toISOString(),
          // The newest write the read holds, like functions.rs `newest_write`.
          as_of: this.tickets.reduce((m, t) => (t.updated_at > m ? t.updated_at : m), '1970-01-01T00:00:00.000Z'),
          ...this.plan(),
          milestones: this.milestones,
        }
      case 'ticket::list': {
        const rows = this.column(p.status)
        const tickets = this.page(rows, p).map((t) => this.summary(t))
        return { tickets, count: tickets.length, total: rows.length }
      }
      case 'ticket::get':
        return { ...this.view(found(p.id)), ...this.waitedBy(found(p.id)) }
      case 'ticket::lookup': {
        const named = (p.keys as string[]).map((key) => [key, this.get(key)] as const)
        const has = (t?: FakeTicket) => !!t && (p.include_deleted || !t.deleted_at)
        const tickets = named.filter(([, t]) => has(t)).map(([, t]) => ({ key: t?.key, id: t?.id, title: t?.title }))
        const missing = named.filter(([, t]) => !has(t)).map(([key]) => key)
        if (!this.team || !missing.length) return { tickets, missing }
        // What is not here is looked for on the team's board.
        const there = this.team.answer(fn, { ...p, keys: missing }) as { tickets: Payload[]; missing: string[] }
        return {
          tickets: [...tickets, ...there.tickets.map((t) => ({ ...t, board: 'team' }))],
          missing: there.missing,
        }
      }
      case 'ticket::links': {
        const t = found(p.id)
        const keys = (text: string) => (text.match(/KAN-\d+/g) ?? []).map((k) => k.toUpperCase())
        const own = new Set([t.title, t.description, ...t.comments.map((c) => c.body)].flatMap(keys))
        const live = this.tickets.filter((x) => !x.deleted_at && x.id !== t.id)
        return {
          mentions: live.filter((x) => own.has(x.key)).map((x) => this.summary(x)),
          mentioned_by: live
            .filter((x) => [x.title, x.description, ...x.comments.map((c) => c.body)].flatMap(keys).includes(t.key))
            .map((x) => this.summary(x)),
        }
      }
      case 'ticket::create': {
        if (!String(p.title ?? '').trim()) fail('title is required')
        const t = this.add({
          title: p.title,
          description: p.description ?? '',
          status: p.status ?? 'backlog',
          priority: p.priority ?? 'low',
          assignee: p.assignee ?? null,
          labels: p.labels ?? [],
          parent_id: p.parent ? found(p.parent).id : null,
          project_id: p.project ?? null,
          release_id: p.release ?? null,
          milestone_ids: p.milestones ?? [],
          after_ids: p.after ? this.afterOf(p) : [],
          created_by: p.actor ?? 'user',
        })
        void this.emit('ticket.created', t)
        return this.view(t)
      }
      case 'ticket::update': {
        const t = found(p.id)
        if (p.if_unchanged_since) {
          const later = t.activity.filter((a) => a.at > p.if_unchanged_since)
          const clash = later.find((a) => (a.changes ?? []).some((c: Payload) => c.field in p))
          if (clash) fail(`EDIT_CONFLICT: ${clash.actor} changed it at ${clash.at}`)
        }
        const at = this.stamp()
        const changes: Payload[] = []
        const set = (field: keyof FakeTicket, value: unknown, key = field as string) => {
          if (JSON.stringify(t[field]) === JSON.stringify(value)) return
          changes.push({ field: key, from: t[field] ?? null, to: value ?? null })
          ;(t as any)[field] = value
        }
        if ('title' in p) set('title', p.title)
        if ('description' in p) set('description', p.description)
        if ('priority' in p) set('priority', p.priority)
        if ('assignee' in p) set('assignee', p.assignee)
        if ('status' in p) {
          if (t.deleted_at) fail('cannot change the status of a deleted ticket')
          if (p.status !== t.status) {
            const order = this.max(p.status) + 1
            set('status', p.status)
            t.order = order
          }
        }
        if ('labels' in p) set('labels', p.labels)
        if (p.remove_labels || p.add_labels) {
          let labels = t.labels.filter(
            (l) => !(p.remove_labels ?? []).some((r: string) => r.toLowerCase() === l.toLowerCase()),
          )
          for (const l of p.add_labels ?? [])
            if (!labels.some((x) => x.toLowerCase() === l.toLowerCase())) labels = [...labels, l]
          set('labels', labels)
        }
        if ('parent' in p) set('parent_id', p.parent === null ? null : found(p.parent).id, 'parent')
        if ('project' in p) set('project_id', p.project, 'project')
        if ('release' in p) set('release_id', p.release, 'release')
        if ('due_at' in p) set('due_at', p.due_at)
        if (p.after || p.add_after || p.remove_after) {
          const keys = (ids: string[]) => this.tied(ids).map((x) => x.key)
          const [was, now] = [t.after_ids, this.afterOf(p, t)]
          if (was.join() !== now.join()) changes.push({ field: 'after', from: keys(was), to: keys(now) })
          t.after_ids = now
        }
        if (p.criteria) {
          // The same words keep what they had.
          const was = Array.isArray(t.criteria) ? t.criteria : []
          set(
            'criteria',
            p.criteria.map(
              (c: string) => was.find((x) => x.text === c) ?? { id: `m${this.seq++}`, text: c, met: false },
            ),
          )
        }
        if (p.milestones || p.add_milestones || p.remove_milestones) {
          const ids = new Set<string>(p.milestones ?? t.milestone_ids)
          for (const id of p.remove_milestones ?? []) ids.delete(this.milestone(id).id)
          for (const id of p.add_milestones ?? []) ids.add(this.milestone(id).id)
          for (const id of ids)
            if (this.milestone(id).project_id !== t.project_id) fail('milestone/other_project: not in this project')
          // In the project's order (milestones.rs `file`).
          set(
            'milestone_ids',
            this.milestones.filter((m) => ids.has(m.id)).map((m) => m.id),
          )
        }
        if (changes.length) {
          t.updated_at = at
          this.record(t, 'ticket.updated', p.actor ?? 'user', at, changes)
          void this.emit('ticket.updated', t)
        }
        return this.view(t)
      }
      case 'ticket::move': {
        const t = found(p.id)
        if (t.deleted_at) fail('cannot move a deleted ticket')
        if (!this.columns.some((c) => c.id === p.status)) fail(`unknown status: ${p.status}`)
        const previous = t.status
        const column = this.column(p.status)
        const ordered = column.filter((x) => x.id !== t.id)
        const at = Math.min(p.index ?? ordered.length, ordered.length)
        ordered.splice(at, 0, t)
        if (previous === p.status && column.every((x, i) => x.id === ordered[i].id)) return this.view(t)
        ordered.forEach((x, i) => {
          x.order = i + 1
        })
        const stamp = this.stamp()
        t.status = p.status
        t.updated_at = stamp
        if (previous !== p.status) {
          this.column(previous).forEach((x, i) => {
            x.order = i + 1
          })
          this.record(t, 'ticket.moved', p.actor ?? 'user', stamp, [{ field: 'status', from: previous, to: p.status }])
        }
        void this.emit('ticket.moved', t)
        return this.view(t)
      }
      case 'ticket::delete':
      case 'ticket::restore': {
        const t = found(p.id)
        const deleting = name === 'ticket::delete'
        if (deleting === !!t.deleted_at) return this.view(t)
        const at = this.stamp()
        t.deleted_at = deleting ? at : null
        t.updated_at = at
        this.record(t, deleting ? 'ticket.deleted' : 'ticket.restored', p.actor ?? 'user', at)
        void this.emit(deleting ? 'ticket.deleted' : 'ticket.restored', t)
        return this.view(t)
      }
      case 'comment::create': {
        const t = found(p.ticket_id)
        if (!String(p.body ?? '').trim()) fail('body is required')
        let parent = p.parent_id ? t.comments.find((c) => c.id === p.parent_id) : undefined
        if (p.parent_id && !parent) fail(`comment not found: ${p.parent_id}`)
        if (parent?.parent_id) parent = t.comments.find((c) => c.id === parent?.parent_id)
        const comment = this.append(t, { parent_id: parent?.id ?? null, body: p.body, author: p.author ?? 'user' })
        return { comment, ticket: this.view(t) }
      }
      case 'ticket::criterion': {
        const t = found(p.id)
        const c = (t.criteria as Payload[]).find((x) => x.id === p.criterion || x.text === p.criterion)
        if (!c) return fail(`${t.key} has no such criterion: ${p.criterion}`)
        if (p.met && !p.proof && p.actor !== 'user') fail('proof is required: say how you know it is met')
        if (c.met !== p.met) {
          const at = this.stamp()
          Object.assign(c, { met: p.met, proof: p.met ? (p.proof ?? null) : null, by: p.actor ?? 'user', at })
          t.updated_at = at
          this.record(t, 'ticket.updated', p.actor ?? 'user', at, [
            { field: 'criterion', from: p.met ? null : c.text, to: p.met ? c.text : null },
          ])
          void this.emit('ticket.progress', t)
        }
        return {
          id: t.id,
          key: t.key,
          status: t.status,
          criteria: this.summary(t).criteria,
          plan: t.plan,
          criterion: c,
        }
      }
      case 'milestone::get':
        return { description: '', ...this.milestone(p.milestone), tickets: [] }
      case 'milestone::create': {
        const steps = this.stepsOf(p.project)
        if (steps.some((m) => m.name.toLowerCase() === p.name.toLowerCase()))
          fail(`${p.project} already has a milestone named ${p.name}`)
        const m: Payload = {
          id: `ms${this.seq++}`,
          project_id: p.project,
          name: p.name,
          description: p.description ?? '',
          due: p.target_at ? Date.parse(`${p.target_at}T23:59:59.999Z`) : null,
          start: null,
          lands: null,
          off_days: 0,
          state: 'planned',
          completed_at: null,
          counts: { todo: 0, doing: 0, review: 0, done: 0, total: 0 },
          for_you: 0,
          reopened: 0,
        }
        const at = 'after' in p ? steps.findIndex((s) => s.id === p.after) + 1 : steps.length
        this.place(m, at)
        return m
      }
      case 'milestone::update': {
        const m = this.milestone(p.milestone)
        if (p.name) m.name = p.name
        if ('description' in p) m.description = p.description
        if ('target_at' in p) m.due = p.target_at ? Date.parse(`${p.target_at}T23:59:59.999Z`) : null
        if (p.order) this.place(m, p.order - 1)
        return m
      }
      case 'milestone::complete': {
        const m = this.milestone(p.milestone)
        if (m.state === 'completed') fail(`milestone ${m.name} is already completed`)
        const open = this.tickets.filter(
          (t) => !t.deleted_at && t.milestone_ids.includes(m.id) && !['done', 'canceled'].includes(t.status),
        )
        if (open.length && !('move_open_to' in p))
          fail(`${open.length} tickets are not done; choose where they go (move_open_to: …)`)
        for (const t of open) {
          t.milestone_ids = t.milestone_ids.filter((id) => id !== m.id)
          if (p.move_open_to) t.milestone_ids.push(p.move_open_to)
        }
        Object.assign(m, { state: 'completed', completed_at: Date.now(), lands: null })
        m.counts = { ...m.counts, todo: 0, doing: 0, review: 0, total: m.counts.done }
        return { milestone: m, moved: open.map((t) => ({ id: t.id, key: t.key })) }
      }
      case 'milestone::reopen':
        return Object.assign(this.milestone(p.milestone), { state: 'active', completed_at: null })
      case 'milestone::delete': {
        const m = this.milestone(p.milestone)
        if (m.state === 'completed') fail(`milestone ${m.name} is completed; reopen it before deleting it`)
        for (const t of this.tickets) t.milestone_ids = t.milestone_ids.filter((id) => id !== m.id)
        this.milestones = this.milestones.filter((x) => x !== m)
        this.stepsOf(m.project_id).forEach((x, i) => {
          x.n = i + 1
        })
        return { deleted: true, tickets: [] }
      }
      case 'question::list': {
        const all = this.tickets
          .flatMap((t) => t.comments.filter((c) => c.question).map((c) => ({ t, c })))
          .map(({ t, c }) => ({ comment: c, state: this.open(t).includes(c) ? 'open' : 'answered', answer: null }))
          .sort((a, b) => (a.comment.created_at < b.comment.created_at ? 1 : -1))
        const from = p.cursor ? all.findIndex((q) => q.comment.id === p.cursor) + 1 : 0
        const rows = all.slice(from).filter((q) => !p.state || q.state === p.state)
        const questions = rows.slice(0, p.limit ?? 100)
        return {
          questions,
          count: questions.length,
          cursor: rows.length > questions.length ? questions[questions.length - 1].comment.id : null,
        }
      }
      case 'question::answer': {
        const t = found(p.ticket_id)
        const asked = t.comments.find((c) => c.id === p.comment_id) ?? fail('question comment not found on this ticket')
        if (!String(p.user ?? '').trim() || !!p.dismissed === !!p.answers)
          fail('user and exactly one of answers or dismissed are required')
        const closed = t.comments.find((c) => c.parent_id === asked.id && c.answer)
        const by = this.taken.get(asked.id) ?? closed?.answer.by.channel
        if (closed?.answer.outcome === 'withdrawn') fail('harness/invalid_request: question withdrawn by the asker')
        if (by) fail(`harness/invalid_request: already answered by ${by}`)
        const { questions } = asked.question
        if (p.answers && p.answers.length !== questions.length)
          fail(`harness/invalid_request: expected ${questions.length} answers`)
        const lines = (p.answers ?? []).map((a: Payload, i: number) => {
          const q = questions[i]
          if (a.header !== q.header) fail(`harness/invalid_request: answer ${i} does not match question ${q.header}`)
          if (a.choice && a.other) fail('harness/invalid_request: a single choice takes choice or other, not both')
          for (const c of [a.choice, ...(a.choices ?? [])])
            if (c && !q.options.some((o: Payload) => o.label === c)) fail(`harness/invalid_request: no option ${c}`)
          return `${q.header}: ${a.skipped ? 'skipped' : [a.choice, ...(a.choices ?? []), a.other].filter(Boolean).join(', ')}`
        })
        const outcome = p.dismissed ? 'dismissed' : 'answered'
        this.append(t, {
          parent_id: asked.id,
          author: p.user,
          body: lines.join('\n'),
          answer: { answer_text: lines.join('\n'), outcome, by: { channel: 'kanban', user: p.user } },
        })
        return { outcome }
      }
      case 'agent::list':
        return { source: 'directory', agents: this.agents }
      case 'member::list':
        return {
          team: this.people.length > 0,
          admin: true,
          url: null,
          team_link: this.teamLink,
          people: this.people,
          invites: this.invites,
        }
      case 'member::invite':
        if (!p.name) {
          this.invites.push({
            id: 'link',
            name: '',
            anyone: true,
            used: 0,
            admin: false,
            expires_at: '2027-01-03T00:00:00Z',
          })
          return { name: '', invite: 'wss://team.example.com#idl_1', link: 'https://team.example.com/#idl_1' }
        }
        this.invites.push({ id: `i:${p.name}`, name: p.name, admin: false, expires_at: '2027-01-03T00:00:00Z' })
        return { name: p.name, invite: `wss://team.example.com#${p.name}`, expires_at: '2027-01-03T00:00:00Z' }
      case 'member::remove':
        this.invites = this.invites.filter((i) => i.id !== p.who)
        for (const person of this.people) if (person.name === p.who) person.active = false
        return this.answer('kanban::member::list', {})
      case 'team::join':
        if (!/^(wss|https):/.test(String(p.invite))) fail('INVALID_INVITE: this is not an invite')
        this.remote = remoteInfo()
        return this.remote
      case 'inbox::list':
        return { notices: this.notices, unread: this.notices.filter((n) => !n.read).length }
      case 'inbox::read':
        for (const n of this.notices) if (p.ids ? p.ids.includes(n.id) : n.at <= p.up_to) n.read = true
        return { unread: this.notices.filter((n) => !n.read).length }
      case 'project::list':
        return { projects: this.plan().projects }
      case 'release::list':
        return { releases: this.plan().releases }
      case 'project::create': {
        if (this.projects.some((x) => x.name.toLowerCase() === p.name.toLowerCase()))
          fail(`a project named ${p.name} already exists`)
        const project = { id: `p${this.projects.length + 1}`, color: null, lead: null, archived_at: null, ...p }
        this.projects.push(project)
        return { ...project, status: 'active', total: 0, done: 0 }
      }
      case 'project::agents': {
        const rules = this.rules[p.project] ?? fail(`no dispatch rule names project ${p.project}`)
        const from = rules.reduce((sum, r) => sum + r.max, 0)
        if (p.agents < rules.length) fail(`agents must be from ${rules.length} to 99, got ${p.agents}`)
        // As limits.rs shares them, roughly: the first rule takes the difference it can.
        let off = p.agents - from
        const to = rules.map((r) => {
          const next = Math.max(1, r.max + off)
          off -= next - r.max
          return { agent: r.agent, from: r.max, to: next }
        })
        if (!p.dry_run)
          rules.forEach((r, i) => {
            r.max = to[i].to
          })
        return { from, to: p.agents, rules: to }
      }
      // The choices of a widget's form, from the same overview (kanban/src/choices.rs).
      case 'project::options':
      case 'milestone::options': {
        const { projects = [] } = (this.overview?.({}) ?? {}) as Payload
        const works = projects.filter((x: Payload) => x.kind === 'work')
        const done = (c: Payload) => (c.total ? `${c.done} of ${c.total} done` : 'No tickets yet')
        const options =
          name === 'project::options'
            ? works.map((x: Payload) => ({ value: x.id, label: x.name, detail: done(x.counts) }))
            : works.flatMap((x: Payload) =>
                x.milestones
                  .filter((m: Payload) => m.state !== 'completed')
                  .map((m: Payload) => ({ value: m.id, label: m.name, detail: `${x.name}, ${done(m.counts)}` })),
              )
        const any = name === 'project::options' ? 'Every project' : 'The next one due'
        return { options: [{ value: 'any', label: any }, ...options].slice(0, 64) }
      }
      case 'overview::get':
        if (!this.overview) throw new HostError('function_not_found', `Function ${fn} not found`)
        return this.isTeam ? { ...(this.overview(p) as Payload), board: 'team' } : this.overview(p)
      default:
        throw new HostError('function_not_found', `Function ${fn} not found`)
    }
  }
}

/**
 * What the person answers, in order: `menus` are the labels picked in the
 * next action menus (a label the menu lacks, or none left, dismisses it),
 * `confirms` the next confirmations (none left = Cancel).
 */
export class Answers {
  menus: string[] = []
  confirms: boolean[] = []
  ui(): NonNullable<TestHostOptions['ui']> {
    return {
      actionMenu: (args: any) => {
        const label = this.menus.shift()
        return label === undefined ? -1 : (args.actions as { label: string }[]).findIndex((a) => a.label === label)
      },
      confirm: () => this.confirms.shift() ?? false,
    }
  }
}

export interface Started {
  host: TestHost
  fake: FakeKanban
  answers: Answers
}

/** A host running the app's bundle against `fake`, with the root page mounted and the board read. */
export async function start(
  options: {
    fake?: FakeKanban
    env?: Partial<Env>
    ui?: TestHostOptions['ui']
    storage?: TestHostOptions['storage']
    mount?: boolean
    /** Deliver the writes' `kanban::on-change` calls through the host (default true). */
    live?: boolean
    /** The time the app starts at, and `tick` moves; without it, this machine's. */
    now?: number
  } = {},
): Promise<Started> {
  const fake = options.fake ?? sample()
  const answers = new Answers()
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'kanban',
    calls: fake.calls(),
    env: options.env,
    ui: options.ui ?? answers.ui(),
    // The tickets, unless a test says where the person was: the app opens on Pulse.
    storage: { view: 'board', ...options.storage },
    now: options.now,
  })
  if (options.live !== false) {
    fake.host = host
    if (fake.team) fake.team.host = host
  }
  if (options.mount !== false) {
    await host.mount('root')
    await host.settle()
  }
  return { host, fake, answers }
}

/** The node `target` on the top card (a page pushed over the root has its own `ticket`, `composer`…). */
export function onTop(host: TestHost, target: string | Record<string, unknown>): number {
  const inst = host.deck.at(-1)?.inst
  const root = inst === undefined ? undefined : host.roots.get(inst)
  const found = root === undefined ? [] : host.findAll(target as any, { within: root })
  if (found.length !== 1) throw new Error(`${found.length} nodes match ${JSON.stringify(target)} on the top card`)
  return found[0].id
}

/** The name and params of the top card. */
export const topCard = (host: TestHost) => host.deck.at(-1)

/** A small board: a parent with subtasks, labels, pills, comments with a reply, and a link in the text. */
export function sample(): FakeKanban {
  const f = new FakeKanban()
  const parent = f.add({
    title: 'Search v2',
    status: 'in_progress',
    priority: 'high',
    assignee: 'tech-lead',
    labels: ['search', 'frontend', 'backend', 'ux'],
    project_id: 'p1',
    release_id: 'r1',
    description: 'The search epic. See KAN-4 for the index.',
  })
  f.add({
    title: 'Persist filters in the URL',
    status: 'todo',
    parent_id: parent.id,
    assignee: 'frontend-engineer',
    labels: ['frontend'],
  })
  f.add({ title: 'Index titles', status: 'done', parent_id: parent.id, assignee: 'backend-engineer' })
  const review = f.add({
    title: 'Search index',
    status: 'in_review',
    priority: 'urgent',
    assignee: 'backend-engineer',
    pills: [
      { icon: 'calendar', text: 'Fri 17:00' },
      { icon: 'no-such-icon', text: 'Prod' },
    ],
    description: '## Done\n\n- Built it\n- Tested it, see [the run](https://ci.example.com/run/7)\n\nPart of KAN-1.',
  })
  f.add({ title: 'Write the docs', status: 'backlog', priority: 'low' })
  // Before the test's own writes: the board starts with a conversation.
  const said = f.answer('kanban::comment::create', {
    ticket_id: review.id,
    body: 'Pushed the fix; ready for review.',
    author: 'backend-engineer',
  }) as Payload
  f.answer('kanban::comment::create', {
    ticket_id: review.id,
    body: 'Looks good, **merging**.',
    parent_id: said.comment.id,
  })
  return f
}

/** What the worker says of a team's board it is connected to, as Ana. */
export const remoteInfo = (over: Payload = {}): Payload => ({
  server: 'team.example.com',
  host: 'team.example.com',
  user: 'ana',
  admin: true,
  connected: true,
  error: null,
  code: null,
  ...over,
})

const person = (id: string, name: string, over: Payload = {}): Payload => ({
  id,
  name,
  display_name: name,
  you: id === 'user',
  host: false,
  admin: false,
  connected: true,
  machines: 1,
  active: true,
  ...over,
})

/** The small board of a machine that is on a team, as Ana, with Clara, who has the board, and Bruno, who left. */
export function onTeam(): FakeKanban {
  const f = sample()
  const team = new FakeKanban()
  team.isTeam = true
  team.prefix = 'TEAM'
  team.agents = []
  team.projects = []
  team.releases = []
  team.people = [
    person('user', 'ana'),
    person('clara', 'clara', { host: true, admin: true }),
    person('duda', 'duda', { connected: false }),
    person('bruno', 'bruno', { active: false, connected: false }),
  ]
  const ids = (t: FakeTicket) => {
    // Of another board: its ids are not the local ones.
    t.id = `team-${t.id}`
    for (const a of t.activity) a.ticket_id = t.id
    return t
  }
  const login = ids(team.add({ title: 'Login page', status: 'in_progress', assignee: 'tech-lead' }))
  login.assignee_owner = 'clara'
  login.claim = { by: 'tech-lead', owner: 'clara', status: 'in_progress', at: T(-3 * HOUR) }
  login.created_by = 'clara'
  login.activity[0].actor = 'clara'
  login.activity.push({
    id: 'ta1',
    ticket_id: login.id,
    seq: team.seq++,
    type: 'ticket.updated',
    actor: 'tech-lead',
    owner: 'clara',
    at: login.updated_at,
    changes: [{ field: 'claim', from: null, to: 'tech-lead' }],
  })
  ids(team.add({ title: 'Sign-up form', status: 'todo', assignee: 'duda' }))
  f.team = team
  f.remote = remoteInfo()
  return f
}

const laneTag = (node: { props?: Record<string, unknown> }) => String(node.props?.testTag ?? '')

/** The lanes in the order they are drawn, by column (`@you`: what waits for the person). */
export const laneOrder = (host: TestHost) => host.lanes('lanes').lanes.map((l) => laneTag(l).slice('lane:'.length))

/** The count over a lane. */
export function countOf(host: TestHost, column: string): string | null | undefined {
  return host.lanes('lanes').counts[laneOrder(host).indexOf(column)]
}

/** The person goes to a lane: a phone's tab. */
export async function goTo(host: TestHost, column: string): Promise<void> {
  await host.select('lanes', laneOrder(host).indexOf(column))
}

/** What the ⋮ of the board opens. */
export async function fromMenu({ host, answers }: Pick<Started, 'host' | 'answers'>, label: string): Promise<void> {
  answers.menus.push(label)
  await host.press('board-menu')
  await host.settle()
}

/** The words of a Sentence, as a person reads them (no-break spaces as spaces). */
export function sentenceOf(host: TestHost, target: string | number): string {
  const parts = host.prop(target, 'parts') as (string | { text: string })[]
  return parts
    .map((p) => (typeof p === 'string' ? p : p.text))
    .join(' ')
    .replace(/\u00a0/g, ' ')
    .replace(/ ([.,])/g, '$1')
}

/** Back to the page under it, and what a person takes to touch something there. */
export async function back(host: TestHost): Promise<void> {
  await host.back()
  await host.tick(500)
}

/** Opens a ticket from its card. */
export async function openCard(host: TestHost, column: string, id: string): Promise<void> {
  // On a phone the lanes beside the one on screen get their cards a moment later.
  await host.tick(5)
  await host.itemPress(`lane:${column}`, id)
  await host.settle()
}

/** The payloads of every `call` of `fn` (without `kanban::`), in order. */
export function callsOf(host: TestHost, fn: string): Payload[] {
  return host.requests
    .filter((r) => r.method === 'call' && r.args.fn === `kanban::${fn}`)
    .map((r) => (r.args.payload ?? {}) as Payload)
}

/** How the board was read, in order: which part of it. Whose days its milestones are in goes with every one of them. */
export const boardReads = (host: TestHost): Payload[] => callsOf(host, 'board::get').map(({ zone, ...part }) => part)

/** The cards of a lane as the host holds them. */
export function cards(host: TestHost, lane: string): Payload[] {
  return host.items(`lane:${lane}`) as Payload[]
}

export const keysOf = (host: TestHost, lane: string) => cards(host, lane).map((c) => c.ticketKey)

/** A worker's own words as they arrive: its SDK puts this before them. */
const asSent = (err: Error & { code?: string }): Error =>
  err.code && err.code !== 'invocation_failed'
    ? err
    : new HostError('invocation_failed', `handler error: ${err.message}`)

/** A call the engine never answered: the write may have been made (`did`), or not. */
export const unanswered = (code: 'timeout' | 'connection_lost' = 'timeout') =>
  new HostError(code, 'invocation timed out')

export function shown(host: TestHost, testTag: string): boolean {
  const all = host.findAll(testTag)
  return all.length > 0 && all.every((n) => n.props?.visible !== false)
}

type Item = Record<string, any>

/** The items of a ticket's List (default: the one on screen as `conversation`). */
export const ticketList = (host: TestHost, list: string | number = 'conversation'): Item[] => host.items(list) as Item[]

/** The changes (one line for several, unless unfolded) and the comments of a ticket's List, in order. */
export const talkOf = (host: TestHost, list: string | number = 'conversation') =>
  ticketList(host, list).filter((i) => i.kind === 1 || i.isChange)

/** The description's pieces (kind 2). */
export const piecesOf = (host: TestHost, list: string | number = 'conversation') =>
  ticketList(host, list).filter((i) => i.kind === 2)

/** The description as drawn: its pieces joined. */
export const descriptionOf = (host: TestHost, list: string | number = 'conversation') =>
  piecesOf(host, list)
    .map((i) => i.text)
    .join('')

/** One item by key. */
export const itemOf = (host: TestHost, key: string, list: string | number = 'conversation') =>
  ticketList(host, list).find((i) => i.key === key)

/** A tap on `href` in the description piece that holds it. */
export async function tapLink(host: TestHost, href: string, list: string | number = 'conversation'): Promise<void> {
  const piece = piecesOf(host, list).find((i) => String(i.text).includes(`(${href}`))
  if (!piece) throw new Error(`no description piece links to ${href}`)
  await host.itemEmit(list, piece.key, { type: 'Markdown' }, 'link', [href])
}

/** About `size` characters of varied Markdown: paragraphs, a loose list, a table, a fence with blank lines inside. */
export function longMarkdown(size = 20_000): string {
  const parts: string[] = []
  let n = 0
  while (parts.join('\n\n').length < size) {
    n++
    parts.push(
      `## Section ${n}`,
      `Paragraph ${n} explains a thing at some length, with **bold**, a \`code span\` and a [link](https://example.com/${n}). It goes on for a while so that the section has some weight to it, like an agent's report does.`,
      `- item one of ${n}\n\n- item two of ${n}, loose\n\n  continued under it\n\n- item three`,
      `| step | phone |\n|---|---|\n| lift ${n} | 400 ms |\n| switch | 400 ms |`,
      `\`\`\`ts\nconst a${n} = 1\n\n\n// two blank lines above, inside the fence\nconst b = 2\n\`\`\``,
    )
  }
  return parts.join('\n\n')
}
