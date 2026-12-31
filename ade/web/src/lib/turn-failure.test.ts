import { describe, expect, it } from 'vitest'
import type { SystemNoticeFailure } from '@/types/chat'
import {
  categorizeTurnFailure,
  classifyTurnFailure,
  SEND_FAILED_CODE,
} from './turn-failure'

const PREPARING_REASON =
  'OpenCode did not start the turn: This chat is still being prepared. Send the message again in a moment.'

describe('categorizeTurnFailure', () => {
  it('reads a turn refused while the chat is prepared from the code and the sentence at a line end', () => {
    expect(
      categorizeTurnFailure({
        code: 'harness_start_failed',
        text: PREPARING_REASON,
      }),
    ).toBe('preparing')
    expect(
      categorizeTurnFailure({
        code: 'harness_start_failed',
        text: `${PREPARING_REASON}\nOpenCode did not start the turn`,
      }),
    ).toBe('preparing')
    expect(
      categorizeTurnFailure({
        code: 'harness_start_failed',
        text: 'OpenCode did not start the turn: spawn failed',
      }),
    ).toBe('unknown')
    expect(
      categorizeTurnFailure({
        code: 'harness_start_failed',
        text: `${PREPARING_REASON} (exit 1)`,
      }),
    ).toBe('unknown')
    expect(
      categorizeTurnFailure({ code: 'acp/other', text: PREPARING_REASON }),
    ).toBe('unknown')
  })

  it('reads expired credentials from the harness class or router code', () => {
    expect(
      categorizeTurnFailure({
        code: 'llm.auth_expired',
        class: 'llm.auth_expired',
        text: 'upstream 401',
      }),
    ).toBe('auth')
    expect(
      categorizeTurnFailure({
        code: 'router/provider_auth_expired',
        text: 'Authentication for provider "openai" needs attention.',
      }),
    ).toBe('auth')
  })

  it('reads a billing wall out of a generic permanent rejection', () => {
    expect(
      categorizeTurnFailure({
        code: 'router/provider_rejected',
        class: 'llm.permanent',
        text: 'openai responses: credit balance exhausted',
      }),
    ).toBe('billing')
    expect(
      categorizeTurnFailure({
        code: 'llm.permanent',
        class: 'llm.permanent',
        text: 'anthropic messages: 400 invalid_request_error: Your credit balance is too low to access the Anthropic API.',
      }),
    ).toBe('billing')
  })

  it('treats a quota 429 as billing, not as a rate limit', () => {
    expect(
      categorizeTurnFailure({
        code: 'router/provider_rate_limited',
        class: 'llm.rate_limited',
        text: 'insufficient_quota: You exceeded your current quota, please check your plan and billing details.',
      }),
    ).toBe('billing')
    expect(
      categorizeTurnFailure({
        code: 'router/provider_rate_limited',
        class: 'llm.rate_limited',
        text: 'Provider "openai" is busy right now.',
      }),
    ).toBe('rate-limit')
  })

  it('maps stream and transient codes to a dropped connection', () => {
    expect(
      categorizeTurnFailure({ code: 'router/stream_incomplete', text: '' }),
    ).toBe('connection')
    expect(
      categorizeTurnFailure({
        code: 'llm.transient',
        class: 'llm.transient',
        text: 'stream ended without a terminal frame',
      }),
    ).toBe('connection')
    expect(
      categorizeTurnFailure({
        code: 'router/provider_unavailable',
        text: 'provider zai unavailable',
      }),
    ).toBe('connection')
  })

  it('maps router setup codes to configuration and overflow to context', () => {
    expect(
      categorizeTurnFailure({ code: 'router/not_configured', text: '' }),
    ).toBe('configuration')
    expect(
      categorizeTurnFailure({ code: 'router/no_provider_for_model', text: '' }),
    ).toBe('configuration')
    expect(
      categorizeTurnFailure({ code: 'router/context_overflow', text: '' }),
    ).toBe('context')
    expect(
      categorizeTurnFailure({
        class: 'llm.context_overflow',
        text: 'prompt is too long',
      }),
    ).toBe('context')
  })

  it('blames iii for harness-internal codes and kickoff failures', () => {
    expect(
      categorizeTurnFailure({
        code: 'harness.turn_internal',
        text: 'state::put_turn failed',
      }),
    ).toBe('internal')
    expect(
      categorizeTurnFailure({
        text: 'response failed: harness::send failed — call timed out',
      }),
    ).toBe('internal')
  })

  it('recognises the console send failure code', () => {
    expect(
      categorizeTurnFailure({
        code: SEND_FAILED_CODE,
        text: 'send failed — socket closed',
      }),
    ).toBe('send')
  })

  it('falls back to unknown when nothing identifies the cause', () => {
    expect(
      categorizeTurnFailure({ text: 'The response could not be completed.' }),
    ).toBe('unknown')
  })
})

