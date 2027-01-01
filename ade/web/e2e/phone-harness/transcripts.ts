import { retryDiagram } from './pictures'
import { MINUTE, SECOND, Transcript, type World } from './world'

/** What was said in the demo's conversations. Everything here is made up. */

export const ACME_API = '/Users/acme/Projects/acme-api'
export const ACME_WEB = '/Users/acme/Projects/acme-web'

const MEMORY_NOTE = `<memory bank="acme">
Relevant remembered memories (3 of 41 saved; recalled by meaning):
- Partners retry their own side after 24 hours, so a delivery older than a day is useless (2026-12-18)
- The queue worker runs two copies in production, one in staging (2026-12-09)
- Pull requests in acme/api need the "Delivery" label before review (2026-11-27)
</memory>`

const RETRY_TS = `import { queue } from '../queue'
import { deliver } from './deliver'

const MAX_ATTEMPTS = 3
const DELAY_MS = 5_000

export async function retry(delivery: Delivery) {
  if (delivery.attempt >= MAX_ATTEMPTS) return
  await queue.push('webhooks.retry', delivery, { delay: DELAY_MS })
}
`

const RETRY_AFTER = [
  'const MAX_ATTEMPTS = 8',
  'const BASE_MS = 2_000',
  'const CAP_MS = 15 * 60_000',
  '',
  'export function backoff(attempt: number, random = Math.random) {',
  '  const full = Math.min(CAP_MS, BASE_MS * 2 ** attempt)',
  '  return full / 2 + random() * (full / 2)',
  '}',
]

const exec = (
  command: string,
  exit_code: number,
  stdout: string,
  stderr = '',
  duration_ms = 1_800,
) => ({
  fn: 'shell::exec',
  input: { command, cwd: ACME_API },
  details: {
    exit_code,
    stdout,
    stderr,
    duration_ms,
    timed_out: false,
    stdout_truncated: false,
    stderr_truncated: false,
  },
  text: stdout || stderr,
  tookMs: duration_ms,
})

