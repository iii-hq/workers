import type { Handler } from './engine'
import type { Scene } from './scenes'
import { ACME_API, slowTests } from './transcripts'
import { HOUR, type Row, SECOND, turn, type World } from './world'

/** What an agent stops for, one at a time and several at once, and what its
 *  requests look like once they are over. */

const CHAT = 'slow-tests'

interface Ask {
  id: string
  header: string
  question: string
  options: Row[]
  entry?: Row
  input?: Row
}

const LABELS = {
  once: 'Allow once',
  session: 'Allow for this conversation',
  project: 'Always allow in this project',
  deny: 'Deny',
}

/** A harness's permission card, as `harness::ask::open` keeps it. */
function permission(
  id: string,
  request: {
    kind: string
    kind_label: string
    tool: string
    plain: string
    details: Row
    marks?: Row[]
    rule?: { text: string; plain: string }
    subagent?: string
  },
  entry: Row = {},
): Ask {
  const { marks = [], rule, subagent, ...rest } = request
  const choices: Row[] = [
    { label: LABELS.once, kind: 'allow_once' },
    ...(rule
      ? [
          {
            label: LABELS.session,
            kind: 'allow_always',
            scope: 'session',
            rule,
          },
          {
            label: LABELS.project,
            kind: 'allow_always',
            scope: 'project',
            rule,
          },
        ]
      : []),
    { label: LABELS.deny, kind: 'deny' },
  ]
  return {
    id,
    header: 'Permission',
    question: `May Claude Code ${request.plain.charAt(0).toLowerCase()}${request.plain.slice(1)}?`,
    options: choices.map(({ label }) => ({ label })),
    entry: {
      about: { class: 'security' },
      deliver_to: 'claude-code',
      permission: {
        ...rest,
        risk: { marks },
        choices,
        ...(subagent ? { subagent: { name: subagent } } : {}),
      },
      ...entry,
    },
  }
}

/** The open conversation stops on these, the first asked first. */
function asks(world: World, list: Ask[], working = true) {
  const found = world.sessions.get(CHAT)
  if (!found) return
  const t = slowTests(world)
  const { turn_id } = turn(world, CHAT, {
    status: working ? 'running' : 'completed',
  })
  list.forEach((ask, index) => {
    const question = {
      header: ask.header,
      question: ask.question,
      options: ask.options,
    }
    const questions = (ask.entry?.questions as Row[] | undefined) ?? [question]
    t.calls([
      {
        id: ask.id,
        fn: 'harness::ask',
        input: { questions },
        details: {
          status: 'awaiting_answer',
          question_id: ask.id,
          session_id: CHAT,
          turn_id,
          questions,
        },
        tookMs: 30,
      },
    ])
    world.asks.push({
      session_id: CHAT,
      question_id: ask.id,
      turn_id,
      state: 'open',
      asked_at: world.now - (list.length - index) * 10 * SECOND,
      questions,
      ...ask.entry,
    })
  })
  found.entries = t.entries
  found.meta.status = working ? 'working' : 'done'
}

const NPM_TEST = permission('ask-test', {
  kind: 'shell',
  kind_label: 'Bash command',
  tool: 'Bash',
  plain: 'Run npm test in acme-api',
  details: {
    command: 'npm test -- --reporter=json',
    cwd: ACME_API,
    lines_total: 1,
    description: 'Time every test',
  },
  rule: { text: 'Bash(npm test:*)', plain: 'npm test, with any arguments' },
  marks: [{ mark: 'runs', tone: 'info', text: 'Runs a command in acme-api.' }],
})

const LONG = [
  'set -euo pipefail',
  'cd ~/Projects/acme-api',
  'rm -rf node_modules/.cache coverage',
  'docker compose restart postgres',
  'npm ci',
  'for i in 1 2 3; do',
  '  npx vitest run \\',
  '    --reporter=json \\',
  '    --outputFile=/tmp/slow-$i.json',
  'done',
  'node scripts/slowest.mjs \\',
  '  /tmp/slow-*.json \\',
  '  > reports/slow-tests.md',
  'git add reports/slow-tests.md',
].join('\n')

const SCRIPT = permission('ask-script', {
  kind: 'shell',
  kind_label: 'Bash command',
  tool: 'Bash',
  plain: 'Run 14 lines in acme-api',
  details: { command: LONG, cwd: ACME_API, lines_total: 14 },
  marks: [
    {
      mark: 'deletes',
      tone: 'danger',
      text: 'Deletes or overwrites: rm -rf node_modules/.cache coverage',
    },
    {
      mark: 'outside',
      tone: 'caution',
      text: 'Outside this conversation’s folder: it writes to /tmp.',
    },
  ],
})