describe('classifyTurnFailure', () => {
  it('says the chat is still being prepared, as temporary, with no steps', () => {
    expect(
      classifyTurnFailure({
        content: PREPARING_REASON,
        failure: { summary: PREPARING_REASON, retryable: false },
        technicalDetails: {
          code: 'harness_start_failed',
          detail: PREPARING_REASON,
        },
        nextActions: ['Retry the turn.'],
      }),
    ).toMatchObject({
      category: 'preparing',
      owner: 'environment',
      ownerLabel: 'Temporary',
      title: 'This chat is still being prepared',
      ownership:
        'It wasn’t ready for a message yet. Send your message again in a moment.',
      actions: [],
    })
  })

  it('names the owner and the provider in plain words for a credentials failure', () => {
    const presentation = classifyTurnFailure({
      content: 'The provider authentication needs attention.',
      technicalDetails: {
        code: 'router/provider_auth_expired',
        class: 'llm.auth_expired',
        detail: '401 invalid_api_key',
        provider: 'openai',
        model: 'gpt-5.4',
      },
      nextActions: ['Update the provider credentials in LLM Router settings.'],
    })
    expect(presentation.category).toBe('auth')
    expect(presentation.owner).toBe('user')
    expect(presentation.ownerLabel).toBe('Action needed')
    expect(presentation.title).toBe('openai didn’t accept your API key')
    expect(presentation.ownership).toContain('key is wrong, expired or missing')
    // Console steps are more specific than the harness's generic advice here.
    expect(presentation.actions[0]).toContain('openai')
    expect(presentation.actions[0]).toContain('Configure provider')
  })

  it('uses the provider name people know when the console passes one', () => {
    const presentation = classifyTurnFailure(
      {
        content: 'The provider temporarily failed while generating a response.',
        technicalDetails: {
          code: 'router/provider_transient',
          class: 'llm.transient',
          detail:
            'openai fetch failed: error sending request for url (https://api.openai.com/v1/responses): client error (Connect): dns error: failed to lookup address information: nodename nor servname provided, or not known',
          provider: 'openai',
        },
        nextActions: ['Retry the turn in a moment.'],
      },
      { providerName: 'OpenAI' },
    )
    // A DNS failure is the user's network, and the copy says so plainly.
    expect(presentation.title).toBe('Couldn’t reach OpenAI')
    expect(presentation.ownerLabel).toBe('Temporary')
    expect(presentation.ownership).toContain('couldn’t connect')
    expect(presentation.actions[0]).toContain('connection')
  })

  it('explains a dropped stream in plain words', () => {
    const presentation = classifyTurnFailure({
      content: 'The provider disconnected before completing the response.',
      failure: {
        summary: 'The provider disconnected before completing the response.',
      },
      technicalDetails: {
        code: 'router/stream_incomplete',
        class: 'llm.transient',
        detail: 'stream ended without a terminal frame',
        provider: 'zai',
      },
      nextActions: ['Retry the turn to continue.'],
    })
    expect(presentation.category).toBe('connection')
    expect(presentation.owner).toBe('environment')
    expect(presentation.ownerLabel).toBe('Temporary')
    expect(presentation.title).toBe('Lost the connection to zai')
    expect(presentation.ownership).toContain('connection dropped')
    expect(presentation.actions[0]).toBe(
      'Try again; what was already written is kept.',
    )
  })

  it('points a router stream time limit at the setting, not at a rejection', () => {
    const presentation = classifyTurnFailure(
      {
        content: 'The response ran past the LLM Router stream time limit.',
        failure: {
          summary: 'The response ran past the LLM Router stream time limit.',
        },
        technicalDetails: {
          code: 'router/stream_timeout',
          class: 'llm.permanent',
          detail:
            'router stream_timeout_ms (1500000ms) elapsed before provider openai-codex finished',
          provider: 'openai-codex',
        },
        nextActions: ['Raise the stream timeout.'],
      },
      { providerName: 'OpenAI Codex' },
    )
    expect(presentation.category).toBe('configuration')
    expect(presentation.owner).toBe('user')
    expect(presentation.title).toBe('The reply ran past the stream time limit')
    expect(presentation.ownership).toContain('LLM Router')
    expect(presentation.actions).toEqual(['Raise the stream timeout.'])
  })

  it('describes a billing wall as the provider account, not iii', () => {
    const presentation = classifyTurnFailure({
      content: 'The provider rejected this request.',
      technicalDetails: {
        code: 'router/provider_rejected',
        class: 'llm.permanent',
        detail: 'Your credit balance is too low to access the Anthropic API.',
        provider: 'anthropic',
      },
      nextActions: [
        'Review the selected model and provider settings, then try again.',
      ],
    })
    expect(presentation.category).toBe('billing')
    expect(presentation.title).toBe('Your anthropic account is out of credit')
    expect(presentation.ownership).toContain('no credit left')
    expect(presentation.actions[0]).toMatch(/Add credit/)
  })

  it.each([
    ['harness.pre_turn_denied', 'pre_turn hook denied: No releases on Friday.'],
    [
      'harness.pre_generate_denied',
      'pre_generate hook denied: No releases on Friday.',
    ],
  ])('says a hook stopped the turn, in its own words (%s)', (code, detail) => {
    const presentation = classifyTurnFailure({
      content: detail,
      technicalDetails: { code, detail },
      nextActions: ['Inspect the failure details.'],
    })
    expect(presentation.category).toBe('refused')
    expect(presentation.owner).toBe('user')
    expect(presentation.title).toBe('A hook stopped this turn')
    expect(presentation.ownership).toBe('No releases on Friday.')
    expect(presentation.actions).toEqual([
      'Your message stays in this chat, so the hook is asked about it again. Change or repair the hook, or start a new chat.',
    ])
  })

  it('says what a hook left standing when it ended the turn after its calls', () => {
    const detail = 'post_call_batch hook denied: Budget spent.'
    const presentation = classifyTurnFailure({
      content: detail,
      technicalDetails: { code: 'harness.post_call_batch_denied', detail },
    })
    expect(presentation.title).toBe('A hook stopped this turn')
    expect(presentation.ownership).toBe('Budget spent.')
    expect(presentation.actions).toEqual([
      'What the agent did so far stays. Send a message to go on, or change the hook first.',
    ])
  })

  it('says so when a hook gave no reason', () => {
    const presentation = classifyTurnFailure({
      content: 'The turn failed.',
      technicalDetails: {
        code: 'harness.pre_turn_denied',
        detail: 'pre_turn hook denied: denied by hook',
      },
    })
    expect(presentation.ownership).toBe('It gave no reason.')
  })

  it('owns internal failures as iii errors', () => {
    const presentation = classifyTurnFailure({
      content: 'turn failed',
      technicalDetails: {
        code: 'harness.turn_internal',
        detail: 'store unavailable',
      },
    })
    expect(presentation.owner).toBe('iii')
    expect(presentation.ownerLabel).toBe('iii issue')
    expect(presentation.title).toBe('iii failed while running this turn')
  })
})

