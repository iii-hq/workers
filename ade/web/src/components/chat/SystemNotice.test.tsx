import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import {
  LastFailureContext,
  type LimitStands,
  LockedAccountContext,
} from '@/lib/limit-card'
import { rememberProviderList } from '@/lib/models-catalog'
import type { SystemMessage } from '@/types/chat'
import { Message } from './Message'
import { SystemNotice } from './SystemNotice'

const html = (message: SystemMessage) =>
  renderToStaticMarkup(<SystemNotice message={message} />)

describe('SystemNotice · working directory', () => {
  const changed: SystemMessage = {
    id: 'wd-1',
    role: 'system',
    kind: 'working-dir',
    tone: 'info',
    content:
      'working directory changed to /work/harness — applies to the messages that follow',
    scope: {
      path: '/work/harness',
      previousPath: '/work',
      cause: 'selected',
    },
    createdAt: 0,
  }

  it('renders as an activity row with the folder trail, not a stripe', () => {
    const out = html(changed)
    expect(out).toContain('data-message-role="working-dir"')
    expect(out).toContain('data-timeline-activity-kind="working-dir"')
    expect(out).toContain('text-workdir')
    // The noun is a separate span so phones can drop it for the folder glyph.
    expect(out).toContain('Working directory </span>changed to')
    expect(out).toContain('/work/harness')
    expect(out).not.toContain('uppercase')
    expect(out).not.toContain('border-l-2')
  })

  it('lays out the before/after scope in the disclosure', () => {
    const out = html(changed)
    expect(out).toContain('Before')
    expect(out).toContain('/work<')
    expect(out).toContain('Now')
    expect(out).toContain('Earlier turns keep the scope they ran in.')
  })

  it('marks a vanished scope with a warning status', () => {
    const out = html({
      ...changed,
      content:
        'working directory /work/tmp is no longer available; this session is now unscoped — applies to the messages that follow',
      scope: { path: null, previousPath: '/work/tmp', cause: 'unavailable' },
    })
    expect(out).toContain('data-working-dir-cause="unavailable"')
    expect(out).toContain('data-status="error"')
    expect(out).toContain('Working directory </span>gone')
    expect(out).toContain('unscoped')
    expect(out).toContain('Working directory unavailable')
  })

  it('is what Message renders for the working-dir kind', () => {
    expect(renderToStaticMarkup(<Message message={changed} />)).toContain(
      'data-message-role="working-dir"',
    )
  })
})

describe('SystemNotice · skill index', () => {
  const updated: SystemMessage = {
    id: 'e_t_1_skills_2',
    role: 'system',
    kind: 'skills',
    tone: 'info',
    content:
      'The available skills have changed.\n<available_skills>\n- **console** — The iii web console.\n</available_skills>',
    skills: {
      available: true,
      entries: [
        { id: 'console', description: 'The iii web console.' },
        {
          id: 'console/injectable-ui',
          description: 'Build worker UI injected into the running console.',
        },
        { id: 'fp', description: '' },
      ],
    },
    createdAt: 0,
  }

  it('collapses to one line with the count, never the raw block', () => {
    const out = html(updated)
    expect(out).toContain('data-message-role="skills"')
    expect(out).toContain('data-timeline-activity-kind="skills"')
    expect(out).toContain('data-skills-count="3"')
    expect(out).toContain('Skills </span>updated · 3 available')
    expect(out).not.toContain('&lt;available_skills&gt;')
    expect(out).not.toContain('supersedes')
    expect(out).not.toContain('uppercase')
  })

  it('lists every skill id with its description in the disclosure', () => {
    const out = html(updated)
    expect(out).toContain('Skill index updated')
    expect(out).toContain('fresh index of 3 skills')
    expect(out).toContain('data-skills-list')
    expect(out).toContain('>console<')
    expect(out).toContain('>console/injectable-ui<')
    expect(out).toContain('Build worker UI injected into the running console.')
    expect(out).toContain('>fp<')
  })

  it('marks withdrawn guidance with a warning status and no list', () => {
    const out = html({
      ...updated,
      tone: 'warn',
      content: 'Skill guidance is no longer available.',
      skills: { available: false, entries: [] },
    })
    expect(out).toContain('data-skills-available="false"')
    expect(out).toContain('data-status="error"')
    expect(out).toContain('Skills </span>unavailable')
    expect(out).toContain('Skill guidance withdrawn')
    expect(out).not.toContain('data-skills-list')
  })

  it('is what Message renders for the skills kind', () => {
    expect(renderToStaticMarkup(<Message message={updated} />)).toContain(
      'data-message-role="skills"',
    )
  })
})

