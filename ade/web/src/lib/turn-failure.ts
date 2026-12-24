/**
 * Diagnosis for a turn the provider or iii could not finish.
 *
 * The harness records a failed turn as an `error` custom entry with a stable
 * `code` (`router/provider_auth_expired`, `router/stream_incomplete`, …), a
 * coarse `class` (`llm.transient`, `llm.permanent`, …), the provider's own
 * words in `detail`, and a public `summary`. Those facts are precise about
 * WHAT happened but say nothing about WHO has to act — and that is the one
 * thing a reader needs first: is this my key, my account, a flaky network, or
 * a bug in iii? This module turns the record into that answer.
 *
 * Billing walls are the awkward case: providers report an exhausted balance
 * as a generic permanent rejection (or as a 429 that is not really a rate
 * limit), so only the detail text names the cause. The provider's words
 * therefore win over the transport's class when they are unambiguous.
 */

import { CLAUDE_CODE_PROVIDER } from '@/lib/backend/claude-accounts'
import {
  LIMIT_WAIT_STEP,
  type LockedAccount,
  limitTitle,
  lockedAccountRemoved,
  SIDE_CHAT_LIMIT_STEP,
  SUB_AGENT_LIMIT_HINT,
} from '@/lib/claude-accounts-words'
import type { SystemMessage, SystemNoticeFailure } from '@/types/chat'

export type TurnFailureCategory =
  | 'auth'
  | 'usage-limit'
  | 'account'
  | 'billing'
  | 'configuration'
  | 'context'
  | 'rate-limit'
  | 'connection'
  | 'rejected'
  | 'send'
  | 'preparing'
  | 'refused'
  | 'internal'
  | 'unknown'

/**
 * Who has to act. `user`: the provider account, key, or console setup needs a
 * change. `environment`: nobody did anything wrong — networks and provider
 * APIs hiccup, retrying is the fix. `iii`: the engine or the harness failed.
 */
export type TurnFailureOwner = 'user' | 'environment' | 'iii'

export interface TurnFailurePresentation {
  category: TurnFailureCategory
  owner: TurnFailureOwner
  /** Short chip copy naming the owner. */
  ownerLabel: string
  title: string
  /** One or two sentences saying whose problem this is, in plain words. */
  ownership: string
  /** Remediation steps, most useful first. */
  actions: string[]
  /**
   * Provider-declared guidance for a context overflow (`context_overflow_hint`
   * on `router::provider::list`), shown under the steps. Only set for the
   * `context` category.
   */
  providerNote?: string
}

/** Technical-details code the console stamps on a send the engine never accepted. */
export const SEND_FAILED_CODE = 'console.send_failed'
/** The harness kickoff failure prefix the real backend surfaces as a stop reason. */
export const KICKOFF_FAILED_PREFIX = 'harness::send failed'
/** A plan's usage limit (chat-projects D147; Claude Code's or another provider's): its own card, not billing. */
export const USAGE_LIMIT_FAILURE_CODE = 'llm.usage_limit'
/** A conversation pinned to a Claude Code account that was removed. */
export const UNKNOWN_ACCOUNT_FAILURE_CODE = 'harness.unknown_account'
/** The harness's notice code for a turn its agent never started. */
export const HARNESS_START_FAILED_CODE = 'harness_start_failed'

// acp-client's `PREPARING` (acp-client/src/runtime.rs), at the end of the harness's reason: change both together.
const PREPARING_PATTERN =
  /This chat is still being prepared\. Send the message again in a moment\.$/m

const BILLING_PATTERN =
  /insufficient[_ ]quota|credit[_ ]balance|credits?\b[^.]{0,40}\b(?:exhausted|too low|depleted|remaining)|exceeded your (?:current )?quota|quota exceeded|\bbilling\b|payment (?:required|method)|hard limit|spending (?:limit|cap)|out of credits|\b402\b|top up|purchase (?:credits|more)|usage limit/i