const EDIT = permission('ask-edit', {
  kind: 'edit',
  kind_label: 'Edit file',
  tool: 'Edit',
  plain: 'Edit hooks.ts',
  details: {
    path: `${ACME_API}/src/webhooks/hooks.ts`,
    rel: 'src/webhooks/hooks.ts',
    added: 7,
    removed: 1,
    hunks: [
      {
        old_start: 8,
        new_start: 8,
        lines: [
          ' export interface Hook {',
          '   url: string',
          '   secret: string',
          '-  retries?: number',
          '+  retryPolicy?: RetryPolicy',
          ' }',
          '+',
          '+export interface RetryPolicy {',
          '+  maxAttempts: number',
          '+  baseMs: number',
          '+  capMs: number',
          '+}',
        ],
      },
    ],
  },
  rule: { text: 'Edit(src/webhooks/**)', plain: 'edits in src/webhooks' },
})

const FETCH = permission('ask-fetch', {
  kind: 'fetch',
  kind_label: 'Web',
  tool: 'WebFetch',
  plain: 'Fetch docs.example.com/retries',
  details: {
    url: 'https://docs.example.com/retries',
    host: 'docs.example.com',
    path: '/retries',
    prompt: 'How many times do they try again, and how long do they wait?',
  },
  rule: {
    text: 'WebFetch(domain:docs.example.com)',
    plain: 'docs.example.com',
  },
  marks: [
    {
      mark: 'internet',
      tone: 'info',
      text: 'Reaches docs.example.com on the internet.',
    },
  ],
  subagent: 'Docs reader',
})

const MESSAGE: Ask = {
  id: 'ask-message',
  header: 'Held message',
  question: 'Deliver this message to the agent?',
  options: [
    { label: 'Deliver' },
    {
      label: 'Always deliver from this chat',
      description: 'Until this conversation ends',
    },
    { label: 'Decline' },
  ],
  entry: {
    about: { class: 'security' },
    held_message: {
      sender: { name: 'Release bot' },
      body: 'The staging deploy of acme-api failed at 14:02. Please stop the test run and look at the migration first.',
      complete: true,
      reason_text: 'It comes from a conversation in another folder.',
      choices: [
        { label: 'Deliver', kind: 'deliver' },
        { label: 'Always deliver from this chat', kind: 'deliver_always' },
        { label: 'Decline', kind: 'decline' },
      ],
    },
  },
}

const TRUST: Ask = {
  id: 'ask-trust',
  header: 'Trust',
  question: 'Do you trust the files in this folder?',
  options: [{ label: 'Trust this folder' }, { label: 'Do not trust it' }],
  entry: {
    about: { class: 'security' },
    trust: {
      path: ACME_API,
      display: '~/Projects/acme-api',
      found: [
        { file: '.claude/settings.json', what: '2 hooks that run commands' },
        { file: '.mcp.json', what: '1 server' },
      ],
      risk: {
        marks: [
          {
            mark: 'hooks',
            tone: 'caution',
            text: 'Its hooks run commands on this computer without asking.',
          },
        ],
      },
    },
    questions: [
      {
        header: 'Trust',
        question: 'Do you trust the files in this folder?',
        free_text: false,
        options: [{ label: 'Trust this folder' }, { label: 'Do not trust it' }],
      },
    ],
  },
}

const ONE: Ask = {
  id: 'ask-one',
  header: 'Out of attempts',
  question: 'When a hook runs out of attempts, what happens to the event?',
  options: [
    {
      label: 'Keep it in a queue',
      description: 'Someone can send it again later.',
    },
    { label: 'Drop it', description: 'Only the log remembers it.' },
    { label: 'Turn the hook off', description: 'And tell its owner by email.' },
  ],
}

const over = (ask: Ask, id: string, entry: Row): Ask => ({
  ...ask,
  id,
  entry: { ...ask.entry, ...entry },
})

const PERMISSION = 'Permission'

