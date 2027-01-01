import { EngineError, type Handler } from './engine'
import type { Scene } from './scenes'
import { ACME_API, ACME_WEB } from './transcripts'
import {
  HOUR,
  MINUTE,
  type Row,
  SECOND,
  session,
  turn,
  type World,
} from './world'

/** The chat list: every state a row can be in, importing and terminals. */

const GIT: Record<string, string> = {
  [ACME_API]: 'feat/retry-policy',
  [ACME_WEB]: 'main',
}

/** What the harness writes on a chat at each turn: the branch it ran on. */
function withBranches(world: World) {
  for (const { meta } of world.sessions.values()) {
    const folder = (meta.metadata?.fs_scope as Row | undefined)?.root
    const branch = GIT[String(folder)]
    if (branch) meta.metadata = { ...meta.metadata, git: { folder, branch } }
  }
}

const HISTORY: Row[] = [
  ['Fix the login redirect', ACME_WEB, 2 * MINUTE, 24, 9],
  ['Add retries to the export job', ACME_API, 6 * MINUTE, 112, 31],
  ['Why is the build slow?', ACME_WEB, 11 * MINUTE, 8, 2],
  [
    'Rename customer_notification_preferences to contact_preferences everywhere',
    ACME_API,
    26 * HOUR,
    1204,
    480,
  ],
  ['Release notes draft', ACME_API, 74 * HOUR, 16, 0],
  ['Port the parser to Rust', ACME_API, 15 * 24 * HOUR, 340, 96],
].map(([title, cwd, ago, message_count, command_count], i) => ({
  id: `history-${i + 1}`,
  title,
  cwd,
  launch_cwd: cwd,
  updated_at: Date.now() - Number(ago),
  created_at: Date.now() - Number(ago) - HOUR,
  message_count,
  command_count,
}))

const said = (id: string, role: string, text: string, more: Row = {}) => ({
  id,
  role,
  text,
  ...more,
})

/** Importing, and the sessions open in terminals (`world.terminals`). */
export function listFunctions(world: World): Record<string, Handler> {
  const store = world.state
  const at = ({ scope, key }: Row) => `${scope}/${key}`
  const terminals = (ask = true) => ({ ask, sessions: world.terminals })
  const importOne = ({ source, id }: Row) => {
    const row = HISTORY.find((one) => one.id === id)
    if (!row) throw new EngineError('ade/not_found', `No history ${id}`)
    if (id === 'history-3')
      throw new EngineError(
        'ade/cannot_continue',
        'Claude Code cannot continue this session. Turn off Continue to import a copy.',
      )
    const session_id = `imported-${id}`
    session(world, session_id, String(row.title), 0, {
      harness: String(source),
      metadata: { fs_scope: { root: row.cwd } },
    })
    return {
      session_id,
      total_messages: row.message_count,
      imported_commands: row.command_count,
    }
  }
  return {
    'state::compare-and-set': ({ value, expected, ...where }) => {
      const current = store.get(at(where))
      if (JSON.stringify(current) !== JSON.stringify(expected ?? undefined))
        return { swapped: false, current }
      store.set(at(where), value)
      return { swapped: true }
    },
    'ade::conversations::discover': ({ source, query }) => ({
      source,
      directory: source === 'codex' ? '/home/dev/.codex' : '/home/dev/.claude',
      skipped: 4,
      warnings: [],
      available: true,
      conversations: HISTORY.filter((row) =>
        String(row.title)
          .toLowerCase()
          .includes(String(query ?? '').toLowerCase()),
      ).map((row) => ({ ...row, source })),
      next_cursor: null,
    }),
    'ade::conversations::preview': ({ source, id }) => ({
      conversation: {
        ...HISTORY.find((row) => row.id === id),
        source,
      },
      messages: [
        said(
          'm1',
          'user',
          'After signing in I land on the home page, not on the page I came from.',
        ),
        said('m2', 'assistant', '', {
          calls: [
            {
              id: 'c1',
              function_id: 'Read',
              arguments: { file_path: 'src/session.ts' },
            },
            {
              id: 'c2',
              function_id: 'Bash',
              arguments: { command: 'npm test -- login' },
            },
          ],
        }),
        said('m3', 'function_result', 'ok', {
          call_id: 'c1',
          function_id: 'Read',
        }),
        said('m4', 'function_result', 'ok', {
          call_id: 'c2',
          function_id: 'Bash',
        }),
        said(
          'm5',
          'assistant',
          'The redirect was dropped when the session cookie was refreshed. It now travels in the sign-in state, so you go back to the page you came from.',
        ),
      ],
      truncated: true,
      warnings: [],
    }),
    'ade::conversations::import': importOne,
    'claude-code::harness::adopt': importOne,
    'claude-code::terminals::list': () => terminals(),
    'claude-code::terminals::set': ({ ask, dismiss }) => {
      const gone = Array.isArray(dismiss) ? dismiss.map(String) : []
      world.terminals = world.terminals.filter(
        (row) => !gone.includes(String(row.agent_session_id)),
      )
      return terminals(ask !== false)
    },
  }
}