const AUTH_PATTERN =
  /invalid[_ ]?(?:api[_ ]?)?key|incorrect api key|api[_ ]key (?:is |was )?(?:invalid|missing|not found|revoked|expired)|no api key|authentication|unauthori[sz]ed|permission[_ ]error|permission denied|x-api-key|\b401\b|\b403\b|forbidden|(?:token|credential)s? (?:has |have )?(?:expired|invalid)|not authenticated|auth[_ ]expired/i

const RATE_LIMIT_PATTERN =
  /rate[_ ]?limit|too many requests|\b429\b|throttl|at capacity/i

const CONTEXT_PATTERN =
  /context[_ ](?:window|length|overflow)|too many tokens|maximum context|(?:prompt|input) is too long|\b413\b|token limit/i

const CONNECTION_PATTERN =
  /without a terminal frame|connection (?:reset|refused|closed|lost|error|aborted)|\becon\w+|etimedout|timed? ?out|socket hang up|network|unreachable|disconnect|\beof\b|broken pipe|overloaded|\b50[234]\b|\b529\b|bad gateway|service unavailable|upstream|stream (?:ended|closed|incomplete|idle|setup)/i

const CONFIGURATION_CODES = new Set([
  'router/not_configured',
  'router/unknown_provider',
  'router/no_provider_for_model',
  'router/ambiguous_model',
  'router/structured_output_unsupported',
  'router/invalid_request',
  'router/stream_timeout',
])

const CONNECTION_CODES = new Set([
  'router/stream_setup_failed',
  'router/stream_idle_timeout',
  'router/stream_incomplete',
  'router/provider_unavailable',
  'router/provider_transient',
])

const RATE_LIMIT_CODES = new Set([
  'router/provider_rate_limited',
  'router/capacity_exceeded',
])

/** A hook ended the turn after its calls ran: what they did stays done. */
const CALL_BATCH_DENIED_CODE = 'harness.post_call_batch_denied'
/** A hook of the person's own setup refused to let the turn go on. */
const REFUSED_CODES = new Set([
  'harness.pre_turn_denied',
  'harness.pre_generate_denied',
  CALL_BATCH_DENIED_CODE,
])
/** What the harness puts before the hook's own reason. */
const REFUSED_PREFIX =
  /^(?:pre_turn|pre_generate|post_call_batch) hook denied:\s*/

const INTERNAL_CODES = new Set(['router/request_in_progress'])

export function categorizeTurnFailure(input: {
  code?: string
  class?: string
  text: string
  /** The failure's details say `usage_limit` (D147). */
  usageLimit?: boolean
}): TurnFailureCategory {
  const code = input.code ?? ''
  const klass = input.class ?? ''
  const text = input.text

  if (code === SEND_FAILED_CODE) return 'send'
  if (code === HARNESS_START_FAILED_CODE && PREPARING_PATTERN.test(text)) {
    return 'preparing'
  }
  // Keyed on the harness's code, before the billing pattern (whose "usage
  // limit" would read a Claude Code plan's limit as a credit balance) and
  // before the `harness.*` codes read as iii's own failures.
  if (
    code === USAGE_LIMIT_FAILURE_CODE ||
    klass === USAGE_LIMIT_FAILURE_CODE ||
    input.usageLimit
  ) {
    return 'usage-limit'
  }
  if (code === UNKNOWN_ACCOUNT_FAILURE_CODE) return 'account'
  // Assembly overflows are context failures, including older llm.permanent records.
  if (code === 'harness.context_overflow') return 'context'
  // Before the `harness.*` codes read as iii's own failures.
  if (REFUSED_CODES.has(code)) return 'refused'
  if (
    code.startsWith('harness.') ||
    INTERNAL_CODES.has(code) ||
    text.includes(KICKOFF_FAILED_PREFIX)
  ) {
    return 'internal'
  }
  // The provider's own words win over the transport's coarse class: a billing
  // wall arrives as a generic permanent rejection (or a 429 that is really a
  // quota), and only the detail names the cause.
  if (BILLING_PATTERN.test(text)) return 'billing'
  if (
    klass === 'llm.auth_expired' ||
    code === 'router/provider_auth_expired' ||
    AUTH_PATTERN.test(text)
  ) {
    return 'auth'
  }
  if (CONFIGURATION_CODES.has(code)) return 'configuration'
  if (code === 'router/context_overflow') return 'context'
  if (RATE_LIMIT_CODES.has(code)) return 'rate-limit'
  if (CONNECTION_CODES.has(code)) return 'connection'
  if (code === 'router/provider_rejected') return 'rejected'
  switch (klass) {
    case 'llm.context_overflow':
      return 'context'
    case 'llm.rate_limited':
      return 'rate-limit'
    case 'llm.transient':
      return 'connection'
    case 'llm.permanent':
      return 'rejected'
  }
  if (CONTEXT_PATTERN.test(text)) return 'context'
  if (RATE_LIMIT_PATTERN.test(text)) return 'rate-limit'
  if (CONNECTION_PATTERN.test(text)) return 'connection'
  return 'unknown'
}

