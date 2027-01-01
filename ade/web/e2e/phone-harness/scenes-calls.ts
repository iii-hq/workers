import {
  backgroundItems,
  DEV_OUTPUT,
} from '@/stories/fixtures/background-fixtures'
import type { Scene } from './scenes'
import { ACME_API } from './transcripts'
import {
  HOUR,
  MINUTE,
  type Row,
  SECOND,
  session,
  Transcript,
  turn,
  type World,
} from './world'

/**
 * What an agent does inside a turn: every kind of call, the ones that failed,
 * the ones still running, sub-agents, background work and observers.
 */

const CHAT = 'webhook-retries'

const run = (
  command: string,
  exit_code: number,
  stdout: string,
  ms = 3_400,
) => ({
  fn: 'shell::exec',
  input: { command, cwd: ACME_API },
  details: {
    exit_code,
    stdout,
    stderr: '',
    duration_ms: ms,
    timed_out: false,
    stdout_truncated: false,
    stderr_truncated: false,
  },
  text: stdout,
  tookMs: ms,
})

const LONG_RUN = [
  '> acme-api@1.4.0 test',
  '> vitest --run',
  '',
  ...Array.from(
    { length: 48 },
    (_, i) =>
      ` \u001b[32m✓\u001b[0m src/webhooks/case-${i + 1}.test.ts (${(i % 7) + 2} tests) ${i * 3 + 9}ms`,
  ),
  '',
  ' Test Files  48 passed (48)',
  '      Tests  214 passed (214)',
].join('\n')

const HOOKS = `import { RetryPolicy, waits } from './retry-policy'
import { deliver } from './deliver'

export interface Hook {
  id: string
  url: string
  policy?: RetryPolicy
}

/** Sends the event, and tries again while the receiver is down. */
export async function send(hook: Hook, event: unknown) {
  for (const wait of waits(hook.policy)) {
    const answer = await deliver(hook.url, event)
    if (answer.ok) return answer
    await new Promise((done) => setTimeout(done, wait))
  }
  throw new Error(\`gave up on \${hook.id} after every attempt the policy allows, and there is no dead letter yet\`)
}
`

const read = (path: string, content = HOOKS, why?: string) => ({
  fn: 'coder::read-file',
  ...(why ? { why } : {}),
  input: { path },
  details: {
    path: `${ACME_API}/${path}`,
    content,
    is_utf8: true,
    lines_returned: content.split('\n').length,
    total_lines: content.split('\n').length,
    more_lines: false,
    size: content.length,
    mode: '644',
    mtime: 1_767_000_000,
  },
  text: content,
  tookMs: 40,
})

const edited = (path: string, id: string) => ({
  path: `${ACME_API}/${path}`,
  success: true,
  applied: 1,
  new_line_count: 31,
  change_id: id,
  echoes: [
    {
      op_index: 0,
      from_line: 4,
      lines: [
        '  const waits = backoff(policy)',
        '  for (const wait of waits) {',
      ],
    },
  ],
  echoes_truncated: false,
})

const edit = (files: [path: string, id: string][]) => ({
  fn: 'coder::update-file',
  input: {
    files: files.map(([path]) => ({
      path,
      ops: [
        {
          op: 'update_lines',
          from_line: 4,
          to_line: 5,
          content:
            '  const waits = backoff(policy)\n  for (const wait of waits) {\n',
        },
      ],
    })),
  },
  details: { results: files.map(([path, id]) => edited(path, id)) },
  tookMs: 60,
})

