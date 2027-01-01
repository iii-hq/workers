import { rawUsage } from '@/stories/fixtures/claude-accounts-fixtures'
import { failuresChart, heroPage, retryDiagram, sizeOf } from './pictures'
import {
  ACME_API,
  ACME_WEB,
  checkoutCopy,
  flakyE2e,
  heroSizes,
  keepWorking,
  loadTest,
  plain,
  SPAWN_CALL,
  slowTests,
  webhookRetries,
} from './transcripts'
import {
  type Attachment,
  DAY,
  HOUR,
  MINUTE,
  type Row,
  session,
  turn,
  type World,
} from './world'

/** The demo every scene starts from: Acme's two projects and their chats. */

const EFFORTS = ['low', 'medium', 'high', 'xhigh'].map((effort) => ({
  effort,
  description: '',
}))

const model = (
  provider: string,
  id: string,
  display_name: string,
  context_window = 200_000,
  extra: Row = {},
): Row => ({
  provider,
  id,
  display_name,
  context_window,
  supports_thinking: true,
  supports_vision: true,
  supports_thinking_off: true,
  reasoning_efforts: EFFORTS,
  ...extra,
})

const provider = (id: string, display_name: string, extra: Row = {}): Row => ({
  id,
  display_name,
  supports_model_listing: true,
  configured: true,
  available: true,
  credential_source: 'secret',
  ...extra,
})

const plainModel = { supports_thinking: false, reasoning_efforts: [] }

const MODELS = [
  model('anthropic', 'claude-opus-5-5', 'Opus 5.5', 200_000, {
    speeds: [{ speed: 'fast', description: 'Faster answers, higher price' }],
  }),
  model('anthropic', 'claude-fable-5-2', 'Fable 5.2', 1_000_000),
  model('anthropic', 'claude-sonnet-5-6', 'Sonnet 5.6', 1_000_000),
  model('anthropic', 'claude-haiku-5-5', 'Haiku 5.5'),
  model('openai', 'gpt-5.5', 'GPT-5.5', 400_000),
  model('openai', 'gpt-5.5-mini', 'GPT-5.5 mini', 400_000),
  model('google', 'gemini-3.5-pro', 'Gemini 3.5 Pro', 1_000_000),
  model('google', 'gemini-3.5-flash', 'Gemini 3.5 Flash', 1_000_000),
  model('xai', 'grok-5', 'Grok 5', 256_000),
  model('openrouter', 'z-ai/glm-5', 'GLM 5', 200_000, plainModel),
  model('openrouter', 'moonshotai/kimi-k3', 'Kimi K3', 256_000, plainModel),
  model(
    'openrouter',
    'deepseek/deepseek-v4',
    'DeepSeek V4',
    128_000,
    plainModel,
  ),
]

const PROVIDERS = [
  provider('anthropic', 'Anthropic', { default_model: 'claude-opus-5-5' }),
  provider('openai', 'OpenAI'),
  provider('google', 'Google'),
  provider('xai', 'xAI'),
  provider('openrouter', 'OpenRouter'),
]

const all = {
  model: true,
  effort: true,
  profiles: true,
  attachments: true,
  compact: true,
  stop: true,
}
const agent = {
  ...all,
  profiles: false,
  switch_from: true,
  switch_to: true,
  background: true,
}

const HARNESSES: Row[] = [
  {
    id: 'iii',
    name: 'iii',
    description: 'Built in: any model, your functions and agents',
    worker: 'harness',
    state: 'ready',
    capabilities: all,
  },
  {
    id: 'claude-code',
    name: 'Claude Code',
    description: 'Anthropic’s coding agent, with your plan',
    worker: 'provider-claude-code',
    state: 'ready',
    mark: 'claude-code',
    capabilities: agent,
  },
  {
    id: 'codex',
    name: 'Codex',
    description: 'OpenAI’s coding agent',
    worker: 'acp-client',
    state: 'ready',
    mark: 'codex',
    capabilities: { ...agent, background: false },
  },
  {
    id: 'antigravity',
    name: 'Antigravity',
    description: 'Google’s coding agent',
    worker: 'acp-client',
    state: 'install',
    detail: 'Not installed on this computer',
    mark: 'antigravity',
    capabilities: { ...agent, background: false },
  },
]

const PLAIN_TITLES = [
  'Rename the billing helpers',
  'Why is the cache cold after a deploy',
  'Empty cart test',
  'Move invoices to the new queue',
  'Dark mode for the order page',
  'Rate limit per API key',
  'Translate the refund email',
  'Postgres 18 upgrade notes',
  'Footer links on small screens',
  'Is the sitemap still generated',
  'Two columns in the product grid',
  'CSV export drops the last row, and only for accounts with more than one currency',
  'Search ignores accents',
  'Sign in with a passkey',
  'Delete unused feature flags',
  'Order of the migration files',
  'Alt text for product photos',
  'Timezone in the daily report',
  'Retry budget for the mail provider',
  'Image upload stops at 99 %',
  'Keyboard order in the date picker',
  'Logs without personal data',
  'Smaller Docker image',
  'Weekly numbers for support',
  'Price rounding in yen',
]

