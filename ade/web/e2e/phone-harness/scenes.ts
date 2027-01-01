import {
  backgroundItems,
  DEV_OUTPUT,
} from '@/stories/fixtures/background-fixtures'
import { pullRequestLink, ticketLink } from './demo'
import type { FakeEngine } from './engine'
import { CALL_SCENES } from './scenes-calls'
import { LIST_SCENES } from './scenes-list'
import { MESSAGE_SCENES } from './scenes-messages'
import { MODEL_SCENES } from './scenes-models'
import { PERMISSION_SCENES } from './scenes-permissions'
import { PLACE_SCENES, SETUP_SCENES } from './scenes-setup'
import {
  ACME_API,
  keepWorking,
  plain,
  slowTests,
  webhookRetries,
} from './transcripts'
import {
  DAY,
  HOUR,
  MINUTE,
  type Row,
  SECOND,
  session,
  turn,
  type World,
} from './world'

/**
 * A scene: what it opens, and what it changes in the demo's world. The world
 * is made anew on every load, so a patch may write to it freely.
 */
export interface Scene {
  about: string
  /** The list, a blank new chat, or the id of a conversation. */
  open: 'list' | 'new' | (string & {})
  patch?: (world: World) => void
  /** Workers whose own interface loads, beside the harness's. */
  interfaces?: string[]
  /** Runs once the page is up. */
  after?: (engine: FakeEngine) => void
  /** How long `after` takes to show, in ms: a picture waits for it. */
  shows?: number
}

const CHAT = 'webhook-retries'
const WORKING = 'slow-tests'

/** "Webhook retries", held on a call until the person answers. */
function held(
  world: World,
  call: { fn: string; why: string; input: Row; said: string },
  record: Row = {},
) {
  const id = 'call-held'
  const t = webhookRetries(world)
  t.user('Go ahead with staging.')
  t.calls([{ id, fn: call.fn, why: call.why, input: call.input }], call.said)
  const found = world.sessions.get(CHAT)
  if (!found) return
  found.entries = t.entries
  found.meta.status = 'working'
  found.meta.updated_at = world.now - 8 * SECOND
  const { turn_id } = turn(world, CHAT, {
    status: 'awaiting_functions',
    pending_function_calls: [id],
  })
  world.approvals.push({
    function_call_id: id,
    function_id: call.fn,
    session_id: CHAT,
    turn_id,
    arguments_excerpt: call.input,
    assistant_excerpt: call.said,
    pending_at: world.now - 8 * SECOND,
    expires_at: world.now + DAY,
    session_title: found.meta.title,
    status: 'pending',
    kind: 'function',
    ...record,
  })
}

const QUESTIONS = [
  {
    header: 'Cap',
    question: 'How long may one delivery keep trying?',
    multi_select: false,
    options: [
      {
        label: 'One day',
        description: 'What the partners do on their side',
        recommended: true,
      },
      { label: 'One hour', description: 'Fails sooner, easier to follow' },
      { label: 'Three days', description: 'Covers a weekend' },
    ],
  },
  {
    header: 'Tell them',
    question: 'Who should hear about a dead delivery?',
    multi_select: true,
    options: [
      { label: 'The partner, by email' },
      { label: 'Our support channel' },
      { label: 'Nobody, the page is enough' },
    ],
  },
  {
    header: 'Name',
    question: 'What should the page be called?',
    multi_select: false,
    options: [{ label: 'Failed deliveries' }, { label: 'Dead letters' }],
  },
]