describe('model-switch context overflow', () => {
  it.each(['llm.permanent', 'llm.context_overflow'])(
    'classifies assembly overflow as context even with class %s',
    (klass) => {
      const presentation = classifyTurnFailure({
        content:
          'context/overflow: assembled context requires 213917 tokens but usable budget is 124000',
        technicalDetails: {
          code: 'harness.context_overflow',
          class: klass,
          provider: 'openai-codex',
          model: 'codex/gpt-5.6-sol',
        },
        nextActions: [
          'Inspect the failure details.',
          'Retry only after correcting the dependency or request.',
        ],
      })
      expect(presentation.category).toBe('context')
      expect(presentation.ownerLabel).toBe('Action needed')
      expect(presentation.title).toBe(
        'This conversation is too long for the model',
      )
      expect(presentation.actions.join(' ')).toContain('/compact')
      expect(presentation.actions.join(' ')).toContain('new conversation')
      expect(presentation.actions).not.toContain('Inspect the failure details.')
    },
  )

  it('carries the provider-declared hint only on a context failure', () => {
    const overflow = {
      content:
        'context/overflow: assembled context requires 5391 tokens but usable budget is 2048',
      technicalDetails: {
        code: 'harness.context_overflow',
        class: 'llm.context_overflow',
        provider: 'llamacpp',
      },
    }
    const hint = 'Raise --ctx-size on the server.'
    const withHint = classifyTurnFailure(overflow, { providerHint: hint })
    expect(withHint.providerNote).toBe(hint)
    // The generic steps stay as they are; the hint is an add-on.
    expect(withHint.actions[0]).toContain('/compact')
    expect(withHint.actions.join(' ')).not.toContain(hint)
    expect(classifyTurnFailure(overflow).providerNote).toBeUndefined()
    expect(
      classifyTurnFailure(overflow, { providerHint: '   ' }).providerNote,
    ).toBeUndefined()

    const auth = classifyTurnFailure(
      {
        content: 'The provider authentication needs attention.',
        technicalDetails: {
          code: 'router/provider_auth_expired',
          class: 'llm.auth_expired',
          provider: 'llamacpp',
        },
      },
      { providerHint: hint },
    )
    expect(auth.providerNote).toBeUndefined()
  })

  it('does not reinterpret an unrelated internal failure that mentions context', () => {
    expect(
      categorizeTurnFailure({
        code: 'harness.turn_internal',
        text: 'context/overflow appeared in a dependency log',
      }),
    ).toBe('internal')
  })
})

