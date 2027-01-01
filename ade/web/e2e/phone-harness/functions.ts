import type {
  ContentBlock,
  SessionMeta,
  TranscriptItem,
} from '@/lib/sessions/types'
import { deployEvents } from '@/stories/fixtures/background-fixtures'
import { rawSplits } from '@/stories/fixtures/claude-accounts-fixtures'
import { EngineError, type FakeEngine, type Handler } from './engine'
import { sizeOf } from './pictures'
import { CHANGES } from './scenes-calls'
import { listFunctions } from './scenes-list'
import { permissionFunctions } from './scenes-permissions'
import type { Turns } from './turn'
import { newId, type Row, type Session, type World } from './world'

/**
 * The engine's functions over the demo's world. A write changes the world and
 * fires the event the real one fires, so the page hears of it the usual way.
 * A function that is not here fails as one that is not registered.
 */
export function functionsOf(
  engine: FakeEngine,
  world: World,
  turns: Turns,
): Record<string, Handler> {
  const stamp = () => ({ timestamp: Date.now() })

  const need = (id: string): Session => {
    const found = world.sessions.get(id)
    if (!found) throw new EngineError('session/not_found', `No session ${id}`)
    return found
  }
  const metaChanged = ({ meta }: Session) => {
    meta.updated_at = Date.now()
    engine.fire('session::on-meta-updated', {
      session_id: meta.session_id,
      title: meta.title,
      description: meta.description,
      metadata: meta.metadata,
      harness: meta.harness,
      ...stamp(),
    })
    return { meta }
  }
  const patch = (id: string, set: Row, unset: string[] = []) => {
    const found = need(id)
    const metadata = { ...found.meta.metadata, ...set }
    for (const key of unset) delete metadata[key]
    found.meta.metadata = metadata
    return metaChanged(found)
  }
  const ensure = (input: Row) => {
    const id = String(input.session_id)
    const known = world.sessions.get(id)
    if (known) return { meta: known.meta, created: false }
    const meta: SessionMeta = {
      session_id: id,
      title: String(input.title ?? ''),
      description: '',
      status: 'idle',
      kind: 'user',
      harness: String(input.harness ?? 'iii'),
      metadata: { surface: 'console', ...(input.metadata as Row) },
      created_at: Date.now(),
      updated_at: Date.now(),
      message_count: 0,
    }
    world.sessions.set(id, { meta, entries: [] })
    engine.fire('session::on-created', { ...meta })
    return { meta, created: true }
  }
  const remove = (id: string) => {
    if (!world.sessions.delete(id)) return false
    world.turns.delete(id)
    engine.fire('session::on-deleted', { session_id: id, ...stamp() })
    return true
  }
  /** A conversation and its sub-agents. */
  const tree = (root: string): string[] => [
    root,
    ...[...world.sessions.values()]
      .filter(({ meta }) => meta.metadata?.parent_session_id === root)
      .flatMap(({ meta }) => tree(meta.session_id)),
  ]
  const sideOf = (id: string) =>
    [...world.sessions.values()].filter(
      ({ meta }) => meta.metadata?.side_chat_of === id,
    )

  /** An entry as a page reads it: pictures by id, without their bytes. */
  const light = (item: TranscriptItem): TranscriptItem => {
    const message = item.message
    if (!message || !('content' in message)) return item
    return {
      ...item,
      message: {
        ...message,
        content: message.content.map((block) =>
          block.type === 'image' && block.attachment_id
            ? { ...block, data: '' }
            : block,
        ),
      } as TranscriptItem['message'],
    }
  }
  const at = (entries: TranscriptItem[], id: string, code: string) => {
    const index = entries.findIndex((entry) => entry.entry_id === id)
    if (index < 0) throw new EngineError(code, `${code}: no entry ${id}`)
    return index
  }

  const snapshot = (id: string) => turns.snapshot(id)
  const projectsChanged = (project_id: string, change: string) => {
    world.projectsRevision += 1
    engine.fire('harness::projects::on-changed', {
      revision: world.projectsRevision,
      project_id,
      change,
    })
  }
  const bring = (project: Row) => {
    let moved = 0
    for (const session of world.sessions.values()) {
      const root = (session.meta.metadata?.fs_scope as Row | undefined)?.root
      if (!(project.folders as string[]).includes(String(root))) continue
      patch(session.meta.session_id, { project_id: project.id })
      moved += 1
    }
    return moved
  }
  const accounts = () => world.claude.accounts as Row[]
  const accountsChanged = () =>
    engine.fire('tmux::on-changed', { change: 'accounts', ...stamp() })

  const settings = () => ({
    settings: {
      mode: world.approvalMode,
      always_allow: world.alwaysAllow,
      approved_always: world.standing.gate,
      mode_set_at: world.now,
    },
    source: 'session',
  })
  const settleAsk = (input: Row, state: string) => {
    const entry = world.asks.find(
      (row) =>
        row.session_id === input.session_id &&
        row.question_id === input.question_id,
    )
    if (!entry) throw new EngineError('ask/not_found', 'No such question')
    Object.assign(entry, { state, outcome: state, answers: input.answers })
    engine.fire('harness::on-ask-settled', { ...entry, ...stamp() })
    return entry
  }
  const options = (session_id: string): Row =>
    world.agentOptions.get(session_id) ?? {
      rev: 1,
      chosen: false,
      asks: true,
      auto_allow: false,
      options: [
        {
          id: 'mode',
          name: 'Mode',
          type: 'select',
          permission: true,
          value: 'default',
          values: [
            {
              value: 'default',
              name: 'Ask',
              description: 'Asks before it acts',
            },
            {
              value: 'acceptEdits',
              name: 'Accept edits',
              description: 'Edits files without asking',
            },
            {
              value: 'plan',
              name: 'Plan',
              description: 'Writes a plan and asks before it acts',
            },
          ],
        },
      ],
    }

  const git = (args: string[], cwd: string): string | null => {
    const branch = world.branches.get(cwd)
    if (!branch) return null
    const changes = world.changes.get(cwd) ?? []
    if (args.includes('status'))
      return [
        `## ${branch}...origin/${branch}${changes.length > 0 ? ' [ahead 2]' : ''}`,
        ...changes.map(([code, path]) => `${code} ${path}`),
        '',
      ].join('\n')
    if (args.includes('--numstat'))
      return changes
        .filter(([code]) => code !== '??')
        .map(([, path, added, removed]) => `${added}\t${removed}\t${path}`)
        .join('\n')
    if (args.includes('rev-parse'))
      return `${cwd}\ntrue\n${cwd}/.git\n${cwd}/.git\n`
    if (args.includes('--show-current')) return `${branch}\n`
    if (args.includes('branch')) return `${branch}\nmain\n`
    return ''
  }
  const gh = (args: string[]): string => {
    const option = (name: string) => args[args.indexOf(name) + 1]
    const repo = option('-R')
    const shown = (row: Row) => ({
      ...row,
      url: `https://github.com/${row.repo}/pull/${row.number}`,
    })
    const rows = world.pullRequests.filter((row) => row.repo === repo)
    const one = rows.find((row) => String(row.number) === args[2])
    if (args[1] === 'list')
      return JSON.stringify(
        rows.filter((row) => row.headRefName === option('--head')).map(shown),
      )
    if (args[1] === 'view') return one ? JSON.stringify(shown(one)) : ''
    if (args[1] === 'checks')
      return JSON.stringify(
        ((one?.checks as string[]) ?? []).map((bucket) => ({ bucket })),
      )
    return ''
  }
  const ran = (stdout: string | null) => ({
    exit_code: stdout === null ? 128 : 0,
    stdout: stdout ?? '',
    stderr: stdout === null ? 'fatal: not a git repository' : '',
  })

  const background = (harness: string): Record<string, Handler> => ({
    [`${harness}::background::list`]: ({ session_id }) => ({
      items: world.background.get(session_id)?.items ?? [],
      now_ms: Date.now(),
    }),
    [`${harness}::background::read`]: ({ session_id, id, after = 0 }) => {
      const held = world.background.get(session_id)
      const item = held?.items.find((row) => row.id === id)
      if (item?.kind === 'monitor') {
        const events = deployEvents(world.now).filter((row) => row.seq > after)
        return {
          events: events.map(({ atMs, ...row }) => ({ ...row, at_ms: atMs })),
          next: 9,
          more: false,
        }
      }
      const text = held?.output[id] ?? ''
      return { from: after, next: text.length, text: text.slice(after) }
    },
    [`${harness}::background::stop`]: ({ session_id, id }) => {
      const item = world.background
        .get(session_id)
        ?.items.find((row) => row.id === id)
      if (!item) return { stopped: false }
      Object.assign(item, {
        state: 'stopped',
        stopped_by: 'user',
        ended_at_ms: Date.now(),
      })
      engine.fire(`${harness}::background::on-changed`, {
        session_id,
        change: 'state',
        now_ms: Date.now(),
        ...item,
      })
      return { stopped: true }
    },
    [`${harness}::background::on-changed`]: (event) => event,
  })

  const byUpdate = (a: Session, b: Session) =>
    b.meta.updated_at - a.meta.updated_at

  return {
    ...listFunctions(world),
    ...permissionFunctions(world),
    /* ── the engine itself ───────────────────────────────────────── */
    'engine::workers::list': () => ({
      workers: world.workers.map((name) => ({
        id: name,
        name,
        status: 'connected',
        namespace: 'default',
        version: '1.0.0',
        function_count: 4,
        connected_at_ms: world.now,
        active_invocations: 0,
      })),
    }),
    'engine::functions::list': ({ prefix = '' }) => ({
      functions: [
        ...engine.ids(),
        ...world.providers.map((row) => `provider::${row.id}::stream`),
      ]
        .filter((id) => id.startsWith(prefix))
        .map((function_id) => ({ function_id, description: '' })),
    }),
    'compose::list': () => ({
      projects: [
        {
          file: '/Users/acme/iii/worker-compose.yaml',
          containers: world.workers.map((container) => ({
            container,
            state: 'ready',
          })),
        },
      ],
    }),
    'ade::context::list': () => ({ items: [] }),
    'engine::traces::list': () => ({ traces: [], total: 0 }),
    'ade::ui-manifest': () => ({ disabled: false }),
    'ade::workspace::get': () => ({ value: world.workspace }),
    'ade::workspace::set': ({ value }) => {
      const revision = Number(world.workspace.revision ?? 0) + 1
      world.workspace = { ...value, revision }
      engine.fire('ade::workspace::on-changed', { value: world.workspace })
      return { value: world.workspace, revision }
    },
    'ade::onboarding::get': () => ({ status: 'done', auto_open: false }),

    /* ── conversations ───────────────────────────────────────────── */
    'session::list': ({ limit = 200, cursor, roots, side_chats, kinds }) => {
      const rows = [...world.sessions.values()]
        .sort(byUpdate)
        .map(({ meta }) => meta)
        .filter(
          ({ metadata, kind }) =>
            !(roots && metadata?.parent_session_id) &&
            !(side_chats === false && metadata?.side_chat_of) &&
            (!kinds || kinds.includes(kind)),
        )
      const from = Number(cursor ?? 0)
      const next = from + limit
      return {
        sessions: rows.slice(from, next),
        next_cursor: next < rows.length ? String(next) : null,
      }
    },
    'session::get': ({ session_id }) => {
      const found = world.sessions.get(session_id)
      return found ? { meta: found.meta } : null
    },
    'session::ensure': ensure,
    'session::set-meta': ({ session_id, title, description, metadata }) => {
      const found = need(session_id)
      if (title !== undefined) found.meta.title = title
      if (description !== undefined) found.meta.description = description
      if (metadata !== undefined) found.meta.metadata = metadata
      return metaChanged(found)
    },
    'session::patch-meta': ({
      session_id,
      title,
      description,
      set = {},
      unset,
    }) => {
      const found = need(session_id)
      if (title !== undefined) found.meta.title = title
      if (description !== undefined) found.meta.description = description
      return patch(session_id, set, unset)
    },
    'session::set-draft': ({ session_id, draft, attachment_ids }) => {
      const { meta } = need(session_id)
      meta.draft = draft
      if (attachment_ids)
        meta.draft_attachments = attachment_ids.flatMap((id: string) => {
          const found = world.attachments.get(id)
          if (!found) return []
          const { data: _, ...row } = found
          return [row]
        })
      // As the session manager: a draft moves no row and tells no window.
      return { draft: draft ?? null, attachments: meta.draft_attachments ?? [] }
    },
    'session::set-status': ({ session_id, status, reason }) => {
      turns.status(session_id, status, reason)
      return {}
    },
    'session::delete': ({ session_id }) => ({ deleted: remove(session_id) }),
    'session::search': ({ query }) => {
      const wanted = String(query).toLowerCase()
      const results = [...world.sessions.values()]
        .sort(byUpdate)
        .flatMap(({ meta, entries }) => {
          const hit = {
            session_id: meta.session_id,
            title: meta.title,
            updated_at: meta.updated_at,
          }
          const inTitle = meta.title.toLowerCase().indexOf(wanted)
          if (inTitle >= 0)
            return [
              {
                ...hit,
                matched_in: 'title',
                title_ranges: [[inTitle, inTitle + wanted.length]],
              },
            ]
          for (const { entry_id, message } of entries) {
            if (message?.role !== 'user' && message?.role !== 'assistant')
              continue
            for (const block of message.content) {
              if (block.type !== 'text') continue
              const found = block.text.toLowerCase().indexOf(wanted)
              if (found < 0) continue
              const from = Math.max(0, found - 30)
              const text = block.text.slice(from, found + 90)
              const start = found - from
              return [
                {
                  ...hit,
                  matched_in: 'content',
                  title_ranges: [],
                  snippet: {
                    entry_id,
                    role: message.role,
                    text,
                    ranges: [[start, start + wanted.length]],
                  },
                },
              ]
            }
          }
          return []
        })
      return { results }
    },
    'session::append': ({ session_id, entry_id = newId('e_note'), custom }) => {
      turns.add(session_id, { entry_id, custom })
      return { entry_id, parent_id: null, ...stamp() }
    },
    'session::messages': ({ session_id, roles, content }) => {
      const entries = need(session_id).entries.filter(
        ({ message }) => !roles || (message && roles.includes(message.role)),
      )
      return {
        messages: entries.map((entry, i) =>
          content === 'usage'
            ? {
                entry_id: entry.entry_id,
                message: {
                  ...entry.message,
                  content: [],
                  usage: {
                    input: 1_200,
                    output: 640,
                    cache_read: 21_000 + i * 6_000,
                    cache_write: 2_400,
                  },
                },
              }
            : light(entry),
        ),
        next_cursor: null,
      }
    },
    'session::messages-tail': ({
      session_id,
      limit,
      before_entry_id,
      until_entry_id,
    }) => {
      const { entries } = need(session_id)
      const end = before_entry_id
        ? at(entries, before_entry_id, 'session/invalid_cursor')
        : entries.length
      let start = end
      if (until_entry_id)
        start = Math.min(
          end,
          at(entries, until_entry_id, 'session/invalid_cursor'),
        )
      else
        for (let shown = 0; start > 0 && shown < limit; ) {
          start -= 1
          // A result comes with its call, so it is not a row by itself.
          if (entries[start].message?.role !== 'function_result') shown += 1
        }
      const page = entries.slice(start, end)
      return {
        messages: page.map(light),
        has_more: start > 0,
        oldest_entry_id: page[0]?.entry_id ?? null,
      }
    },
    'session::messages-range': ({
      session_id,
      entry_ids,
      from_entry_id,
      to_entry_id,
    }) => {
      const { entries } = need(session_id)
      const code = 'session/entry_not_found'
      const page = entry_ids
        ? entry_ids.map((id: string) => entries[at(entries, id, code)])
        : entries.slice(
            at(entries, from_entry_id, code),
            at(entries, to_entry_id, code) + 1,
          )
      return { messages: page.map(light), next_cursor: null }
    },
    'session::put-attachment': ({ session_id, name, mime, data }) => {
      const attachment = {
        attachment_id: newId('att'),
        session_id,
        name,
        mime,
        size: sizeOf(data),
        sha256: 'demo',
        created_at: Date.now(),
      }
      world.attachments.set(attachment.attachment_id, { ...attachment, data })
      const { attachment_id, size } = attachment
      return {
        attachment,
        block: { type: 'file', attachment_id, name, mime, size },
      }
    },
    'session::get-attachment': ({ attachment_id, include_data }) => {
      const found = world.attachments.get(attachment_id)
      if (!found) return null
      const { data, ...attachment } = found
      return { attachment, data: include_data === false ? null : data }
    },
    'session::delete-attachment': ({ attachment_id }) => ({
      deleted: world.attachments.delete(attachment_id),
    }),

    /* ── turns ───────────────────────────────────────────────────── */
    'harness::send': (input) => {
      const { session_id = newId('chat'), message, session = {} } = input
      const metadata = {
        ...session.metadata,
        ...(input.provider && input.model
          ? { model: `${input.provider}::${input.model}` }
          : {}),
      }
      ensure({ session_id, harness: input.harness, ...session, metadata })
      const content: ContentBlock[] =
        typeof message === 'string'
          ? [{ type: 'text', text: message }]
          : message.content
      const found = need(session_id)
      const said = content.find((block) => block.type === 'text')
      if (!found.meta.title && said?.type === 'text') {
        found.meta.title = said.text.split('\n')[0].slice(0, 48)
        metaChanged(found)
      }
      found.meta.draft = undefined
      found.meta.draft_attachments = undefined
      return turns.send(session_id, content, input.idempotency_key)
    },
    'harness::stop': ({ session_id }) => ({ stopping: turns.stop(session_id) }),
    'harness::retry': ({ session_id }) => ({
      turn_id: turns.start(session_id),
    }),
    'harness::status': ({ session_id }) => {
      const turn = world.turns.get(session_id)
      if (!turn) return null
      const observers = world.observers.get(session_id) ?? []
      const meta = world.sessions.get(session_id)?.meta
      const { total, usable, free, categories, autocompact } =
        snapshot(session_id)
      return {
        session_id,
        ...turn,
        turn_count: 1,
        depth: 0,
        max_turns: 200,
        validation_retries: 0,
        max_validation_retries: 2,
        transient_resumes: 0,
        max_transient_resumes: 3,
        partial_result_available: false,
        observing: observers.length > 0,
        observers,
        context: { total, usable, free, categories, autocompact },
        ...(world.todos.has(session_id)
          ? { todo: world.todos.get(session_id) }
          : {}),
        ...(meta?.harness === 'claude-code'
          ? {
              account: {
                id: meta.metadata?.claude_account ?? world.claude.global,
                source: 'session',
              },
            }
          : {}),
      }
    },
    'harness::unqueue': ({ session_id, entry_id }) => {
      const turn = world.turns.get(session_id)
      const before = turn?.queued.length ?? 0
      if (turn)
        turn.queued = turn.queued.filter((row) => row.entry_id !== entry_id)
      return { removed: (turn?.queued.length ?? 0) < before }
    },
    'harness::move_queued': ({ session_id, entry_id, before_entry_id }) => {
      const queued = world.turns.get(session_id)?.queued ?? []
      const from = queued.findIndex((row) => row.entry_id === entry_id)
      if (from < 0) return { moved: false }
      const [row] = queued.splice(from, 1)
      const to = queued.findIndex((other) => other.entry_id === before_entry_id)
      queued.splice(to < 0 ? queued.length : to, 0, row)
      return { moved: true }
    },
    'harness::edit_queued': ({ session_id, id, queued_id = id, message }) => {
      const row = world.turns
        .get(session_id)
        ?.queued.find((queued) => queued.id === queued_id)
      if (row)
        row.message =
          typeof message === 'string'
            ? { role: 'user', content: [{ type: 'text', text: message }] }
            : message
      return { edited: Boolean(row) }
    },
    'harness::compact': ({ session_id }) => {
      const tokens_before = Number(snapshot(session_id).total)
      world.context.set(session_id, 18_000)
      const entry_id = newId('e_compact')
      turns.add(session_id, {
        entry_id,
        custom: {
          custom_type: 'compaction',
          data: {
            summary: 'The conversation so far, in a few lines.',
            tokens_before,
            trigger: 'command',
            source: 'harness',
            context_before: tokens_before,
            context_after: 18_000,
          },
        },
      })
      return {
        status: 'ok',
        message: 'Compacted',
        tokens_before,
        summary: 'The conversation so far, in a few lines.',
        entry_ids: [entry_id],
      }
    },
    'harness::context-policy': () => ({ allow_prune: true }),
    'harness::system-prompt::get': () => ({
      parts: [{ body: 'You are an agent of the Acme demo.' }],
    }),
    'context::assemble': ({ session_id }) => ({
      token_count: snapshot(session_id).total,
      usable: 190_000,
      model_resolved: true,
    }),
    'harness::switch': ({ session_id, harness, to = harness }) => {
      const found = need(session_id)
      const from = found.meta.harness
      found.meta.harness = to
      turns.add(session_id, {
        entry_id: newId('e_switch'),
        custom: { custom_type: 'harness_switch', data: { from, to } },
      })
      metaChanged(found)
      return { from, to }
    },
    'harness::session-tree': ({ root_session_id }) => ({
      root_session_id,
      sessions: tree(root_session_id).map((session_id) => ({ session_id })),
      complete: true,
    }),
    'harness::delete-session-tree': ({ session_id }) => {
      const deleted = tree(session_id)
      for (const id of deleted) remove(id)
      return {
        operation_id: `del_${session_id}`,
        attempt: 1,
        session_id,
        status: 'completed',
        deleted_session_ids: deleted,
      }
    },
    'harness::delete-session-tree-status': () => null,
    'harness::set-description': ({ session_id, description }) => {
      need(session_id).meta.description = description
      return metaChanged(need(session_id))
    },

    /* ── observers and questions ─────────────────────────────────── */
    'harness::observers::list': ({ session_id }) => ({
      observers: world.observers.get(session_id) ?? [],
    }),
    'harness::observers::waiting': () => ({
      sessions: [...world.observers].flatMap(([session_id, rows]) =>
        rows.length > 0
          ? [
              {
                session_id,
                observers: rows.length,
                labels: rows.map((row) => row.label),
              },
            ]
          : [],
      ),
    }),
    'harness::observers::dispose': ({ observer_id }) => {
      for (const [session_id, rows] of world.observers) {
        const left = rows.filter((row) => row.observer_id !== observer_id)
        if (left.length === rows.length) continue
        world.observers.set(session_id, left)
        engine.fire('harness::on-observers-changed', { session_id, ...stamp() })
      }
      return { disposed: true }
    },
    'harness::ask::list': ({ session_id }) => ({
      entries: world.asks.filter(
        (row) => !session_id || row.session_id === session_id,
      ),
    }),
    'harness::ask::settlements': () => ({ settlements: [] }),
    'harness::ask::settle': (input) => settleAsk(input, input.outcome),
    'harness::ask::dismiss': (input) => settleAsk(input, 'dismissed'),
    'harness::ask::answer': (input) => {
      const entry = settleAsk(input, input.dismissed ? 'dismissed' : 'answered')
      const text = input.dismissed
        ? 'I dismissed your question card. Go on with your best judgement.'
        : (input.answers as Row[])
            .map((row) => {
              const said = row.choice ?? [
                ...((row.choices as string[]) ?? []),
                ...(row.other ? [row.other] : []),
              ]
              return `${row.header}: ${row.skipped ? '(skipped)' : said}`
            })
            .join('\n')
      // A worker's card goes to the worker, never into the chat as a message.
      if (!(entry as Row | undefined)?.deliver_to)
        turns.send(input.session_id, [{ type: 'text', text }])
      return entry
    },

    /* ── permissions ─────────────────────────────────────────────── */
    'approval::list-pending': ({ session_id }) => ({
      pending: world.approvals.filter(
        (row) => !session_id || row.session_id === session_id,
      ),
    }),
    'approval::resolve': ({
      session_id,
      function_call_id,
      decision,
      access_duration,
    }) => {
      const row = world.approvals.find(
        (pending) => pending.function_call_id === function_call_id,
      )
      if (!row) return { resolved: false }
      world.approvals = world.approvals.filter((pending) => pending !== row)
      const root = (row.access_request as Row | undefined)?.requested_root
      if (root && decision === 'allow' && access_duration !== 'once')
        world.grants.set(session_id, [
          ...(world.grants.get(session_id) ?? []),
          String(root),
        ])
      engine.fire('approval::on-pending-resolved', {
        function_call_id,
        function_id: row.function_id,
        session_id,
        turn_id: row.turn_id,
        outcome: decision,
        resolved_at: Date.now(),
      })
      void turns.resume(session_id, decision === 'allow')
      return { resolved: true }
    },
    'approval::get-settings': settings,
    'approval::set-mode': ({ mode }) => {
      world.approvalMode = mode
      return settings()
    },
    'approval::add-always-allow': ({ function_id }) => {
      world.alwaysAllow.push({
        function_id,
        granted_at: Date.now(),
        granted_by: 'user_click',
      })
      return settings()
    },
    'approval::approve-always': ({ function_id }) => {
      world.standing.gate.push({
        function_id,
        granted_at: Date.now(),
        granted_by: 'user_click',
      })
      return settings()
    },
    'approval::remove-always-allow': ({ function_id }) => {
      world.alwaysAllow = world.alwaysAllow.filter(
        (row) => row.function_id !== function_id,
      )
      return settings()
    },
    'approval::clear-settings': () => {
      world.standing.gate = []
      world.alwaysAllow = []
      world.approvalMode = 'manual'
      return {}
    },
    'coder::change-diff': ({ change_id }) => {
      const kept = CHANGES[change_id as string]
      if (!kept) throw new EngineError('NOT_FOUND', 'no such change')
      return kept
    },
    'harness::filesystem::info': () => ({
      default_root: world.folders[0]?.path ?? null,
    }),
    'harness::filesystem::grants': ({ session_id }) => ({
      session_id,
      roots: world.grants.get(session_id) ?? [],
    }),
    'harness::filesystem::revoke': ({ session_id, root, path = root }) => {
      const roots = (world.grants.get(session_id) ?? []).filter(
        (grant) => grant !== path,
      )
      world.grants.set(session_id, roots)
      return { session_id, roots }
    },

    /* ── projects, folders, settings ─────────────────────────────── */
    'harness::projects::list': () => ({
      revision: world.projectsRevision,
      projects: world.projects,
    }),
    'harness::projects::create': ({ bring_existing, ...input }) => {
      const project: Row = {
        folders: [],
        ...input,
        id: newId('prj'),
        created_at_ms: Date.now(),
        updated_at_ms: Date.now(),
      }
      world.projects.push(project)
      projectsChanged(String(project.id), 'created')
      return { project, moved: bring_existing ? bring(project) : 0 }
    },
    'harness::projects::update': ({ id, bring_existing, ...input }) => {
      const project = world.projects.find((row) => row.id === id)
      if (!project) throw new EngineError('not_found', 'No such project')
      Object.assign(project, input, { updated_at_ms: Date.now() })
      projectsChanged(id, 'updated')
      return { project, moved: bring_existing ? bring(project) : 0 }
    },
    'harness::projects::delete': ({ id }) => {
      world.projects = world.projects.filter((row) => row.id !== id)
      let released = 0
      for (const { meta } of world.sessions.values()) {
        if (meta.metadata?.project_id !== id) continue
        patch(meta.session_id, {}, ['project_id'])
        released += 1
      }
      projectsChanged(id, 'deleted')
      return { released }
    },
    'harness::projects::assign': ({ session_ids, project }) => {
      for (const id of session_ids) patch(id, { project_id: project })
      return { updated: session_ids.length }
    },
    'harness::chat-settings::get': () => ({ settings: world.chatSettings }),
    'harness::chat-settings::set': ({ settings: next, ...rest }) => {
      world.chatSettings = { ...world.chatSettings, ...rest, ...next }
      engine.fire('harness::chat-settings::on-changed', {
        settings: world.chatSettings,
      })
      return { settings: world.chatSettings }
    },
    'harness::folders::list': () => ({ folders: world.folders }),
    'harness::folders::upsert': ({ path, name }) => {
      const folder = {
        path,
        name: name ?? String(path).split('/').at(-1),
        last_used_at: Date.now(),
      }
      world.folders = [
        folder,
        ...world.folders.filter((row) => row.path !== path),
      ]
      return { folder }
    },
    'harness::folders::delete': ({ path }) => {
      world.folders = world.folders.filter((row) => row.path !== path)
      return { deleted: true }
    },

    /* ── harnesses, models, accounts ─────────────────────────────── */
    'harness::harnesses::list': () => ({
      default: 'iii',
      harnesses: world.harnesses,
    }),
    'harness::harnesses::models': ({ harness }) =>
      world.harnessModels[harness] ?? {
        providers: world.providers,
        models: world.models,
      },
    'harness::harnesses::commands': () => ({
      commands: [
        { name: 'compact', description: 'Shorten the conversation so far' },
        { name: 'review', description: 'Review the changes in this folder' },
      ],
    }),
    'router::models::list': () => ({ models: world.models }),
    'router::provider::list': () => ({ providers: world.providers }),
    'harness::autocompact::models': () => ({ models: [] }),
    'harness::autocompact::log': () => ({ entries: [] }),
    'tmux::accounts::list': () => world.claude,
    // Its presence says that a chat can run on an account of its own.
    'tmux::accounts::credential': () => ({}),
    'tmux::usage::read': () => ({
      generated_at_ms: Date.now(),
      claude: world.claude,
    }),
    'tmux::accounts::global': ({ id, account = id }) => {
      world.claude.global = account
      accountsChanged()
      return { global: account }
    },
    'tmux::accounts::update': ({ id, ...input }) => {
      Object.assign(accounts().find((row) => row.id === id) ?? {}, input)
      accountsChanged()
      return {}
    },
    'harness::metrics::account-split': () =>
      rawSplits(world.now).filter((row) => row.account !== 'side-project'),
    'codex::harness::options::get': ({ session_id }) => options(session_id),
    'codex::harness::options::set': ({ session_id, option, id, value }) => {
      const view = structuredClone(options(session_id))
      for (const row of view.options as Row[])
        if (row.id === (option ?? id)) row.value = value
      Object.assign(view, { rev: Number(view.rev) + 1, chosen: true })
      world.agentOptions.set(session_id, view)
      engine.fire('codex::harness::options::on-changed', {
        session_id,
        ...view,
      })
      return view
    },
    'codex::harness::options::reset': ({ session_id }) => {
      world.agentOptions.delete(session_id)
      return options(session_id)
    },
    // An event, listed as the engine lists it: the app looks for all four.
    'codex::harness::options::on-changed': () => null,
    ...background('claude-code'),

    /* ── who each subscription is signed in as ───────────────────── */
    'provider::claude-code::auth::status': () => ({
      signed_in: true,
      email: 'me@acme.dev',
      organization: 'Acme',
      plan: 'team',
    }),
    'provider::openai-codex::auth::status': () => ({
      status: 'authenticated',
      account_id: 'acme-codex',
      email: 'me@acme.dev',
      plan: 'plus',
    }),

    /* ── what a conversation gathered ────────────────────────────── */
    'harness::context-items': ({ session_id }) => ({
      session_id,
      message_count: need(session_id).entries.length,
      generated_at_ms: Date.now(),
      pull_requests: [],
      links: [],
      attachments: [],
      images: [],
      truncated: {},
      ...world.contextItems.get(session_id),
      subagents: [...world.sessions.values()].flatMap(({ meta }) =>
        meta.metadata?.parent_session_id === session_id
          ? [
              {
                session_id: meta.session_id,
                title: meta.title,
                status: meta.status,
                display: (meta.metadata?.subagent_display as Row)?.name,
                started_at_ms: meta.created_at,
                ...(meta.status === 'working'
                  ? {}
                  : { ended_at_ms: meta.updated_at }),
                descendants: 0,
              },
            ]
          : [],
      ),
      side_chats: sideOf(session_id).map(({ meta }) => ({
        session_id: meta.session_id,
        title: meta.title,
        message_count: meta.message_count,
        created_at_ms: meta.created_at,
        updated_at_ms: meta.updated_at,
        from_entry_id: (meta.metadata?.side_chat_fork_point as Row)?.entry_id,
        status: meta.status,
        running: meta.status === 'working',
      })),
    }),
    'harness::link': ({ session_id, items }) => {
      const linked = (need(session_id).meta.metadata?.linked_items ??
        []) as Row[]
      const added = (items as Row[]).map(({ url }) => {
        const parts = String(url).split('/')
        const key = parts.at(-1) ?? ''
        const pull = parts.at(-2) === 'pull'
        return {
          id: `${pull ? 'pull_request' : 'issue'}:${url}`,
          kind: pull ? 'pull_request' : 'issue',
          provider: pull ? 'github' : 'linear',
          key,
          label: pull ? `#${key}` : key,
          url,
        }
      })
      return patch(session_id, { linked_items: [...linked, ...added] })
    },
    'harness::unlink': ({ session_id, items }) =>
      patch(session_id, {
        linked_items: (
          (need(session_id).meta.metadata?.linked_items ?? []) as Row[]
        ).filter((row) => !items.includes(row.id)),
      }),
    'harness::side-chat::open': ({ session_id, entry_id, quote }) => {
      const main = need(session_id)
      const id = newId('side')
      const { meta } = ensure({
        session_id: id,
        title: 'Side chat',
        harness: main.meta.harness,
        metadata: {
          ...main.meta.metadata,
          side_chat_of: session_id,
          side_chat_fork_point: {
            entry_id: entry_id ?? main.entries.at(-1)?.entry_id,
            message_count: main.entries.length,
          },
          ...(quote ? { side_chat_quotes: [quote] } : {}),
        },
      })
      return { session_id: id, meta }
    },
    'harness::side-chat::close': ({ session_id }) => ({
      deleted: remove(session_id),
    }),
    'harness::side-chat::keep': ({ session_id }) =>
      patch(session_id, { side_chat_keep: true }),
    'harness::side-chat::summarize': ({ session_id }) => ({
      turn_id: turns.start(session_id),
    }),
    'state::get': ({ scope, key }) =>
      scope === 'harness_context' && world.sessions.get(key)?.entries.length
        ? snapshot(key)
        : (world.state.get(`${scope}/${key}`) ?? null),
    'harness::metrics': ({ session_id }) => {
      const usage = {
        turns: 6,
        function_calls: 14,
        function_call_errors: 1,
        input_tokens: 9_400,
        output_tokens: 11_800,
        cache_read_tokens: 402_000,
        cache_write_tokens: 61_000,
        cost_usd: 1.42,
      }
      return {
        session_id,
        root_session_id: session_id,
        totals: usage,
        by_session: tree(session_id).map((id) => ({
          session_id: id,
          title: need(id).meta.title,
          parent_session_id: need(id).meta.metadata?.parent_session_id ?? null,
          ...usage,
        })),
      }
    },

    /* ── the computer ────────────────────────────────────────────── */
    'shell::exec': ({ command, args = [], cwd }) => {
      if (command === 'git') return ran(git(args, cwd))
      if (command === 'gh') return ran(gh(args))
      return ran('')
    },
    'github::exec': ({ args }) => ran(gh(args)),
    'shell::scm::repository': ({ path }) => ({
      repository: world.branches.has(path)
        ? `acme/${path.split('/').at(-1).replace('acme-', '')}`
        : null,
      host: 'github.com',
    }),
    'shell::workspace::roots': () => ({
      roots: world.folders.map((row) => row.path),
    }),
    'shell::workspace::validate': ({ path }) => ({ path, valid: true }),
    'kanban::ticket::list': () => ({ tickets: world.tickets }),
    'kanban::question::list': () => ({ questions: [] }),
    'kanban::config::info': () => ({ columns: [] }),
    'memory::bank::list': () => ({
      banks: [{ name: 'acme', description: 'What Acme’s chats learned' }],
    }),
    'directory::agents::list': () => ({
      agents: [
        ['reviewer', 'Reviewer', 'Reads a change and says what is wrong'],
        ['writer', 'Release writer', 'Turns merged work into release notes'],
      ].map(([id, name, description]) => ({
        id,
        name,
        description,
        logo: null,
        icon: null,
        model: null,
        skill_count: 2,
        modified_at: '2026-12-01T09:00:00Z',
      })),
    }),
    'directory::skills::list': () => ({ skills: [] }),
    'directory::prompts::list': () => ({ prompts: [] }),
    'directory::kits::list': () => ({ kits: [] }),
  }
}