const OWNER_BY_CATEGORY: Record<TurnFailureCategory, TurnFailureOwner> = {
  auth: 'user',
  'usage-limit': 'user',
  account: 'user',
  billing: 'user',
  configuration: 'user',
  context: 'user',
  rejected: 'user',
  'rate-limit': 'environment',
  connection: 'environment',
  send: 'environment',
  preparing: 'environment',
  refused: 'user',
  internal: 'iii',
  unknown: 'environment',
}

const OWNER_LABEL: Record<TurnFailureOwner, string> = {
  user: 'Action needed',
  environment: 'Temporary',
  iii: 'iii issue',
}

/**
 * The connection never opened: DNS, refused, no route. On a laptop that is
 * nearly always the user's network (offline, VPN, captive portal), not the
 * provider, so the copy points there first.
 */
const UNREACHABLE_PATTERN =
  /dns error|failed to lookup|nodename nor servname|name or service not known|getaddrinfo|enotfound|eai_again|connection refused|econnrefused|network is unreachable|no route to host|client error \(connect\)/i

/** Every sentence below names the provider the way people do: `OpenAI`. */
interface Copy {
  title: string
  ownership: string
  actions: string[]
}

/**
 * Providers people sign in to with a subscription (Claude Code, Codex,
 * Copilot, Antigravity) rather than paste an API key into: their rejected
 * credential is an authorization, and the fix is signing in again.
 */
const SUBSCRIPTION_PROVIDER = /claude-code|codex|copilot|antigravity/i

/**
 * The card says what happened and what to do, in a line each. Why it is not
 * iii's fault, and the raw error, stay out of the way (the latter under
 * Technical details).
 */