const PREPARING_REASON =
  'OpenCode did not start the turn: This chat is still being prepared. Send the message again in a moment.'

describe('SystemNotice · turn failure', () => {
  const message = (text: string): SystemMessage => ({
    id: 'e_t1_error',
    role: 'system',
    kind: 'turn-failure',
    tone: 'error',
    content: text,
    failure: { summary: text, retryable: false },
    technicalDetails: { code: 'harness_start_failed', detail: text },
    createdAt: 0,
  })

  it('says a message came while the chat was prepared, with no steps', () => {
    const out = html(message(PREPARING_REASON))
    expect(out).toContain('data-failure-category="preparing"')
    expect(out).toContain('data-failure-owner="environment"')
    expect(out).toMatch(/<h3[^>]*>This chat is still being prepared<\/h3>/)
    expect(out).toContain(
      'It wasn’t ready for a message yet. Send your message again in a moment.',
    )
    expect(out).toContain('Temporary')
    expect(out).toContain('data-iii-icon="clock"')
    expect(out).not.toContain('data-step')
    expect(out).not.toContain('What you can do')
    expect(out).toMatch(
      /data-technical-detail="code"[^>]*>harness_start_failed</,
    )
    expect(
      html(message('OpenCode did not start the turn: spawn failed')),
    ).toContain('data-failure-category="unknown"')
  })

  it('adds the provider-declared hint under the steps of a context overflow', () => {
    const overflow: SystemMessage = {
      id: 'e_t3_error',
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content:
        'context/overflow: assembled context requires 5391 tokens but usable budget is 2048',
      technicalDetails: {
        code: 'harness.context_overflow',
        class: 'llm.context_overflow',
        provider: 'llamacpp',
        model: 'ggml-org/gemma-4-12B-it-GGUF:Q8_0',
      },
      createdAt: 0,
    }
    rememberProviderList([
      {
        id: 'llamacpp',
        display_name: 'llama.cpp',
        supports_model_listing: true,
        available: true,
        context_overflow_hint: 'Raise --ctx-size on the server.',
      },
    ])
    try {
      const out = html(overflow)
      expect(out).toContain('data-failure-category="context"')
      expect(out).toContain('data-provider-hint')
      expect(out).toContain('Raise --ctx-size on the server.')
    } finally {
      rememberProviderList([])
    }
    expect(html(overflow)).not.toContain('data-provider-hint')
  })

  it('leads with who has to act for a credentials failure', () => {
    const out = html({
      id: 'e_t1_error',
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content: 'The provider authentication needs attention.',
      failure: { summary: 'The provider authentication needs attention.' },
      nextActions: ['Update the provider credentials in LLM Router settings.'],
      technicalDetails: {
        code: 'router/provider_auth_expired',
        class: 'llm.auth_expired',
        detail: '401 invalid_api_key: Incorrect API key provided',
        provider: 'openai',
        model: 'gpt-5.4',
      },
      createdAt: 0,
    })
    expect(out).toContain('data-message-role="turn-failure"')
    expect(out).toContain('data-failure-category="auth"')
    expect(out).toContain('data-failure-owner="user"')
    expect(out).toContain('OpenAI didn’t accept your API key')
    expect(out).toContain('Action needed')
    expect(out).toContain('The key is wrong, expired or missing.')
    expect(out).toContain('Technical details')
    expect(out).toContain('router/provider_auth_expired')
    expect(out).toContain('Incorrect API key provided')
    expect(out).not.toContain('uppercase')
  })

  it('presents a dropped stream as something that can happen', () => {
    const out = html({
      id: 'e_t2_error',
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content:
        'The provider disconnected before completing the response. A partial response was preserved in this conversation and may be incomplete.',
      failure: {
        summary: 'The provider disconnected before completing the response.',
        retryable: true,
        partialResultAvailable: true,
        recoveryAttempted: 1,
        recoveryMaxAttempts: 1,
      },
      technicalDetails: {
        code: 'router/stream_incomplete',
        class: 'llm.transient',
        detail: 'stream ended without a terminal frame',
        provider: 'zai',
        model: 'glm-5',
      },
      createdAt: 0,
    })
    expect(out).toContain('data-failure-owner="environment"')
    expect(out).toContain('Lost the connection to Z.ai')
    expect(out).toContain('Temporary')
    expect(out).toContain('stopped partway')
    expect(out).toContain('retried automatically 1 of 1 time')
    expect(out).toContain('text-warn')
  })

  it('renders the durable provider-family failure the Console e2e asserts on', () => {
    // Mirrors e2e/provider-family-errors.spec.ts: a permanent rejection whose
    // detail names a billing wall, recorded with the transport code.
    const out = html({
      id: 'e_t4_error',
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content: 'The provider rejected this request.',
      failure: { summary: 'The provider rejected this request.' },
      nextActions: [
        'Review the selected model and provider settings, then try again.',
      ],
      technicalDetails: {
        code: 'invocation_failed',
        class: 'llm.permanent',
        detail: 'openai chat completions: insufficient quota',
        provider: 'openai',
        model: 'gpt-5.4',
      },
      createdAt: 0,
    })
    expect(out).toContain('data-failure-category="billing"')
    expect(out).toContain('data-failure-owner="user"')
    expect(out).toMatch(/<h3[^>]*>Your OpenAI account is out of credit<\/h3>/)
    expect(out).toContain('Action needed')
    // The harness's own words sit with the raw error, under Technical details.
    expect(out).toMatch(
      /data-technical-detail="message"[^>]*>The provider rejected this request\.</,
    )
    expect(out).toMatch(/data-failure-ownership[^>]*>[^<]*no credit left/)
    expect(out.match(/data-step/g)).toHaveLength(1)
    expect(out).toMatch(/data-step[^>]*>Add credit/)
    expect(out).toMatch(/data-technical-detail="code"[^>]*>invocation_failed</)
    expect(out).toMatch(/data-technical-detail="class"[^>]*>llm\.permanent</)
    expect(out).toMatch(
      /data-technical-detail="detail"[^>]*>openai chat completions: insufficient quota</,
    )
    // Collapsed by default; the e2e opens it by clicking the summary.
    expect(out).not.toMatch(/<details[^>]*\sopen/)
  })

  it('classifies a live fallback from its summary alone', () => {
    const out = html({
      id: 'e_t3_error',
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content: 'response failed: harness::send failed — call timed out',
      failure: { summary: 'harness::send failed — call timed out' },
      provisional: true,
      createdAt: 0,
    })
    expect(out).toContain('data-failure-owner="iii"')
    expect(out).toContain('iii failed while running this turn')
    expect(out).toContain('iii issue')
  })
})