export const LIST_SCENES: Record<string, Scene> = {
  'list-states': {
    about: 'The list with a chat in every state',
    open: 'list',
    patch(world) {
      withBranches(world)
      const chat = world.sessions.get('webhook-retries')
      if (chat) {
        chat.meta.status = 'working'
        chat.meta.updated_at = world.now - 8 * SECOND
      }
      const { turn_id } = turn(world, 'webhook-retries', {
        status: 'awaiting_functions',
        pending_function_calls: ['call-list'],
      })
      world.approvals.push({
        function_call_id: 'call-list',
        function_id: 'shell::exec',
        session_id: 'webhook-retries',
        turn_id,
        arguments_excerpt: { command: 'npm test', cwd: ACME_API },
        pending_at: world.now - 8 * SECOND,
        expires_at: world.now + HOUR,
        session_title: 'Webhook retries',
        status: 'pending',
        kind: 'function',
      })
      const child = world.sessions.get('load-test')
      if (child) {
        child.meta.status = 'working'
        child.meta.updated_at = world.now - 12 * SECOND
      }
      session(world, 'name-it', 'Name the page for dead deliveries', MINUTE, {
        status: 'working',
        metadata: { fs_scope: { root: ACME_API }, project_id: 'prj_acme_api' },
      })
      world.asks.push({
        session_id: 'name-it',
        question_id: 'ask-list',
        state: 'open',
        questions: [
          {
            header: 'Name',
            question: 'What should the page be called?',
            multi_select: false,
            options: [
              { label: 'Failed deliveries' },
              { label: 'Dead letters' },
            ],
          },
        ],
        asked_at: world.now - MINUTE,
      })
      session(world, 'stopped', 'Tidy the webhook docs', 2 * MINUTE, {
        status: 'done',
        status_reason: 'stopped',
        metadata: { fs_scope: { root: ACME_API } },
      })
      session(world, 'nightly', 'Nightly dependency check', 5 * HOUR, {
        status: 'error',
        status_reason: 'Anthropic answered 529, overloaded',
        kind: 'automation',
      })
      session(world, 'smoke', 'Checkout smoke run', 26 * HOUR, {
        status: 'done',
        kind: 'e2e',
      })
    },
  },

  'list-loading': {
    about: 'The first page of chats does not come',
    open: 'list',
    after: (engine) =>
      engine.register({ 'session::list': () => new Promise(() => undefined) }),
  },

  'list-error': {
    about: 'The chats could not be read',
    open: 'list',
    after: (engine) =>
      engine.register({
        'session::list': () => {
          throw new EngineError('state/timeout', 'session::list timed out')
        },
      }),
  },

  'list-terminals': {
    about: 'Three Claude Code sessions are open in terminals',
    open: 'list',
    patch(world) {
      world.terminals = HISTORY.slice(0, 3).map((row) => ({
        agent_session_id: `terminal-${row.id}`,
        title: row.title,
        cwd: row.cwd,
        started_at_ms: row.updated_at,
      }))
    },
  },
}