const SETTLED: Ask[] = [
  over(EDIT, 'done-once', {
    state: 'answered',
    answers: [{ header: PERMISSION, choice: LABELS.once }],
  }),
  over(NPM_TEST, 'done-always', {
    state: 'answered',
    answers: [{ header: PERMISSION, choice: LABELS.session }],
  }),
  over(SCRIPT, 'done-denied', {
    state: 'answered',
    answers: [
      {
        header: PERMISSION,
        other: 'Run only retry.test.ts. The whole suite takes six minutes.',
      },
    ],
  }),
  over(ONE, 'done-answered', {
    state: 'answered',
    answers: [{ header: ONE.header, choice: 'Keep it in a queue' }],
  }),
  over(ONE, 'done-left', { state: 'dismissed', outcome: 'dismissed' }),
  over(FETCH, 'done-terminal', {
    state: 'withdrawn',
    withdraw: { reason: 'answered_in_terminal', detail: 'allowed' },
  }),
  over(MESSAGE, 'done-expired', {
    state: 'withdrawn',
    withdraw: { reason: 'expired' },
  }),
  over(NPM_TEST, 'done-relay', {
    state: 'answered',
    answers: [{ header: PERMISSION, choice: LABELS.once }],
    relay: { state: 'failed', detail: 'Claude Code closed the prompt.' },
  }),
]

const scene = (about: string, list: Ask[], working = true): Scene => ({
  about,
  open: CHAT,
  patch: (world) => asks(world, list, working),
})

export const PERMISSION_SCENES: Record<string, Scene> = {
  'needs-command': scene('Claude Code asks to run a command', [NPM_TEST]),
  'needs-script': scene('Claude Code asks to run fourteen lines', [SCRIPT]),
  'needs-edit': scene('Claude Code asks to edit a file', [EDIT]),
  'needs-many': scene('Three requests at once, one of a sub-agent', [
    EDIT,
    FETCH,
    NPM_TEST,
  ]),
  'needs-message': scene('A message from another chat waits to be let in', [
    MESSAGE,
  ]),
  'needs-trust': scene('Claude Code asks whether to trust a folder', [TRUST]),
  'needs-answer': scene('One question with three options', [ONE], false),
  'needs-done': scene('How requests look once they are over', SETTLED, false),
  'needs-side': {
    about: 'A side chat about a decision, once its request is gone',
    open: CHAT,
    patch(world) {
      const chat = world.sessions.get('hero-sizes')
      if (chat)
        chat.meta.metadata = {
          ...(chat.meta.metadata as Row),
          side_chat_question: 'slow-tests/ask-test',
        }
      const [tab] = world.workspace.tabs as Row[]
      Object.assign(tab, { columns: 2, screens: ['chat', 'chat:hero-sizes'] })
    },
  },
  'needs-grants': {
    about: 'Everything an “always” already lets through',
    open: CHAT,
    patch(world) {
      const granted = (function_id: string) => ({
        function_id,
        granted_at: world.now - HOUR,
        granted_by: 'user_click',
      })
      asks(world, [], false)
      world.alwaysAllow = ['coder::read-file', 'coder::search'].map(granted)
      world.standing = {
        gate: [granted('shell::exec'), granted('browser::pages::open')],
        limits: ['web::fetch'],
        claude: [
          {
            where: 'session',
            title: 'This conversation',
            subtitle:
              "Which tests are slow · in Claude Code's memory until it ends",
            removable: true,
            rules: [
              {
                id: 's_1',
                text: 'Bash(npm test:*)',
                plain: 'npm test, with any arguments',
                behavior: 'allow',
                state: 'active',
              },
            ],
          },
          {
            where: 'local',
            title: 'This project · this machine',
            subtitle: 'acme-api · .claude/settings.local.json',
            removable: true,
            rules: [
              {
                id: 'p_1',
                text: 'WebFetch(domain:docs.example.com)',
                plain: 'Any page of docs.example.com',
                behavior: 'allow',
                state: 'active',
              },
            ],
          },
          {
            where: 'global',
            title: 'All projects · global',
            subtitle: '~/.claude/settings.json on this machine',
            removable: false,
            rules: [
              {
                id: 'g_1',
                text: 'Bash(git status)',
                plain: 'git status',
                behavior: 'allow',
                state: 'active',
              },
            ],
          },
        ],
      }
    },
  },
}

/** The stores of what runs without asking, beside the approval gate's. */
export function permissionFunctions(world: World): Record<string, Handler> {
  return {
    'harness::limits::get': () => ({ always: world.standing.limits }),
    'harness::limits::forget': () => {
      world.standing.limits = []
      return {}
    },
    'claude-code::permissions::list': () => ({ groups: world.standing.claude }),
    'claude-code::permissions::remove': ({ id }) => {
      for (const group of world.standing.claude)
        group.rules = (group.rules as Row[]).filter((rule) => rule.id !== id)
      return { removed: true, state: 'removed' }
    },
  }
}
