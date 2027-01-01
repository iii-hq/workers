import type { ContentBlock } from '@/lib/sessions/types'
import type { Scene } from './scenes'
import { DAY, MINUTE, Transcript, type World } from './world'

/** What a conversation can say: its words, files, notes and failures. */

const CHAT = 'webhook-retries'

/** Files that were not placed among the words come after them. */
const sent = (t: Transcript, text: string, files: ContentBlock[]) => {
  t.user(text)
  const made = t.entries.at(-1)?.message
  if (made?.role === 'user') made.content.push(...files)
}

/** The open conversation says this instead. */
const says =
  (write: (t: Transcript, world: World) => void, start = 30 * MINUTE) =>
  (world: World) => {
    const t = new Transcript('ms', world.now - start)
    write(t, world)
    const found = world.sessions.get(CHAT)
    if (found) found.entries = t.entries
  }

const file = (name: string, mime: string, size: number): ContentBlock => ({
  type: 'file',
  attachment_id: `att-${name}`,
  name,
  mime,
  size,
})

const picture = (world: World, id: string): ContentBlock[] => {
  const found = world.attachments.get(id)
  return found
    ? [{ type: 'image', mime: found.mime, data: found.data, attachment_id: id }]
    : []
}

const PLAN = `## Retry policy per hook

Every hook shares **8 attempts** today. Three changes, each safe to ship alone:

1. Read the limits from the hook.
   - \`maxAttempts\` defaults to 3
   - \`capMs\` defaults to 40 seconds
2. Spread the waits with jitter.
3. Stop on a \`410\`: the receiver is gone.

> Spread the waits, don’t only lengthen them.

### Before you merge

- [x] Tests for the new policy
- [x] Old hooks keep their behaviour
- [ ] Changelog entry

The reasoning is in [Backoff and jitter](https://example.com/docs/backoff). The run is at \`example.com/runs/88\`, and the code is in \`src/webhooks/retry.ts:15-22\`.`

const LIMITS = `These are the limits each hook can set:

| Setting | Where | Default | What it does |
| --- | --- | --- | --- |
| Attempts | \`retry.ts:15\` | 3 | Tries before it gives up |
| Base delay | \`retry.ts:20\` | 1 s | Doubles on each try |
| Longest wait | \`hooks.ts:48\` | 40 s | No wait goes past this |

The wait is now:

\`\`\`ts
const wait =
  Math.min(capMs, baseMs * 2 ** n)
// full jitter: from 0 to wait, drawn again for every delivery so two hooks never line up
await sleep(Math.random() * wait)
\`\`\`

\`\`\`bash
npm test -- --run webhooks
\`\`\`

One failed delivery goes like this:

\`\`\`mermaid
sequenceDiagram
  participant Queue
  participant API
  participant Receiver
  API->>Receiver: POST event
  Receiver-->>API: 503
  API->>Queue: retry in 2 s
  Queue->>API: event, try 2
  API->>Receiver: POST event
  Receiver-->>API: 200 OK
\`\`\`

And the states of a hook:

\`\`\`mermaid
flowchart LR
  Active -->|3 failures| Paused
  Paused --> [[Active
  end
\`\`\``

export const MESSAGE_SCENES: Record<string, Scene> = {
  messages: {
    about: 'Prose: headings, lists, tasks, a quote, links; two days',
    open: CHAT,
    patch: says(
      (t) => {
        t.user('How do retries work here?')
        t.agent(
          'Every hook shares `MAX_ATTEMPTS`: 8 tries, doubling from one second, with no jitter. `hooks.ts` has no field for a limit of its own.',
          {
            thinking:
              'The constant is at the top of retry.ts.\nNothing else reads it.',
          },
        )
        t.wait(DAY)
        t.user('What should the retry policy look like? Give me a plan.')
        t.agent(PLAN)
      },
      DAY + 30 * MINUTE,
    ),
  },
  'messages-code': {
    about: 'A table, code, a diagram and one that does not render',
    open: CHAT,
    patch: says((t) => {
      t.user('Explain the new limits.')
      t.agent(LIMITS)
    }),
  },
  'messages-files': {
    about: 'Files sent, pictures in a reply, one from another site',
    open: CHAT,
    patch: says((t, world) => {
      sent(t, 'Which delivery failed? Two screenshots and the payload.', [
        ...picture(world, 'att-failures'),
        ...picture(world, 'att-status'),
        file('webhook-payload.json', 'application/json', 4_096),
        file('deliveries-2026-12-30-all-regions.csv', 'text/csv', 8_600_000),
      ])
      t.agent(
        'The second try of `evt_204`: the receiver answered 503 for 38 seconds.\n\nThe receiver’s own chart, from its status page:\n\n![uptime](https://status.example.com/uptime-december.png)',
        { blocks: picture(world, 'att-diagram') },
      )
      sent(t, 'Compare it with this one.', [file('api.log', 'text/plain', 812)])
      t.agent('That log ends before the outage.')
    }),
  },
  'messages-notes': {
    about: 'What changed on the way: notes, a compaction, a harness switch',
    open: CHAT,
    patch: says((t) => {
      t.user('Run the webhook tests.')
      t.agent('All 14 webhook tests pass.')
      t.custom('compaction', {
        summary:
          '### Goal\n\n- Give each webhook its own retry limit, with jitter.\n\n### Done\n\n- `retry.ts` reads the hook’s policy.\n- All 14 webhook tests pass.\n\n### Next steps\n\n- Write the changelog entry.',
        tokens_before: 161_000,
        trigger: 'auto',
        source: 'harness',
        threshold_tokens: 160_000,
        context_before: 161_000,
        context_after: 17_900,
      })
      t.custom('harness_switch', { from: 'iii', to: 'claude-code' })
      t.user('Do the same in the other package.')
      t.custom('model_notice', {
        text: '<memory bank="acme">\nRelevant remembered memories (2 of 41 saved; recalled by meaning):\n- The queue worker runs two copies in production (2026-12-09)\n- Pull requests need the "Delivery" label before review (2026-11-27)\n</memory>',
        kind: 'memory',
      })
      t.custom('model_notice', {
        text: 'The tests run in CI as well. Do not push without them.',
        kind: 'hook',
      })
      t.agent(
        '`send.ts` uses the same loop. I’ll move the policy to a file both packages read.',
      )
    }),
  },
  'messages-failures': {
    about: 'A turn stopped, one cut short and one that failed',
    open: CHAT,
    patch: says((t, world) => {
      t.user(
        'Retries hammer the receiver when it is down. Give each hook its own limit, with jitter.',
      )
      t.agent('I’ll start with the policy on the hook, then')
      t.custom('notice', {
        reason: 'cancelled',
        message: 'Interrupted by the user.',
      })
      t.user('Go on.')
      t.agent(
        'The third change is the one that matters most: when the receiver answers 410, the hook should',
      )
      t.custom('notice', {
        reason: 'max_tokens',
        tone: 'warn',
        message:
          'Response truncated — the model hit its max output tokens before finishing. Send “continue” to resume.',
      })
      t.user('continue')
      t.agent('stop at once and tell its owner, because')
      t.custom('error', {
        code: 'router/provider_connection',
        class: 'llm.transient',
        summary: 'The provider connection was interrupted.',
        detail: 'stream closed before message_stop (request req_011Cabc)',
        provider: 'anthropic',
        model: 'claude-opus-5-5',
        retryable: true,
        partial_result_available: true,
        recovery: { attempted: 1, max_attempts: 1 },
        timestamp: world.now - MINUTE,
      })
    }),
  },
}