describe('SystemNotice · one-line notices', () => {
  it('splits an authored "headline — detail" notice on a tinted row', () => {
    const out = html({
      id: 'n-1',
      role: 'system',
      content: 'could not attach spec.pdf — file exceeds the 20 MB limit',
      tone: 'warn',
      createdAt: 0,
    })
    expect(out).toContain('data-message-role="system-notice"')
    expect(out).toContain('data-message-tone="warn"')
    expect(out).toContain('bg-warn-muted')
    expect(out).toContain('Could not attach spec.pdf')
    expect(out).toContain('file exceeds the 20 MB limit')
    expect(out).not.toContain('uppercase')
    expect(out).not.toContain('border-l-2')
  })

  it('renders an operational error as a status row, not a diagnosis card', () => {
    const out = html({
      id: 'n-2',
      role: 'system',
      kind: 'notice',
      content: 'could not remove the observer — observer not found',
      tone: 'error',
      createdAt: 0,
    })
    expect(out).toContain('data-message-role="system-notice"')
    expect(out).toContain('bg-alert-muted')
    expect(out).not.toContain('data-message-role="turn-failure"')
  })

  it('keeps slash commands as authored in the headline', () => {
    const out = html({
      id: 'n-3',
      role: 'system',
      content: '/compact not supported by this backend.',
      tone: 'error',
      createdAt: 0,
    })
    expect(out).toContain('/compact not supported by this backend.')
  })
})