describe('Claude Code account failures (chat-projects D147)', () => {
  it("reads llm.usage_limit as the account's limit, never as billing", () => {
    // The billing pattern matches "usage limit"; the code wins.
    expect(
      categorizeTurnFailure({
        code: 'llm.usage_limit',
        class: 'llm.usage_limit',
        text: 'Claude AI usage limit reached|1764000000',
      }),
    ).toBe('usage-limit')
    expect(
      categorizeTurnFailure({
        code: 'router/provider_rejected',
        class: 'llm.usage_limit',
        text: 'usage limit',
      }),
    ).toBe('usage-limit')
    expect(
      categorizeTurnFailure({ text: 'usage limit', usageLimit: true }),
    ).toBe('usage-limit')
    // Without the code, a provider's "usage limit" text stays billing.
    expect(
      categorizeTurnFailure({ code: 'llm.permanent', text: 'usage limit' }),
    ).toBe('billing')
  })

  it("reads a removed account as the user's, not as iii's", () => {
    expect(
      categorizeTurnFailure({
        code: 'harness.unknown_account',
        text: 'unknown Claude Code account "old-team"',
      }),
    ).toBe('account')
  })

  it('points at the limit card above the composer', () => {
    const presentation = classifyTurnFailure({
      content: 'Claude AI usage limit reached',
      technicalDetails: { code: 'llm.usage_limit', class: 'llm.usage_limit' },
      failure: {
        usageLimit: { window: 'five_hour', resetsAtMs: 1, account: 'personal' },
      },
      nextActions: ['Retry the turn later.'],
    })
    expect(presentation.category).toBe('usage-limit')
    expect(presentation.owner).toBe('user')
    expect(presentation.title).toBe(
      'This Claude Code account reached its usage limit',
    )
    // Still true once the turn ran again in another account.
    expect(presentation.actions).toEqual([
      'Switch accounts from the card above the composer, or wait for the reset.',
    ])
    const gone = classifyTurnFailure({
      content: 'unknown account',
      technicalDetails: { code: 'harness.unknown_account' },
      failure: { unknownAccount: 'old-team' },
    })
    expect(gone.category).toBe('account')
    expect(gone.title).toBe('This conversation’s Claude Code account is gone')
  })

  const limit = {
    content: 'Claude AI usage limit reached',
    technicalDetails: { code: 'llm.usage_limit' },
    failure: {
      usageLimit: {
        window: 'week' as const,
        resetsAtMs: 1,
        account: 'personal',
      },
    },
  }
  const removed = {
    content: 'unknown account',
    technicalDetails: { code: 'harness.unknown_account' },
    failure: { unknownAccount: 'old-team' },
  }

  it("offers no other account in a side chat, whose card doesn't", () => {
    expect(
      classifyTurnFailure(limit, { lockedAccount: 'side-chat' }).actions,
    ).toEqual([
      'Wait until the limit resets, then try again.',
      "This side chat stays on its account so it keeps the conversation's cache.",
    ])
    expect(
      classifyTurnFailure(removed, { lockedAccount: 'side-chat' }).actions,
    ).toEqual([
      "Its account was removed from tmux, and a side chat keeps its conversation's account. Continue in the main conversation.",
    ])
  })

  it("keeps a sub-agent on its conversation's account, in its own words", () => {
    expect(
      classifyTurnFailure(limit, { lockedAccount: 'sub-agent' }).actions,
    ).toEqual([
      'Wait until the limit resets, then try again.',
      "This sub-agent stays on its conversation's account.",
    ])
    expect(
      classifyTurnFailure(removed, { lockedAccount: 'sub-agent' }).actions,
    ).toEqual([
      'Its account was removed from tmux. Continue in the main conversation.',
    ])
    // Neither: the main conversation's steps.
    expect(
      classifyTurnFailure(removed, { lockedAccount: null }).actions,
    ).toEqual([
      'Choose another account from the card above the composer, or in Conversation details.',
    ])
  })
})