function attachment(
  world: World,
  id: string,
  session_id: string,
  name: string,
  data: string,
  mime = 'image/png',
  size = sizeOf(data),
): Attachment {
  const made = {
    attachment_id: id,
    session_id,
    name,
    mime,
    size,
    sha256: id,
    created_at: world.now - 50 * MINUTE,
    data,
  }
  world.attachments.set(id, made)
  return made
}

export function demoWorld(): World {
  const now = Date.now()
  const world: World = {
    now,
    sessions: new Map(),
    turns: new Map(),
    todos: new Map(),
    context: new Map(),
    projects: [
      {
        id: 'prj_acme_api',
        name: 'Acme API',
        color: 'blue',
        folders: [ACME_API],
        created_at_ms: now - 60 * DAY,
        updated_at_ms: now - DAY,
      },
      {
        id: 'prj_acme_web',
        name: 'Acme Web',
        color: 'purple',
        folders: [ACME_WEB],
        created_at_ms: now - 50 * DAY,
        updated_at_ms: now - 2 * DAY,
      },
    ],
    projectsRevision: 1,
    folders: [
      { path: ACME_API, name: 'acme-api', last_used_at: now - HOUR },
      { path: ACME_WEB, name: 'acme-web', last_used_at: now - 3 * HOUR },
      {
        path: '/Users/acme/Projects/infra',
        name: 'infra',
        last_used_at: now - 4 * DAY,
      },
    ],
    harnesses: HARNESSES,
    providers: PROVIDERS,
    models: MODELS,
    harnessModels: {
      'claude-code': {
        providers: [
          provider('claude-code', 'Claude Code', {
            default_model: 'claude-opus-5-5',
          }),
        ],
        models: MODELS.slice(0, 4).map((row) => ({
          ...row,
          provider: 'claude-code',
        })),
      },
      codex: {
        providers: [
          provider('openai-codex', 'Codex', { default_model: 'gpt-5.5-codex' }),
        ],
        models: [
          model('openai-codex', 'gpt-5.5-codex', 'GPT-5.5 Codex', 400_000),
          model('openai-codex', 'gpt-5.5', 'GPT-5.5', 400_000),
        ],
      },
    },
    workers: [
      'ade',
      'acp-client',
      'approval-gate',
      'coder',
      'configuration',
      'github',
      'harness',
      // The shell's functions: folders and git (`shell::*`).
      'ide',
      'iii-directory',
      'kanban',
      'llm-router',
      'memory',
      'provider-claude-code',
      'provider-openai-codex',
      'session-manager',
      'shell',
      'state',
      'tmux',
      'worktree',
    ],
    claude: {},
    approvals: [],
    asks: [],
    observers: new Map(),
    background: new Map(),
    grants: new Map(),
    contextItems: new Map(),
    attachments: new Map(),
    changes: new Map([
      [
        ACME_API,
        [
          [' M', 'src/webhooks/retry.ts', 27, 6],
          [' M', 'src/queue/consumers.ts', 9, 4],
          ['A ', 'migrations/0042_dead_letters.sql', 14, 0],
          [' M', 'test/webhooks/retry.test.ts', 58, 2],
          ['??', 'scripts/load.js', 0, 0],
        ],
      ],
    ]),
    branches: new Map([
      [ACME_API, 'feat/retry-policy'],
      [ACME_WEB, 'main'],
    ]),
    pullRequests: [
      {
        repo: 'acme/api',
        number: 482,
        title: 'Retry webhooks with backoff',
        state: 'OPEN',
        isDraft: true,
        headRefName: 'feat/retry-policy',
        additions: 108,
        deletions: 12,
        checks: ['pass', 'pass', 'pass', 'pending'],
      },
    ],
    tickets: [],
    approvalMode: 'manual',
    alwaysAllow: [],
    standing: { gate: [], limits: [], claude: [] },
    terminals: [],
    state: new Map(),
    agentOptions: new Map(),
    chatSettings: { descriptions: { agent_writes: true } },
    workspace: {
      revision: 1,
      tabs: [
        {
          id: 'tab-home',
          columns: 1,
          screens: ['chat'],
          paneIds: ['pane-chat'],
        },
      ],
    },
  }

  const claude = rawUsage(now).claude as Row
  const accounts = (claude.accounts as Row[]).filter(
    (row) => row.id !== 'side-project',
  )
  for (const row of accounts)
    if (row.id === 'personal')
      (row.usage as { five_hour: Row }).five_hour.used_percent = 46
  world.claude = { ...claude, accounts }

  attachment(
    world,
    'att-failures',
    'webhook-retries',
    'failures-by-hour.png',
    failuresChart(),
  )
  attachment(
    world,
    'att-diagram',
    'webhook-retries',
    'retry-steps.png',
    retryDiagram(),
  )
  attachment(world, 'att-hero', 'webhook-retries', 'hero.png', heroPage())
  attachment(
    world,
    'att-status',
    'webhook-retries',
    'status-page.png',
    heroPage(150),
  )

  const api = (model: string, extra: Row = {}): Row => ({
    model,
    thinking_level: 'high',
    project_id: 'prj_acme_api',
    fs_scope: { root: ACME_API },
    title_manual: true,
    ...extra,
  })
  const web = (extra: Row = {}): Row => ({
    ...api('anthropic::claude-opus-5-5', extra),
    project_id: 'prj_acme_web',
    fs_scope: { root: ACME_WEB },
  })

  session(world, 'webhook-retries', 'Webhook retries', 12 * MINUTE, {
    description: 'Backoff with jitter, dead letter table, draft #482',
    metadata: api('anthropic::claude-opus-5-5', {
      memory_bank: 'acme',
      linked_items: [
        pullRequestLink(482, 'Retry webhooks with backoff', 'draft'),
      ],
    }),
    entries: webhookRetries(world).entries,
  })
  world.context.set('webhook-retries', 64_000)
  turn(world, 'webhook-retries', { status: 'completed' })

  session(world, 'load-test', 'Load test the retry queue', 28 * MINUTE, {
    status: 'done',
    metadata: {
      ...api('anthropic::claude-sonnet-5-6'),
      parent_session_id: 'webhook-retries',
      root_session_id: 'webhook-retries',
      function_call_id: SPAWN_CALL,
      depth: 1,
      spawned_by: 'agent',
      subagent_display: { name: 'Load tester', icon: 'flask', color: 'purple' },
    },
    entries: loadTest(world).entries,
  })

  session(world, 'slow-tests', 'Which tests are slow', 20_000, {
    status: 'working',
    harness: 'claude-code',
    description: 'Seven files migrate the database before every test',
    metadata: api('claude-code::claude-opus-5-5', {
      claude_account: 'default',
    }),
    entries: keepWorking(slowTests(world)).entries,
  })
  world.context.set('slow-tests', 118_000)
  turn(world, 'slow-tests')

  session(world, 'flaky-e2e', 'Flaky e2e on CI', 72 * MINUTE, {
    status: 'error',
    status_reason: 'The connection to the model dropped',
    harness: 'codex',
    metadata: api('openai-codex::gpt-5.5-codex'),
    entries: flakyE2e(world).entries,
  })

  session(world, 'checkout-copy', 'Checkout copy pass', 3 * HOUR, {
    status: 'done',
    metadata: web(),
    entries: checkoutCopy(world).entries,
  })
  session(world, 'hero-sizes', 'Hero image sizes', 27 * HOUR, {
    status: 'done',
    metadata: web({ model: 'openai::gpt-5.5' }),
    entries: heroSizes(world).entries,
  })
  session(world, 'unsent', 'Release notes for 1.4', 5 * MINUTE, {
    draft: 'Write the release notes for 1.4: retries, dead letters and',
    metadata: { ...api('anthropic::claude-sonnet-5-6'), title_manual: false },
  })

  PLAIN_TITLES.forEach((title, i) => {
    const ago = 30 * HOUR + i * 9 * HOUR
    const id = `plain-${i + 1}`
    const where = [api('anthropic::claude-sonnet-5-6'), web(), {}][i % 3]
    session(world, id, title, ago, {
      status: 'done',
      harness: i % 4 === 1 ? 'claude-code' : i % 7 === 3 ? 'codex' : 'iii',
      metadata: {
        ...where,
        model:
          i % 4 === 1
            ? 'claude-code::claude-opus-5-5'
            : i % 7 === 3
              ? 'openai-codex::gpt-5.5-codex'
              : 'anthropic::claude-sonnet-5-6',
        title_manual: true,
      },
      entries: plain(id, now - ago - 5 * MINUTE).entries,
    })
  })
  return world
}

/** A pull request as a conversation links it. */
export function pullRequestLink(
  number: number,
  title: string,
  category: 'open' | 'draft' | 'merged' | 'closed' = 'open',
  repo = 'acme/api',
): Row {
  return {
    id: `pull_request:github.com/${repo}#${number}`,
    kind: 'pull_request',
    provider: 'github',
    host: 'github.com',
    scope: repo,
    key: String(number),
    label: `${repo}#${number}`,
    url: `https://github.com/${repo}/pull/${number}`,
    title,
    state: { category, name: category },
  }
}

/** A ticket as a conversation links it. */
export function ticketLink(
  key: string,
  title: string,
  category: 'open' | 'closed' = 'open',
  name = 'In progress',
): Row {
  return {
    id: `issue:linear.app/acme#${key}`,
    kind: 'issue',
    provider: 'linear',
    host: 'linear.app',
    scope: 'acme',
    key,
    label: key,
    url: `https://linear.app/acme/issue/${key}`,
    title,
    state: { category, name },
  }
}