describe('SystemNotice · a Claude Code usage limit', () => {
  const limit: SystemMessage = {
    id: 'e_limit',
    role: 'system',
    kind: 'turn-failure',
    tone: 'error',
    content: 'Claude Code usage limit reached.',
    failure: {
      summary: 'Claude Code usage limit reached.',
      usageLimit: { window: 'five_hour', resetsAtMs: 1, account: 'personal' },
    },
    technicalDetails: { code: 'llm.usage_limit', provider: 'claude-code' },
    createdAt: 0,
  }

  it('points at the limit card in the conversation', () => {
    const out = html(limit)
    expect(out).toContain(
      'Switch accounts from the card above the composer, or wait for the reset.',
    )
  })

  it('is no failure that needs anybody while its chat carries on by itself', () => {
    expectCalm(inChat(limit.id, 'waits'), 'The chat carries on by itself')
  })

  it('asks for nothing any more once its limit is back, or behind the chat', () => {
    expectCalm(inChat(limit.id, 'back'), 'The limit is back')
    expectCalm(inChat(limit.id, 'past'), 'The chat has tried again since.')
    // Answered since, or refused again: the later failure is the one that counts.
    expectCalm(inChat(null, 'holds'), 'The chat has tried again since.')
    expectCalm(
      inChat('a later one', 'holds'),
      'The chat has tried again since.',
    )
  })

  it('asks for the person while its chat stands at it, and any other failure always does', () => {
    expect(inChat(limit.id, 'holds')).toBe(html(limit))
    const key: SystemMessage = {
      ...limit,
      failure: { summary: 'Invalid API key' },
      technicalDetails: { code: 'router/provider_auth_expired' },
    }
    expect(inChat(null, 'holds', key)).toBe(html(key))
  })

  // Prevents: "Wait a minute, then try again" right above the line that says when the
  // harness does.
  it('asks for nothing where the harness tries again by itself', () => {
    const away: SystemMessage = {
      ...limit,
      id: 'away',
      content: 'The provider is down',
      failure: { summary: 'The provider is down' },
      technicalDetails: { code: 'router/provider_unavailable' },
    }
    const calm = inChat('away', 'tries', away)
    expect(calm).toContain('iii tries again by itself.')
    expect(calm).not.toContain('text-warn')
    expect(calm).not.toContain('Temporary')
    // An earlier one says what it always did.
    expect(inChat('later', 'tries', away)).toBe(html(away))
    expect(html(away)).toContain('Temporary')
    // iii's own part was away: nobody has to fix that first.
    const own: SystemMessage = {
      ...away,
      content: 'No queue',
      failure: { summary: 'No queue', retryable: true },
      technicalDetails: { code: 'harness.enqueue_failed' },
    }
    expect(html(own)).toContain('Safe to try again once')
    expect(inChat('away', 'tries', own)).not.toContain('Safe to try again')
  })

  const inChat = (
    id: string | null,
    stands: LimitStands,
    message: SystemMessage = limit,
  ) =>
    renderToStaticMarkup(
      <LastFailureContext.Provider value={{ id, stands }}>
        <SystemNotice message={message} />
      </LastFailureContext.Provider>,
    )
  const expectCalm = (out: string, words: string) => {
    expect(out).toContain(words)
    expect(out).not.toContain('Action needed')
    expect(out).not.toContain('Switch accounts')
    expect(out).not.toContain('text-alert')
  }

  const inLocked = (
    locked: 'side-chat' | 'sub-agent',
    message: SystemMessage = limit,
  ) =>
    renderToStaticMarkup(
      <LockedAccountContext.Provider value={locked}>
        <SystemNotice message={message} />
      </LockedAccountContext.Provider>,
    )

  it("keeps a side chat on its account, as the side chat's card does", () => {
    const out = inLocked('side-chat')
    expect(out).toContain('Wait until the limit resets, then try again.')
    expect(out).toContain(
      'This side chat stays on its account so it keeps the conversation&#x27;s cache.',
    )
    expect(out).not.toContain('Another account')
  })

  it("keeps a sub-agent on its conversation's account, in its own words", () => {
    const out = inLocked('sub-agent')
    expect(out).toContain('Wait until the limit resets, then try again.')
    expect(out).toContain(
      'This sub-agent stays on its conversation&#x27;s account.',
    )
    expect(out).not.toContain('side chat')
    expect(out).not.toContain('Another account')
  })

  it('sends a locked conversation whose account was removed back to the main one', () => {
    const removed: SystemMessage = {
      ...limit,
      id: 'e_gone',
      content: 'unknown Claude Code account "old-team"',
      failure: { summary: 'Unknown account.', unknownAccount: 'old-team' },
      technicalDetails: { code: 'harness.unknown_account' },
    }
    expect(inLocked('side-chat', removed)).toContain(
      'Its account was removed from tmux, and a side chat keeps its conversation&#x27;s account. Continue in the main conversation.',
    )
    const sub = inLocked('sub-agent', removed)
    expect(sub).toContain(
      'Its account was removed from tmux. Continue in the main conversation.',
    )
    expect(sub).not.toContain('Choose another account')
    // The main conversation keeps its words.
    expect(html(removed)).toContain(
      'Choose another account from the card above the composer, or in Conversation details.',
    )
  })
})