describe('usage limits by provider (D147)', () => {
  const resetsAtMs = Date.UTC(2026, 11, 2, 16, 40)
  const limitOn = (
    provider: string,
    usage: Partial<NonNullable<SystemNoticeFailure['usageLimit']>> = {},
  ) => ({
    content: 'This account reached its usage limit.',
    technicalDetails: {
      code: 'llm.usage_limit',
      class: 'llm.rate_limited',
      provider,
    },
    failure: {
      usageLimit: { window: null, resetsAtMs, account: null, ...usage },
    },
    nextActions: ['Continue on another Claude Code account.'],
  })

  it('keeps the Claude Code copy for a claude-code failure', () => {
    const presentation = classifyTurnFailure(limitOn('claude-code'), {
      providerName: 'Claude Code',
    })
    expect(presentation.title).toBe(
      'This Claude Code account reached its usage limit',
    )
    expect(presentation.ownership).toBe(
      'No more messages until the limit resets.',
    )
    expect(presentation.actions).toEqual([
      'Switch accounts from the card above the composer, or wait for the reset.',
    ])
  })

  it('names another provider and offers its reset or another provider, never an account', () => {
    const presentation = classifyTurnFailure(limitOn('antigravity'), {
      providerName: 'Antigravity',
    })
    expect(presentation.category).toBe('usage-limit')
    expect(presentation.owner).toBe('user')
    expect(presentation.title).toBe('Antigravity reached its usage limit')
    expect(presentation.ownership).toBe(
      'No more messages until the plan’s limit resets.',
    )
    // No clock time in the step: nothing draws the card again once the reset passes.
    expect(presentation.actions).toEqual([
      'Wait for the reset, or switch to another provider.',
    ])
    expect(presentation.actions.join(' ')).not.toMatch(/account/i)

    // A sub-agent keeps its model, so waiting is all it can do.
    expect(
      classifyTurnFailure(limitOn('antigravity'), {
        lockedAccount: 'sub-agent',
      }).actions,
    ).toEqual(['Wait until the limit resets, then try again.'])
    // Without a display name the id stands in; the window names the limit.
    expect(
      classifyTurnFailure(limitOn('antigravity', { window: 'week' })).title,
    ).toBe('antigravity reached its weekly limit')
  })

  it('says authorization, not API key, for a subscription sign-in', () => {
    const presentation = classifyTurnFailure(
      {
        content: 'The provider authentication needs attention.',
        technicalDetails: {
          code: 'router/provider_auth_expired',
          class: 'llm.auth_expired',
          provider: 'openai-codex',
        },
      },
      { providerName: 'Codex' },
    )
    expect(presentation.category).toBe('auth')
    expect(presentation.title).toBe('Codex didn’t accept the authorization')
    expect(presentation.actions.join(' ')).toMatch(/Sign in/)
    expect(`${presentation.title} ${presentation.ownership}`).not.toMatch(
      /API key/,
    )
  })
})

describe('provider unavailable after retries', () => {
  it('says the chat stayed on its provider and offers another model', () => {
    const presentation = classifyTurnFailure(
      {
        content: 'provider openai-codex unavailable',
        technicalDetails: {
          code: 'router/provider_unavailable',
          provider: 'openai-codex',
        },
      },
      { providerName: 'Codex' },
    )
    expect(presentation.title).toBe('Codex is down right now')
    expect(presentation.ownership).toContain(
      'nothing was sent to another provider',
    )
    expect(presentation.actions.join(' ')).toContain('pick another model')
  })
})
