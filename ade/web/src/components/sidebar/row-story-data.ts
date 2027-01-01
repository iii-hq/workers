import type { Conversation } from '@/types/chat'

/** Made-up chats for the row stories: never data from a real environment. */
const NOW = Date.now()
const MIN = 60_000

export const STORY_LONG_TITLE =
  'Compare the retry policies of every queue worker and write down which ones drop messages'

export function storyChat(
  id: string,
  title: string,
  extra: Partial<Conversation> = {},
): Conversation {
  return {
    id,
    title,
    model: null,
    messages: [],
    createdAt: NOW - 90 * MIN,
    updatedAt: NOW - 12 * MIN,
    ...extra,
  }
}

const since = (status: 'working' | 'done', minutes: number) => ({
  status,
  since: NOW - minutes * MIN,
  reasonSince: NOW - minutes * MIN,
})

/** One chat per status a row can say, then one at rest. */
export const EVERY_STATUS: readonly {
  conversation: Conversation
  finishedUnseen?: boolean
}[] = [
  {
    conversation: storyChat('working', 'Port the parser', {
      status: 'working',
      statusReason: 'running tools',
      statusSince: since('working', 3),
    }),
  },
  {
    conversation: storyChat(
      'working-unheard',
      'Running since before a reload',
      {
        status: 'working',
      },
    ),
  },
  {
    conversation: storyChat('waiting', 'Watch the release checks', {
      status: 'done',
      waitingOn: { observers: 1, labels: ['checks finish'] },
      statusSince: since('done', 65),
    }),
  },
  {
    conversation: storyChat('approval', 'Clean up old branches', {
      status: 'working',
      needsYou: 'approval',
    }),
  },
  {
    conversation: storyChat('action', 'Fix the sign-in on the phone', {
      status: 'done',
      waitingOn: { observers: 1, labels: ['the phone answers'] },
      needsYou: 'action',
    }),
  },
  {
    conversation: storyChat('input', 'Pick a date format', {
      status: 'done',
      statusReason: 'awaiting answer',
    }),
  },
  {
    conversation: storyChat('limited', 'Translate the release notes', {
      status: 'error',
      statusReason: "The provider's plan reached its usage limit.",
      statusFailure: { code: 'llm.usage_limit' },
    }),
  },
  {
    conversation: storyChat('limit-wait', 'Port the test suite', {
      status: 'error',
      statusReason: "The provider's plan reached its usage limit.",
      statusFailure: { code: 'llm.usage_limit' },
      carriesOn: { untilMs: Date.now() + 3 * 3_600_000, reason: 'limit' },
    }),
  },
  {
    conversation: storyChat('provider-wait', 'Check the nightly build', {
      status: 'error',
      statusReason: 'The provider is overloaded.',
      carriesOn: {
        untilMs: Date.now() + 15 * 60_000,
        reason: 'provider_away',
      },
    }),
  },
  {
    conversation: storyChat('failed', 'Benchmark the cache', {
      status: 'error',
      statusReason: 'model unavailable',
    }),
  },
  {
    conversation: storyChat('done', 'Summarise the meeting notes', {
      status: 'done',
    }),
    finishedUnseen: true,
  },
  { conversation: storyChat('rest', 'Tidy the changelog', { status: 'done' }) },
]