export const SCENES: Record<string, Scene> = {
  list: { about: 'The list of conversations', open: 'list' },
  chat: { about: 'A finished conversation with every kind of row', open: CHAT },
  new: { about: 'A blank new chat', open: 'new' },

  working: {
    about: 'A running turn: background work, a sub-agent, an observer',
    open: WORKING,
    patch(world) {
      const { dev, tests, deploy, lint } = backgroundItems(world.now)
      world.background.set(WORKING, {
        items: [dev, tests, deploy, lint].map((item) => ({
          id: item.id,
          kind: item.kind,
          n: item.n,
          tool_call_id: item.toolCallId,
          command: item.command,
          description: item.description,
          state: item.state,
          exit_code: item.exitCode,
          started_at_ms: item.startedAtMs,
          ended_at_ms: item.endedAtMs,
          deadline_ms: item.deadlineMs,
          last_line: item.lastLine,
          bytes: item.bytes,
          event_count: item.eventCount,
        })),
        output: {
          [dev.id]: DEV_OUTPUT,
          [tests.id]: 'Tests: 18 passed, 18 total\n',
          [lint.id]: '✔ 214 files linted\n',
        },
      })
      world.observers.set(WORKING, [
        {
          observer_id: 'obs-ci',
          function_id: 'github::on-checks-finished',
          filters: { 'input.number': { $eq: 482 } },
          target: 'notify',
          label: 'Checks of #482',
          action: 'Read the checks of #482 and report what failed',
          once: true,
          fires: 0,
          created_at: world.now - 3 * MINUTE,
          expires_at: world.now + HOUR,
        },
      ])
      const child = plain('db', world.now - 90 * SECOND).entries.slice(0, 1)
      session(world, 'db-helper', 'Find every use of the db helper', 4_000, {
        status: 'working',
        harness: 'claude-code',
        metadata: {
          parent_session_id: WORKING,
          root_session_id: WORKING,
          function_call_id: 'call-spawn-db',
          depth: 1,
          spawned_by: 'agent',
          model: 'claude-code::claude-haiku-5-5',
          fs_scope: { root: ACME_API },
          subagent_display: { name: 'Searcher', icon: 'search', color: 'blue' },
        },
        entries: child,
      })
      const t = slowTests(world)
      t.calls([
        {
          id: 'call-spawn-db',
          fn: 'harness::spawn',
          why: 'Find every use of the db helper',
          input: {
            task: 'List every test file that imports test/helpers/db.ts.',
            model: 'claude-haiku-5-5',
          },
        },
      ])
      const found = world.sessions.get(WORKING)
      if (found) found.entries = keepWorking(t).entries
      const running = turn(world, WORKING)
      running.children = [
        {
          function_call_id: 'call-spawn-db',
          session_id: 'db-helper',
          turn_id: 'turn-db',
        },
      ]
    },
  },

  queue: {
    about: 'A running turn with three messages waiting',
    open: WORKING,
    patch(world) {
      turn(world, WORKING, {
        queued: [
          'Leave the billing tests alone, they move next week.',
          'And tell me how long the suite takes on CI, not only here.',
          'When you are done, open a draft pull request.',
        ].map((text, i) => ({
          id: `queued-${i + 1}`,
          session_id: WORKING,
          entry_id: `e_queued_${i + 1}`,
          message: { role: 'user', content: [{ type: 'text', text }] },
          channel: 'direct',
          queued_at: world.now - (3 - i) * 20 * SECOND,
        })),
      })
    },
  },

  permission: {
    about: 'A command that waits for the person',
    open: CHAT,
    patch: (world) =>
      held(world, {
        fn: 'shell::exec',
        why: 'Run the migration on staging',
        input: {
          command: 'npm run db:migrate -- --env staging',
          cwd: ACME_API,
        },
        said: 'The migration adds the `dead_letters` table to staging. It takes no locks.',
      }),
  },
  'permission-edit': {
    about: 'An edit that waits for the person',
    open: CHAT,
    patch: (world) =>
      held(world, {
        fn: 'coder::update-file',
        why: 'Edit consumers.ts',
        input: {
          files: [
            {
              path: 'src/queue/consumers.ts',
              ops: [
                {
                  op: 'update_lines',
                  from_line: 31,
                  to_line: 33,
                  content:
                    "  'webhooks.retry': async (job) => {\n    await handleRetry(job)\n    await job.ack()\n  },\n",
                },
              ],
            },
          ],
        },
        said: 'This acknowledges the job after the delivery, not before.',
      }),
  },
  'permission-folder': {
    about: 'A folder outside the conversation’s own',
    open: CHAT,
    patch: (world) =>
      held(
        world,
        {
          fn: 'coder::read-file',
          why: 'Read the staging settings',
          input: { path: '/Users/acme/Projects/infra/staging/queue.yaml' },
          said: 'The worker count is set in the infra folder, which I cannot read yet.',
        },
        {
          kind: 'filesystem_access',
          access_request: {
            requested_root: '/Users/acme/Projects/infra',
            attempted_path: '/Users/acme/Projects/infra/staging/queue.yaml',
            error_code: 'outside_scope',
          },
        },
      ),
  },
  'permission-function': {
    about: 'A function of another worker that waits',
    open: CHAT,
    patch: (world) =>
      held(world, {
        fn: 'mailer::send',
        why: 'Email the partners',
        input: {
          to: 'partners@acme.example',
          subject: 'Webhooks: we now retry for longer',
          template: 'webhook-retries',
          recipients: 48,
        },
        said: 'I can tell the partners once staging is done.',
      }),
  },

  question: {
    about: 'Three questions: one answer, several, one with “Other”',
    open: CHAT,
    patch(world) {
      const found = world.sessions.get(CHAT)
      if (!found) return
      const { turn_id } = turn(world, CHAT, { status: 'completed' })
      const question_id = 'call-question'
      const t = webhookRetries(world)
      t.user('Add a page that lists what gave up.')
      t.calls(
        [
          {
            id: question_id,
            fn: 'harness::ask',
            input: { questions: QUESTIONS },
            details: {
              status: 'awaiting_answer',
              question_id,
              session_id: CHAT,
              turn_id,
              questions: QUESTIONS,
            },
            tookMs: 30,
          },
        ],
        'Three things I cannot decide for you:',
      )
      found.entries = t.entries
      found.meta.updated_at = world.now - 30 * SECOND
      world.asks.push({
        session_id: CHAT,
        question_id,
        turn_id,
        state: 'open',
        questions: QUESTIONS,
        asked_at: world.now - 30 * SECOND,
      })
    },
  },

  plan: {
    about: 'Claude Code in plan mode, its plan and its checklist',
    open: WORKING,
    patch(world) {
      const items = [
        ['Time every test file', 'completed'],
        ['Find what the slow ones share', 'completed'],
        ['Migrate once per file', 'in_progress'],
        ['Wrap each test in a transaction', 'pending'],
        ['Seed 20 orders instead of 400', 'pending'],
        ['Time the suite again, here and on CI', 'pending'],
      ].map(([label, status]) => ({ label, status }))
      const t = slowTests(world)
      t.user('Write me a plan before you change anything.')
      t.agent(
        [
          '## Plan: from eleven minutes to four',
          '',
          '1. **Migrate once per file.** `test/helpers/db.ts` runs the migrations before every test; seven files pay for it 400 times.',
          '2. **Wrap each test in a transaction** and roll it back, so the tests stay apart.',
          '3. **Seed 20 orders**, not 400, in `orders/list.test.ts`.',
          '4. Time the suite again, here and on CI.',
          '',
          '*Risk:* two billing tests commit by themselves. I will keep the old helper for those.',
        ].join('\n'),
      )
      t.user('Good. Do it.')
      t.calls([
        {
          fn: 'harness::todo',
          input: { items },
          details: { ok: true },
          tookMs: 20,
        },
      ])
      const found = world.sessions.get(WORKING)
      if (found) found.entries = keepWorking(t).entries
      world.todos.set(WORKING, {
        items,
        updated_at_ms: world.now - 20 * SECOND,
        finished: [],
      })
      world.agentOptions.set(WORKING, {
        rev: 3,
        chosen: true,
        asks: true,
        auto_allow: false,
        options: [
          {
            id: 'mode',
            name: 'Mode',
            type: 'select',
            permission: true,
            value: 'plan',
            values: [
              { value: 'default', name: 'Ask' },
              { value: 'acceptEdits', name: 'Accept edits' },
              { value: 'plan', name: 'Plan' },
            ],
          },
        ],
      })
    },
  },

  limit: {
    about: 'A Claude Code account that reached its five-hour limit',
    open: WORKING,
    patch(world) {
      const resets_at_ms = world.now + 74 * MINUTE
      const personal = (world.claude.accounts as Row[]).find(
        (row) => row.id === 'personal',
      )
      const usage = personal?.usage as { five_hour: Row } | undefined
      if (usage) usage.five_hour = { used_percent: 100, resets_at_ms }
      const found = world.sessions.get(WORKING)
      if (!found) return
      const t = slowTests(world)
      t.user('Do the billing tests next.')
      t.custom('error', {
        code: 'llm.usage_limit',
        class: 'permanent',
        summary: 'Personal reached its five-hour limit',
        detail: 'You have reached your usage limit.',
        provider: 'claude-code',
        model: 'claude-opus-5-5',
        retryable: false,
        details: { window: 'five_hour', resets_at_ms, account: 'personal' },
      })
      found.entries = t.entries
      found.meta.status = 'error'
      found.meta.status_reason = 'Usage limit reached'
      found.meta.metadata = {
        ...found.meta.metadata,
        claude_account: 'personal',
      }
      turn(world, WORKING, { status: 'completed' })
    },
  },

  side: {
    about: 'A conversation with side chats',
    open: CHAT,
    patch(world) {
      const main = world.sessions.get(CHAT)
      const fork = main?.entries.at(-1)?.entry_id
      ;[
        ['side-jitter', 'Why jitter at all?', 4 * MINUTE, 'done'],
        ['side-table', 'Could the table grow without end?', 9 * MINUTE, 'done'],
        ['side-naming', 'A better name for dead letters', 20_000, 'working'],
      ].forEach(([id, title, ago, status], i) => {
        session(world, String(id), String(title), Number(ago), {
          status: status as 'done' | 'working',
          metadata: {
            ...main?.meta.metadata,
            linked_items: [],
            side_chat_of: CHAT,
            side_chat_from: fork,
            side_chat_fork_point: {
              entry_id: fork,
              message_count: main?.entries.length,
            },
            ...(i === 0
              ? {
                  side_chat_quotes: [
                    {
                      message_id: fork,
                      text: 'The wait between two attempts',
                      agent: 'iii',
                    },
                  ],
                }
              : {}),
          },
          entries: plain(String(id), world.now - Number(ago) - MINUTE, 2)
            .entries,
        })
        if (status === 'working') turn(world, String(id))
      })
    },
  },

  context: {
    about: 'Many pull requests, tickets, changes, images and files',
    open: CHAT,
    patch(world) {
      const found = world.sessions.get(CHAT)
      if (!found) return
      const pulls = [
        [482, 'Retry webhooks with backoff', 'draft'],
        [479, 'Dead letter table', 'open'],
        [471, 'Acknowledge jobs after the work is done', 'merged'],
        [466, 'Log every delivery with its attempt number', 'merged'],
        [458, 'Retry with a fixed delay', 'closed'],
      ] as const
      found.meta.metadata = {
        ...found.meta.metadata,
        linked_items: [
          ...pulls.map(([number, title, state]) =>
            pullRequestLink(number, title, state),
          ),
          ticketLink('API-214', 'Partners miss webhooks after an outage'),
          ticketLink('API-220', 'A page for dead deliveries', 'open', 'Todo'),
          ticketLink('API-198', 'Retry policy per partner', 'closed', 'Done'),
        ],
      }
      const states = {
        draft: 'OPEN',
        open: 'OPEN',
        merged: 'MERGED',
        closed: 'CLOSED',
      }
      world.pullRequests = pulls.map(([number, title, state], i) => ({
        repo: 'acme/api',
        number,
        title,
        state: states[state],
        isDraft: state === 'draft',
        headRefName: i === 0 ? 'feat/retry-policy' : `feat/part-${i}`,
        additions: 108 - i * 17,
        deletions: 12 + i * 3,
        checks:
          i === 1
            ? ['pass', 'fail', 'pass']
            : ['pass', 'pass', 'pass', i === 0 ? 'pending' : 'pass'],
      }))
      world.changes
        .get(ACME_API)
        ?.push(
          [' M', 'src/webhooks/deliver.ts', 12, 9],
          ['A ', 'src/webhooks/dead-letters.ts', 46, 0],
          [' D', 'src/webhooks/fixed-delay.ts', 0, 31],
          [' M', 'docs/webhooks.md', 22, 3],
        )
      const from = found.entries[0]?.entry_id
      world.contextItems.set(CHAT, {
        pull_requests: pulls.map(([number, title, state], i) => ({
          repo: 'acme/api',
          number,
          title,
          state,
          url: `https://github.com/acme/api/pull/${number}`,
          checks: ['pending', 'failing', 'passing', 'passing', 'passing'][i],
          entry_id: from,
          source: i === 0 ? 'created' : 'mentioned',
        })),
        links: [
          ['https://docs.acme.example/webhooks', 'Webhooks guide', 3],
          ['https://status.acme.example/incidents/118', 'Incident 118', 2],
          ['https://en.wikipedia.org/wiki/Exponential_backoff', undefined, 1],
        ].map(([url, title, count]) => ({
          url,
          host: new URL(String(url)).host,
          title,
          count,
          entry_id: from,
        })),
        attachments: [
          ['partner-report.pdf', 'application/pdf', 482_113, 'sent'],
          ['deliveries-december.csv', 'text/csv', 1_904_220, 'sent'],
          ['load-test.json', 'application/json', 18_224, 'received'],
        ].map(([name, mime, size, direction], i) => ({
          attachment_id: `file-${i}`,
          name,
          mime,
          size,
          direction,
          entry_id: from,
        })),
        images: ['att-failures', 'att-diagram', 'att-hero', 'att-status'].map(
          (attachment_id, i) => ({
            attachment_id,
            mime: 'image/png',
            direction: i % 2 === 0 ? 'sent' : 'received',
            entry_id: from,
            block_index: 0,
          }),
        ),
      })
    },
  },

  blocked: {
    about:
      'A worktree that could not land; tickets, observers, a finished list',
    open: CHAT,
    patch(world) {
      const found = world.sessions.get(CHAT)
      if (!found) return
      world.workers.push('worktree')
      const t = webhookRetries(world)
      const ticket = (
        key: string,
        title: string,
        status: string,
        priority?: string,
      ) => ({
        id: `ticket-${key}`,
        key,
        title,
        status,
        priority,
        created_at: world.now - DAY,
        updated_at: world.now - HOUR,
      })
      world.tickets = [
        ticket('KAN-12', 'Retry policy per hook', 'in_progress', 'high'),
        ticket('KAN-9', 'Dead receivers flood the queue', 'review', 'urgent'),
      ]
      t.user('Track it on the board, next to KAN-9.')
      t.calls([
        {
          fn: 'kanban::ticket::move',
          input: { id: 'KAN-12', status: 'in_progress' },
          details: world.tickets[0],
        },
      ])
      t.agent('KAN-12 is in progress now.')
      found.entries = t.entries
      world.observers.set(CHAT, [
        {
          observer_id: 'obs-failed',
          function_id: 'webhooks::on-failed',
          filters: {},
          target: 'harness::react',
          label: 'Failed deliveries',
          action: 'message',
          once: false,
          fires: 3,
          created_at: world.now - HOUR,
        },
      ])
      turn(world, CHAT, { status: 'completed' })
      world.todos.set(CHAT, {
        items: [],
        finished: [
          {
            items: [
              'Read the limits from the hook',
              'Spread the waits with jitter',
              'Fill old hooks in the migration',
            ].map((label) => ({ label, status: 'completed' })),
            finished_at_ms: world.now - 12 * MINUTE,
          },
        ],
      })
    },
    after: (engine) =>
      engine.register({
        'worktree::validate': () => ({
          valid: true,
          managed: true,
          worktree_id: 'wt_retry',
        }),
        'worktree::get': () => ({
          worktree_id: 'wt_retry',
          repo_path: '/Users/acme/Projects/acme-api-main',
          path: ACME_API,
          branch: 'feat/retry-policy',
          lifecycle: 'land-blocked',
        }),
      }),
  },

  long: {
    about: '200 messages',
    open: CHAT,
    patch(world) {
      const found = world.sessions.get(CHAT)
      if (!found) return
      found.entries = plain('long', world.now - 90 * MINUTE, 100).entries
      found.meta.message_count = found.entries.length
    },
  },

  empty: {
    about: 'No conversations and no projects yet',
    open: 'list',
    patch(world) {
      world.sessions.clear()
      world.turns.clear()
      world.projects = []
      world.folders = []
    },
  },

  offline: {
    about: 'The connection to the engine is lost a second after it opens',
    open: CHAT,
    after: (engine) =>
      void setTimeout(() => engine.setState('reconnecting'), 1_200),
    shows: 2_500,
  },

  nomodel: {
    about: 'No provider has a key, so there is no model to pick',
    open: 'new',
    patch(world) {
      world.sessions.clear()
      world.turns.clear()
      world.models = []
      world.providers = world.providers.map((row) => ({
        ...row,
        configured: false,
        credential_source: 'none',
        credential_env_var: `${String(row.id).toUpperCase()}_API_KEY`,
      }))
    },
  },

  noharness: {
    about: 'The harness worker is not running',
    open: 'new',
    patch(world) {
      world.workers = world.workers.filter((name) => name !== 'harness')
    },
  },

  ...LIST_SCENES,
  ...MESSAGE_SCENES,
  ...CALL_SCENES,
  ...MODEL_SCENES,
  ...PERMISSION_SCENES,
  ...SETUP_SCENES,
  ...PLACE_SCENES,
}