function copyFor(
  category: TurnFailureCategory,
  code: string,
  provider: string | undefined,
  unreachable: boolean,
  locked: LockedAccount,
  subscription: boolean,
): Copy {
  const name = provider ?? 'The provider'
  const lower = provider ?? 'the provider'
  switch (category) {
    case 'auth':
      return subscription
        ? {
            title: `${name} didn’t accept the authorization`,
            ownership: 'The sign-in expired or was revoked.',
            actions: [
              `Sign in to ${lower} again in the model picker (Configure provider), then try again.`,
            ],
          }
        : {
            title: `${name} didn’t accept your API key`,
            ownership: 'The key is wrong, expired or missing.',
            actions: [
              `Update the key for ${lower} in the model picker (Configure provider), then try again.`,
            ],
          }
    case 'usage-limit':
      return {
        title: 'This Claude Code account reached its usage limit',
        ownership: 'No more messages until the limit resets.',
        // The notice stays in the transcript after the turn ran again in
        // another account. A side chat's or a sub-agent's card offers no
        // other account (its account is locked).
        actions: locked
          ? [
              LIMIT_WAIT_STEP,
              locked === 'side-chat'
                ? SIDE_CHAT_LIMIT_STEP
                : SUB_AGENT_LIMIT_HINT,
            ]
          : [
              'Switch accounts from the card above the composer, or wait for the reset.',
            ],
      }
    case 'account':
      return {
        title: 'This conversation’s Claude Code account is gone',
        ownership: 'Its account was removed from tmux.',
        actions: locked
          ? [lockedAccountRemoved(locked)]
          : [
              'Choose another account from the card above the composer, or in Conversation details.',
            ],
      }
    case 'billing':
      return {
        title: `Your ${provider ?? 'provider'} account is out of credit`,
        ownership: 'The account has no credit left.',
        actions: [
          `Add credit in your ${provider ?? 'provider'} account, or switch to another provider.`,
        ],
      }
    case 'configuration': {
      if (code === 'router/stream_timeout') {
        return {
          title: 'The reply ran past the stream time limit',
          ownership: 'The reply took longer than LLM Router allows.',
          actions: [
            'Raise the stream timeout in LLM Router settings, or lower the reasoning effort.',
          ],
        }
      }
      const title =
        code === 'router/unknown_provider'
          ? `${name} isn’t set up anymore`
          : code === 'router/no_provider_for_model'
            ? 'No provider is set up for this model'
            : code === 'router/ambiguous_model'
              ? 'More than one provider offers this model'
              : code === 'router/structured_output_unsupported'
                ? 'This model can’t return structured output'
                : code === 'router/invalid_request'
                  ? `${name} rejected the request as invalid`
                  : `${name} isn’t set up yet`
      return {
        title,
        ownership: 'The model has no working provider yet.',
        actions: [
          'Finish setting up the provider in the model picker, then try again.',
        ],
      }
    }
    case 'context':
      return {
        title: 'This conversation is too long for the model',
        ownership: 'It’s past what the model can read at once.',
        actions: [
          'Send /compact, switch to a model with a larger context, or start a new conversation.',
        ],
      }
    case 'rate-limit':
      return {
        title: `${name} is busy right now`,
        ownership: 'Too many requests at the moment.',
        actions: ['Wait a minute, then try again.'],
      }
    case 'connection':
      if (unreachable) {
        return {
          title: `Couldn’t reach ${name}`,
          ownership: 'Your computer couldn’t connect.',
          actions: ['Check your connection, VPN or proxy, then try again.'],
        }
      }
      if (code === 'router/provider_unavailable') {
        // After the router's retries. The chat keeps its model and account:
        // nothing was sent to another provider in its place.
        return {
          title: `${name} is down right now`,
          ownership:
            'It didn’t answer after several tries, and this chat stays on it: nothing was sent to another provider.',
          actions: [
            'Try again once it’s back, or pick another model in the model picker.',
          ],
        }
      }
      return {
        title:
          code === 'router/stream_idle_timeout'
            ? `${name} stopped responding`
            : code === 'router/provider_unavailable'
              ? `${name} is down right now`
              : code === 'router/stream_setup_failed'
                ? `Couldn’t start a reply from ${lower}`
                : `Lost the connection to ${lower}`,
        ownership: 'The connection dropped before the reply finished.',
        actions: ['Try again; what was already written is kept.'],
      }
    case 'rejected':
      return {
        title: `${name} rejected the request`,
        ownership: 'The model or one of its settings isn’t supported there.',
        actions: ['Check the model and its settings, then try again.'],
      }
    case 'send':
      return {
        title: 'Your message didn’t send',
        ownership: 'The app lost its connection to iii.',
        actions: ['Check that iii is running, then send it again.'],
      }
    case 'preparing':
      return {
        title: 'This chat is still being prepared',
        ownership:
          'It wasn’t ready for a message yet. Send your message again in a moment.',
        actions: [],
      }
    case 'refused':
      return {
        title: 'A hook stopped this turn',
        ownership: 'It gave no reason.',
        actions: [
          code === CALL_BATCH_DENIED_CODE
            ? 'What the agent did so far stays. Send a message to go on, or change the hook first.'
            : 'Your message stays in this chat, so the hook is asked about it again. Change or repair the hook, or start a new chat.',
        ],
      }
    case 'internal':
      return {
        title: 'iii failed while running this turn',
        ownership: 'iii hit an error running this turn.',
        actions: ['Try again. If it repeats, check the harness worker logs.'],
      }
    case 'unknown':
      return {
        title: 'The reply didn’t finish',
        ownership: 'The reply stopped early.',
        actions: ['See Technical details for the cause, then try again.'],
      }
  }
}