const readFile = (path: string, content: string) => ({
  fn: 'coder::read-file',
  why: `Read ${path.split('/').at(-1)}`,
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

const search = (
  query: string,
  rows: [path: string, line: number, text: string][],
) => ({
  fn: 'coder::search',
  why: `Search for ${query}`,
  input: { query, path: 'src' },
  details: {
    content_matches: rows.map(([path, line, text]) => ({
      path: `${ACME_API}/${path}`,
      line,
      column: Math.max(1, text.indexOf(query) + 1),
      text,
      before: [],
      after: [],
    })),
    path_matches: [],
    truncated: false,
  },
  tookMs: 120,
})

const edit = (path: string, lines: string[], from = 4, to = 5) => ({
  fn: 'coder::update-file',
  why: `Edit ${path.split('/').at(-1)}`,
  input: {
    files: [
      {
        path,
        ops: [
          {
            op: 'update_lines',
            from_line: from,
            to_line: to,
            content: `${lines.join('\n')}\n`,
          },
        ],
      },
    ],
  },
  details: {
    results: [
      {
        path: `${ACME_API}/${path}`,
        success: true,
        applied: 1,
        new_line_count: 31,
        echoes: [{ op_index: 0, from_line: from, lines }],
        echoes_truncated: false,
      },
    ],
  },
  tookMs: 60,
})

export const SPAWN_CALL = 'call-spawn-load-test'

/** "Webhook retries": every kind of row a transcript has. */
export function webhookRetries(world: World): Transcript {
  const t = new Transcript('wr', world.now - 52 * MINUTE)
  const picture = world.attachments.get('att-failures')
  const diagram = retryDiagram()
  t.user(
    'Partners say some webhooks never arrive. Can you look at how we retry them? Start at #file(src/webhooks/retry.ts).',
    picture
      ? [
          {
            type: 'image',
            mime: picture.mime,
            data: picture.data,
            attachment_id: picture.attachment_id,
          },
        ]
      : [],
  )
  t.custom('model_notice', { text: MEMORY_NOTE, kind: 'memory' })
  t.calls(
    [
      readFile('src/webhooks/retry.ts', RETRY_TS),
      search('webhooks.retry', [
        ['src/webhooks/retry.ts', 9, "  await queue.push('webhooks.retry'"],
        ['src/queue/consumers.ts', 31, "  'webhooks.retry': handleRetry,"],
        ['src/webhooks/deliver.ts', 48, "  log.warn('webhooks.retry', { id })"],
      ]),
    ],
    'I will read the retry code and who consumes the queue.',
    'The chart shows a spike around 11:00. Three attempts five seconds apart would all land inside the same outage.',
  )
  t.agent(
    [
      'The retries are **three attempts, five seconds apart**. An outage longer than 15 seconds loses the delivery for good: `retry()` returns without a trace.',
      '',
      'Two more things in `consumers.ts`:',
      '',
      '- The handler acknowledges the job *before* it delivers, so a crash drops it.',
      '- Every retry starts at the same instant, so partners get a burst when they come back.',
      '',
      'I suggest exponential backoff with jitter and a dead letter table. Should I go ahead?',
    ].join('\n'),
    {
      origin: {
        memory_bank: 'acme',
        memory_recalled: 3,
        memory_ids: ['m1', 'm2', 'm3'],
      },
    },
  )
  t.wait(3 * MINUTE)
  t.user(
    'Yes. Cap it at 15 minutes between attempts and keep the whole thing under a day.',
  )
  t.calls(
    [
      {
        fn: 'harness::todo',
        input: {
          items: [
            { label: 'Write the backoff function', status: 'in_progress' },
            { label: 'Acknowledge after delivery', status: 'pending' },
            { label: 'Dead letter table', status: 'pending' },
            { label: 'Test it under load', status: 'pending' },
          ],
        },
        details: { ok: true },
        tookMs: 20,
      },
      edit('src/webhooks/retry.ts', RETRY_AFTER),
    ],
    '',
    'Eight attempts from two seconds, doubling, capped at fifteen minutes: about 25 minutes in all. Fine, well under a day.',
  )
  t.calls([
    {
      ...exec(
        'npm test -- retry',
        1,
        [
          ' FAIL  test/webhooks/retry.test.ts',
          '  backoff',
          '    ✓ doubles from two seconds (3 ms)',
          '    ✕ never waits more than fifteen minutes (5 ms)',
          '',
          '    Expected: <= 900000',
          '    Received:    1048576',
          '',
          'Tests: 1 failed, 11 passed, 12 total',
        ].join('\n'),
        '',
        4_200,
      ),
      why: 'Run the retry tests',
    },
  ])
  t.calls(
    [
      edit(
        'src/webhooks/retry.ts',
        ['  const full = Math.min(CAP_MS, BASE_MS * 2 ** attempt)'],
        9,
        9,
      ),
      {
        ...exec(
          'npm test -- retry',
          0,
          'Tests: 12 passed, 12 total\nTime: 3.9 s',
          '',
          3_900,
        ),
        why: 'Run the retry tests again',
      },
    ],
    'The cap was applied before the jitter, not after. Fixed; running them again.',
  )
  t.custom('compaction', {
    summary:
      'The person wants webhook retries that survive an outage. Done: exponential backoff with jitter (8 attempts, 2 s doubling, 15 min cap) in src/webhooks/retry.ts, tests green. Left: acknowledge after delivery, dead letter table, a load test.',
    tokens_before: 161_000,
    trigger: 'auto',
    source: 'harness',
    threshold_tokens: 160_000,
    context_before: 161_000,
    context_after: 24_000,
  })
  t.calls(
    [
      {
        id: SPAWN_CALL,
        fn: 'harness::spawn',
        why: 'Load test the retry queue',
        input: {
          task: 'Load test the retry queue: 2,000 deliveries against an endpoint that fails for 90 seconds, then recovers. Report how many arrive and the longest wait.',
          model: 'claude-sonnet-5-6',
          options: { mode: 'agent', max_turns: 8 },
        },
        details: {
          child_session_id: 'load-test',
          child_turn_id: 'turn-load-test',
        },
        text: 'All 2,000 deliveries arrived. Longest wait: 4 min 11 s.',
        tookMs: 64_000,
      },
    ],
    'The unit tests pass. A sub-agent will now put it under load while I write the dead letter table.',
  )
  t.calls([
    {
      ...exec(
        'git push -u origin feat/retry-policy',
        0,
        '',
        "To github.com:acme/api.git\n * [new branch]  feat/retry-policy -> feat/retry-policy\nbranch 'feat/retry-policy' set up to track 'origin/feat/retry-policy'.",
        2_300,
      ),
      why: 'Push the branch',
    },
    {
      fn: 'github::exec',
      why: 'Open the pull request',
      input: {
        args: [
          'pr',
          'create',
          '--draft',
          '--title',
          'Retry webhooks with backoff',
        ],
      },
      details: {
        exit_code: 0,
        stdout: 'https://github.com/acme/api/pull/482\n',
        stderr: '',
      },
      tookMs: 2_900,
    },
  ])
  t.agent(
    [
      '## Webhook retries',
      '',
      'Deliveries now survive an outage of about 25 minutes, and what still fails is kept instead of lost. It is in [acme/api#482](https://github.com/acme/api/pull/482), a draft.',
      '',
      '| | Before | After |',
      '| --- | --- | --- |',
      '| Attempts | 3 | 8 |',
      '| Longest wait | 5 s | 15 min |',
      '| After the last one | dropped | dead letter table |',
      '| Lost in the load test | 1,412 of 2,000 | 0 of 2,000 |',
      '',
      'The wait between two attempts:',
      '',
      '```ts',
      ...RETRY_AFTER.slice(1),
      '```',
      '',
      '1. The job is acknowledged **after** the delivery, in `src/queue/consumers.ts`.',
      '2. `GET /deliveries?status=dead` lists what gave up.',
      '3. The migration adds one table and no locks.',
      '',
      '> The migration has not run anywhere yet. I need your word for staging.',
    ].join('\n'),
    {
      blocks: [
        {
          type: 'image',
          mime: 'image/png',
          data: diagram,
          attachment_id: 'att-diagram',
        },
      ],
      origin: { memory_bank: 'acme' },
    },
  )
  return t
}

export function loadTest(world: World): Transcript {
  const t = new Transcript('lt', world.now - 30 * MINUTE, 'claude-sonnet-5-6')
  t.user(
    'Load test the retry queue: 2,000 deliveries against an endpoint that fails for 90 seconds, then recovers. Report how many arrive and the longest wait.',
  )
  t.calls([
    {
      ...exec(
        'node scripts/load.js --deliveries 2000 --outage 90s',
        0,
        'sent 2000\narrived 2000\nlongest wait 251 s\np95 wait 118 s',
        '',
        58_000,
      ),
      why: 'Run the load script',
    },
  ])
  t.agent('All 2,000 deliveries arrived. Longest wait: 4 min 11 s.')
  return t
}

export function slowTests(world: World): Transcript {
  const t = new Transcript(
    'st',
    world.now - 6 * MINUTE,
    'claude-opus-5-5',
    'claude-code',
  )
  t.user('Which tests are slow? The suite takes eleven minutes now.')
  t.calls(
    [
      {
        ...exec(
          'npx vitest run --reporter=json --outputFile=/tmp/times.json',
          0,
          'Test Files  148 passed (148)\n     Tests  1312 passed (1312)\n  Duration  662.41s',
          '',
          12_000,
        ),
        why: 'Time the whole suite',
      },
      search('beforeEach(async', [
        ['test/helpers/db.ts', 12, 'beforeEach(async () => migrate())'],
        ['test/orders/list.test.ts', 9, 'beforeEach(async () => seed(400))'],
      ]),
    ],
    'I will time every file first, then look at what the slow ones share.',
    'A suite that grows to eleven minutes is rarely one slow test; it is usually shared setup.',
  )
  t.agent(
    [
      'Seven files take **68 %** of the time, and all seven migrate the database before *every* test:',
      '',
      '| File | Time | Tests |',
      '| --- | ---: | ---: |',
      '| `orders/list.test.ts` | 2 min 41 s | 96 |',
      '| `billing/invoice.test.ts` | 1 min 32 s | 54 |',
      '| `webhooks/deliver.test.ts` | 1 min 08 s | 40 |',
      '',
      'I am trying one migration per file with a transaction around each test.',
    ].join('\n'),
  )
  return t
}

/** What "Which tests are slow" is doing now: a command that has not ended. */
export function keepWorking(t: Transcript): Transcript {
  return t.calls(
    [
      edit(
        'test/helpers/db.ts',
        ['beforeAll(() => migrate())', 'beforeEach(() => begin())'],
        12,
        12,
      ),
      {
        id: 'call-running-suite',
        fn: 'shell::exec',
        why: 'Time the orders tests again',
        input: { command: 'npx vitest run test/orders', cwd: ACME_API },
      },
    ],
    'The helper is changed. Timing the orders tests again.',
  )
}

export function flakyE2e(world: World): Transcript {
  const t = new Transcript(
    'fe',
    world.now - 74 * MINUTE,
    'gpt-5.5-codex',
    'openai-codex',
  )
  t.user('The checkout e2e fails on CI about once in five runs. Find out why.')
  t.calls([
    {
      ...exec(
        'gh run view 90412 --log-failed',
        0,
        'checkout.spec.ts:41  Timeout 5000ms exceeded.\n  waiting for getByRole("button", { name: "Pay" })',
      ),
      why: 'Read the failed run',
    },
  ])
  t.custom('error', {
    code: 'llm.transport',
    class: 'transient',
    summary: 'The connection to the model dropped',
    detail: 'stream closed before the response ended',
    provider: 'openai-codex',
    model: 'gpt-5.5-codex',
    retryable: true,
  })
  return t
}

export function checkoutCopy(world: World): Transcript {
  const t = new Transcript('cc', world.now - 3.2 * 60 * MINUTE)
  t.user('Read the checkout page and tell me which words are unclear.')
  t.agent(
    [
      'Three places made me stop:',
      '',
      '- **“Proceed”** does not say what happens. “Review order” does.',
      '- “Invalid input” under the card field: say which digit is missing.',
      '- The total says “incl. fees” without a number.',
      '',
      'Shall I change them?',
    ].join('\n'),
  )
  return t
}

export function heroSizes(world: World): Transcript {
  const t = new Transcript('hs', world.now - 27 * 60 * MINUTE)
  t.user('What sizes should the hero image have?')
  t.agent(
    'Four widths cover every screen: **640, 960, 1440 and 2048 px**, all at 16:10. Serve AVIF with a WebP fallback; the largest is 142 KB that way.',
  )
  return t
}

const ASKS = [
  'Add a test for the empty cart.',
  'What does this error mean?',
  'Rename the helper to `formatMoney`.',
  'Is the cache warm after a deploy?',
  'Show me where the limit is set.',
]
const ANSWERS = [
  'Done: one test, in `cart.test.ts`. It passes.',
  'The token expired between the two calls. The second call now asks for a new one.',
  'Renamed in 14 files. The types still check.',
  'No. The first request after a deploy reads the database; it takes about 300 ms.',
  'In `src/limits.ts`, line 12: **100 requests a minute** for each key.',
]

/** A conversation of `pairs` questions and answers. */
export function plain(id: string, start: number, pairs = 1): Transcript {
  const t = new Transcript(id, start, undefined, undefined, 20 * SECOND)
  for (let i = 0; i < pairs; i++) {
    t.user(pairs > 5 ? `${i + 1}. ${ASKS[i % 5]}` : ASKS[i % 5])
    t.agent(ANSWERS[i % 5])
  }
  return t
}