function everyKind(t: Transcript) {
  t.user('Partners still miss webhooks. Fix the retry policy and prove it.')
  t.calls(
    [
      {
        fn: 'coder::search',
        input: { query: 'MAX_ATTEMPTS', path: 'src' },
        details: {
          content_matches: [5, 9, 31, 48, 52].map((line) => ({
            path: `${ACME_API}/src/webhooks/retry.ts`,
            line,
            column: 7,
            text: `const MAX_ATTEMPTS = ${line}`,
            before: [],
            after: [],
          })),
          path_matches: [],
          truncated: false,
        },
        tookMs: 120,
      },
      read('src/webhooks/retry.ts'),
      read('src/webhooks/hooks.ts'),
      read('src/webhooks/policy.ts'),
      edit([['src/webhooks/retry.ts', 'chg-1']]),
      edit([
        ['src/webhooks/hooks.ts', 'chg-2'],
        ['src/webhooks/retry.ts', 'chg-1'],
        ['src/queue/consumers.ts', 'gone'],
      ]),
      run('npm test', 0, LONG_RUN, 31_000),
      {
        fn: 'web::fetch',
        input: {
          url: 'https://www.rfc-editor.org/rfc/rfc9110.html#name-retry-after',
        },
        details: {
          status: 200,
          ok: true,
          content_type: 'text/html',
          body: 'The Retry-After response header field indicates how long the user agent ought to wait before making a follow-up request.',
          url: 'https://www.rfc-editor.org/rfc/rfc9110.html',
        },
        tookMs: 1_200,
      },
      {
        fn: 'engine::functions::info',
        input: { function_id: 'state::set' },
        details: {
          function_id: 'state::set',
          description: 'Writes a value under a scope and a key',
          worker: 'state',
        },
        tookMs: 12,
      },
      {
        fn: 'state::set',
        why: 'Save the build status',
        input: { scope: 'build', key: 'status', value: { ok: true, at: 1 } },
        details: { old_value: null, new_value: { ok: true, at: 1 } },
        tookMs: 8,
      },
      {
        fn: 'billing::refunds::preview',
        input: { hook_id: 'h_8821', amount: 1200, currency: 'EUR' },
        details: {
          refundable: true,
          total: 1200,
          lines: [
            { id: 'l_1', amount: 700 },
            { id: 'l_2', amount: 500 },
          ],
        },
        tookMs: 214,
      },
    ],
    'I will read how retries work, then change them.',
  )
  t.agent(
    'All webhook tests pass. A dead receiver now gets at most 3 attempts, spread over 40 seconds.',
  )
  t.wait(MINUTE)
  t.user('Run everything before you finish.')
  const again = 'Run the webhook tests'
  t.calls([
    { ...run('npm test', 1, 'Tests  1 failed | 13 passed (14)'), why: again },
  ])
  t.calls([
    {
      ...run('npm test', 1, ''),
      details: {
        exit_code: null,
        stdout: '',
        stderr: '',
        duration_ms: 30_000,
        timed_out: true,
        stdout_truncated: false,
        stderr_truncated: false,
      },
      why: again,
    },
  ])
  t.calls([
    {
      ...run('npm test -- --run webhooks', 0, 'Tests  14 passed (14)'),
      why: again,
    },
    {
      fn: 'database::execute',
      why: 'Drop the old deliveries table',
      input: { sql: 'drop table deliveries_old' },
      error: 'Denied by user: Keep it until the next release.',
      details: {
        status: 'denied',
        denied_by: 'user',
        reason: 'Keep it until the next release.',
      },
    },
    {
      fn: 'payments::charges::create',
      input: { amount: 1200 },
      error: 'Function blocked by policy',
    },
  ])
  t.agent(
    'Two of those did not run: you refused one, and the policy the other.',
  )
}

function patchEveryKind(world: World) {
  const t = new Transcript('ck', world.now - 40 * MINUTE)
  everyKind(t)
  const found = world.sessions.get(CHAT)
  if (found) found.entries = t.entries
}

const AGENTS: [id: string, name: string, harness: string, row: Row][] = [
  ['ag-1', 'Load test', 'iii', { status: 'working' }],
  ['ag-2', 'Docs writer', 'claude-code', { status: 'working' }],
  ['ag-3', 'Reviewer', 'codex', { status: 'idle' }],
  ['ag-4', 'Migration check', 'iii', { status: 'error' }],
]