/**
 * Another provider's usage limit (Antigravity's, say): it has no accounts to
 * move to, so the steps are waiting and a model from another provider. The
 * wait names no reset time: nothing draws the card again once it passes.
 */
function providerLimitCopy(
  provider: string,
  usage: SystemNoticeFailure['usageLimit'],
  locked: LockedAccount,
): Copy {
  return {
    title: limitTitle(provider, usage?.window ?? null),
    ownership: 'No more messages until the plan’s limit resets.',
    // A side chat or a sub-agent keeps its model: waiting is its only step.
    actions: locked
      ? [LIMIT_WAIT_STEP]
      : ['Wait for the reset, or switch to another provider.'],
  }
}

/**
 * Categories where the console's own steps are more specific than the
 * harness's generic "review the provider settings" advice.
 */
const PREFER_CONSOLE_ACTIONS = new Set<TurnFailureCategory>([
  'auth',
  'usage-limit',
  'account',
  'billing',
  'context',
  'send',
  'preparing',
  'refused',
  'rate-limit',
  'connection',
  'internal',
  'unknown',
])

export function classifyTurnFailure(
  message: Pick<SystemMessage, 'content' | 'technicalDetails' | 'failure'> & {
    nextActions?: string[]
  },
  options: {
    providerHint?: string
    /** How people name the provider (`OpenAI`); defaults to its id. */
    providerName?: string
    /**
     * The transcript's Claude Code account is locked (a side chat, a
     * sub-agent): the account steps offer no other account.
     */
    lockedAccount?: LockedAccount
  } = {},
): TurnFailurePresentation {
  const details = message.technicalDetails
  const code = details?.code ?? ''
  const text = [details?.detail, message.failure?.summary, message.content]
    .filter((part): part is string => typeof part === 'string')
    .join('\n')
  const category = categorizeTurnFailure({
    code,
    class: details?.class,
    text,
    usageLimit: message.failure?.usageLimit !== undefined,
  })
  const owner = OWNER_BY_CATEGORY[category]
  const provider = options.providerName ?? details?.provider
  // A record without a provider is Claude Code's: it had the only usage limit.
  const copy =
    category === 'usage-limit' &&
    details?.provider &&
    details.provider !== CLAUDE_CODE_PROVIDER
      ? providerLimitCopy(
          options.providerName ?? details.provider,
          message.failure?.usageLimit,
          options.lockedAccount ?? null,
        )
      : copyFor(
          category,
          code,
          provider,
          UNREACHABLE_PATTERN.test(text),
          options.lockedAccount ?? null,
          SUBSCRIPTION_PROVIDER.test(
            `${details?.provider ?? ''} ${options.providerName ?? ''}`,
          ),
        )
  const harnessActions = message.nextActions?.filter(
    (action) => action.trim().length > 0,
  )
  // The harness's steps are generic ("Retry the turn in a moment"); ours are
  // plainer wherever we know the case.
  const actions =
    !PREFER_CONSOLE_ACTIONS.has(category) && harnessActions?.length
      ? harnessActions
      : copy.actions
  // Provider-declared add-on: only meaningful under a context overflow.
  const providerNote =
    category === 'context'
      ? options.providerHint?.trim() || undefined
      : undefined
  // The hook's own words are the explanation.
  const refusal =
    category === 'refused'
      ? details?.detail
          ?.replace(REFUSED_PREFIX, '')
          .replace(/^denied by hook$/, '')
          .trim()
      : undefined
  return {
    category,
    owner,
    ownerLabel: OWNER_LABEL[owner],
    title: copy.title,
    ownership: refusal || copy.ownership,
    actions,
    ...(providerNote ? { providerNote } : {}),
  }
}