function patchAgents(world: World) {
  const t = new Transcript('ca', world.now - 9 * MINUTE)
  t.user('Split the release work between a few agents.')
  t.calls(
    AGENTS.map(([id, name]) => ({
      id: `call-${id}`,
      fn: 'harness::spawn',
      why: `Send ${name}`,
      input: {
        task: `${name}: check the webhook release and report what is missing.`,
        model: 'claude-sonnet-5-6',
      },
      details: { child_session_id: id, child_turn_id: `turn-${id}` },
      tookMs: 300,
    })),
    'Four of them can work at the same time.',
  )
  const watch = (function_id: string, input: Row, action: string) => ({
    fn: 'harness::observe',
    input: { function_id, action, once: false, ...input },
    details: { observer_id: `obs-${function_id}`, once: false },
    tookMs: 5,
  })
  t.calls([
    watch('state::on-changed', { args: { scope: 'build' } }, 'A build ended'),
  ])
  t.custom('observer_fired', {
    observer_id: 'obs-state::on-changed',
    function_id: 'state::on-changed',
    target: 'harness::send',
    action: 'A delivery failed',
    once: false,
    payload: { event: { scope: 'build', key: 'status', op: 'update' } },
    fired_at: world.now - 4 * MINUTE,
  })
  t.calls([
    {
      id: 'toolu_01AcmeDev',
      fn: 'shell::exec',
      why: 'Start the dev server',
      input: { command: 'npm run dev', cwd: ACME_API },
      details: { exit_code: 0, stdout: 'Running in background', stderr: '' },
      tookMs: 30,
    },
    {
      id: 'toolu_01AcmeDeploy',
      fn: 'shell::exec',
      why: 'Watch the deploy logs',
      input: { command: 'kubectl logs -f deploy/api', cwd: ACME_API },
      details: { exit_code: 0, stdout: 'Monitor started', stderr: '' },
      tookMs: 30,
    },
    {
      id: 'call-e2e',
      fn: 'shell::exec',
      why: 'Run the e2e suite',
      input: {
        command: 'npx playwright test',
        cwd: ACME_API,
        timeout_ms: 90_000,
      },
    },
  ])
  const found = world.sessions.get(CHAT)
  if (found) {
    found.entries = t.entries
    found.meta.status = 'working'
    found.meta.harness = 'claude-code'
    found.meta.updated_at = world.now - 5 * SECOND
  }
  turn(world, CHAT, {
    status: 'awaiting_functions',
    pending_function_calls: ['call-e2e'],
  })
  for (const [id, name, harness, row] of AGENTS) {
    const child = new Transcript(id, world.now - 3 * MINUTE)
    child.user(`${name}: check the webhook release and report what is missing.`)
    session(world, id, name, 40 * SECOND, {
      harness,
      ...row,
      metadata: {
        parent_session_id: CHAT,
        root_session_id: CHAT,
        function_call_id: `call-${id}`,
        depth: 1,
        spawned_by: 'agent',
        model: 'claude-sonnet-5-6',
      },
      entries: child.entries,
    })
  }
  const { dev, tests, deploy, build } = backgroundItems(world.now)
  world.background.set(CHAT, {
    items: [dev, tests, deploy, build].map((item) => ({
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
      [build.id]: 'ERROR: failed to solve: npm ci exited 1\n',
    },
  })
  world.todos.set(CHAT, {
    items: [
      {
        label: 'Write the backoff function',
        status: 'completed',
        group: 'Retry policy',
      },
      {
        label: 'Cap the wait at 15 minutes',
        status: 'completed',
        group: 'Retry policy',
      },
      {
        label: 'Cover a receiver that stays down',
        status: 'in_progress',
        group: 'Tests',
        detail: 'e2e/dead-receiver.spec.ts',
      },
      { label: 'Test it under load', status: 'pending', group: 'Tests' },
      { label: 'Write the migration note', status: 'pending', group: 'Tests' },
    ],
  })
  world.observers.set(CHAT, [
    {
      observer_id: 'obs-state::on-changed',
      function_id: 'state::on-changed',
      args: { scope: 'build' },
      target: 'harness::send',
      label: 'A build ended',
      action: 'A delivery failed',
      once: false,
      fires: 1,
      created_at: world.now - 8 * MINUTE,
    },
    {
      observer_id: 'obs-cron',
      function_id: 'cron::on-tick',
      args: { expression: '0 * * * *' },
      target: 'harness::send',
      label: 'Every hour',
      action: 'Look at the queue',
      once: false,
      fires: 0,
      created_at: world.now - 3 * MINUTE,
      expires_at: world.now + HOUR,
    },
  ])
}

function patchObservers(world: World) {
  const t = new Transcript('co', world.now - 20 * MINUTE)
  // The harness gives each record an id of its own, which says what it is.
  const record = (entry_id: string, data: Row) => {
    t.custom('observer_fired', {
      observer_id: 'obs-deliveries',
      function_id: 'state::on-changed',
      filters: { 'input.scope': { $eq: 'deliveries' } },
      target: 'harness::send',
      action: 'A delivery failed',
      once: false,
      retired: false,
      fired_at: world.now - 4 * MINUTE,
      ...data,
    })
    const last = t.entries.at(-1)
    if (last) last.entry_id = entry_id
  }
  t.user('Deploy it and tell me if a delivery fails.')
  t.calls([
    {
      fn: 'harness::observe',
      input: {
        function_id: 'state::on-changed',
        filters: { 'input.scope': { $eq: 'deliveries' } },
        conditions: [
          { function_id: 'deliveries::is-failed', config: { attempts: 3 } },
        ],
        action: 'A delivery failed',
        once: false,
      },
      details: { observer_id: 'obs-deliveries', once: false },
      tookMs: 5,
    },
  ])
  t.agent('I am watching the deliveries.')
  record('e_obsfired_obs-deliveries_1', {
    fires: 1,
    outcome: 'delivered',
    payload: {
      event_type: 'state.updated',
      scope: 'deliveries',
      key: 'd_8821',
      new_value: { status: 'failed', attempts: 3, last_code: 503 },
    },
  })
  t.agent('Delivery `d_8821` ran out of attempts.')
  record(`e_obsskip_obs-deliveries_condition_${'0a'.repeat(16)}`, {
    outcome: 'skipped',
    action: 'A deploy finished',
    note: '`state::barrier` skipped this fire: 1/3 arrived',
  })
  t.agent('Two deploys are still on their way.')
  record('e_obsfired_obs-deliveries_2', {
    fires: 2,
    outcome: 'delivery_failed',
    target: 'billing::refund',
    payload: { scope: 'deliveries', key: 'd_9001' },
  })
  t.agent('The refund worker did not answer.')
  record('e_obsexpired_obs-cron', {
    observer_id: 'obs-cron',
    function_id: 'cron::on-tick',
    filters: undefined,
    args: { expression: '0 * * * *' },
    action: undefined,
    retired: true,
    outcome: 'expired',
    retirement_reason: 'expired',
  })
  t.agent('That one ran out of time.')
  for (const n of [3, 4, 5])
    record(`e_obsfired_obs-deliveries_${n}`, { fires: n, outcome: 'delivered' })
  const found = world.sessions.get(CHAT)
  if (found) found.entries = t.entries
  world.observers.set(CHAT, [
    {
      observer_id: 'obs-deliveries',
      function_id: 'state::on-changed',
      filters: { 'input.scope': { $eq: 'deliveries' } },
      conditions: [{ function_id: 'deliveries::is-failed' }],
      target: 'harness::send',
      action: 'A delivery failed',
      once: false,
      fires: 5,
      created_at: world.now - 12 * MINUTE,
    },
    {
      observer_id: 'obs-deploys',
      function_id: 'deploys::on-finished',
      target: 'harness::send',
      action: 'New deploys',
      once: false,
      fires: 0,
      created_at: world.now - 3 * MINUTE,
    },
  ])
}

/** What `coder::change-diff` keeps of each change; "gone" was evicted. */
export const CHANGES: Record<string, Row> = {
  'chg-1': {
    path: `${ACME_API}/src/webhooks/retry.ts`,
    old_contents: HOOKS,
    new_contents: HOOKS.replace(
      '  for (const wait of waits(hook.policy)) {',
      '  const policy = { ...DEFAULT_POLICY, ...hook.policy }\n  // A receiver that is down gets a second chance, not a flood of them, so the waits have jitter.\n  for (const wait of waits(policy)) {',
    ).replace(
      'import { RetryPolicy, waits }',
      'import { DEFAULT_POLICY, RetryPolicy, waits }',
    ),
    is_binary: false,
  },
  'chg-2': {
    path: `${ACME_API}/src/webhooks/hooks.ts`,
    old_contents: HOOKS,
    new_contents: HOOKS.replace(
      '  url: string\n',
      '  url: string\n  secret: string\n',
    ),
    is_binary: false,
  },
}

export const CALL_SCENES: Record<string, Scene> = {
  calls: {
    about: 'Every kind of call, retries, and the ones refused',
    open: CHAT,
    interfaces: ['ide', 'acp-client'],
    patch: patchEveryKind,
  },
  agents: {
    about: 'Sub-agents, background work and observers of one turn',
    open: CHAT,
    interfaces: ['ide', 'acp-client'],
    patch: patchAgents,
  },
  observers: {
    about: 'An observer: its receipt, its events and its end',
    open: CHAT,
    patch: patchObservers,
  },
}
