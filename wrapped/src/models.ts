import type { Family } from './report/types.ts'

/**
 * Models anybody can read about, by id. People share what this worker makes,
 * and an account can list models that are not public yet: any other id is
 * counted, and never named.
 */
const PUBLIC: Readonly<Record<string, string>> = {
  'gpt-6.3-astra': 'GPT-6.3 Astra',
  'gpt-6.2-astra': 'GPT-6.2 Astra',
  'gpt-6.2-sol': 'GPT-6.2 Sol',
  'gpt-6.1-sol': 'GPT-6.1 Sol',
  'gpt-6.1-terra': 'GPT-6.1 Terra',
  'gpt-6-astra': 'GPT-6 Astra',
  'gpt-6-sol': 'GPT-6 Sol',
  'gpt-6-luna': 'GPT-6 Luna',
  'gpt-5.6-sol': 'GPT-5.6 Sol',
  'gpt-5.6-terra': 'GPT-5.6 Terra',
  'gpt-5.6-luna': 'GPT-5.6 Luna',
  'gpt-5.5': 'GPT-5.5',
  'gpt-5.4-mini': 'GPT-5.4 Mini',
  'gpt-5.3-codex-spark': 'GPT-5.3 Codex Spark',
  'claude-opus-5-6': 'Opus 5.6',
  'claude-opus-5-5': 'Opus 5.5',
  'claude-opus-5': 'Opus 5',
  'claude-opus-4-8': 'Opus 4.8',
  'claude-opus-4-7': 'Opus 4.7',
  'claude-opus-4-6': 'Opus 4.6',
  'claude-opus-4-5': 'Opus 4.5',
  'claude-sonnet-5-6': 'Sonnet 5.6',
  'claude-sonnet-5-5': 'Sonnet 5.5',
  'claude-sonnet-5': 'Sonnet 5',
  'claude-sonnet-4-6': 'Sonnet 4.6',
  'claude-sonnet-4-5': 'Sonnet 4.5',
  'claude-fable-5-2': 'Fable 5.2',
  'claude-fable-5-1': 'Fable 5.1',
  'claude-fable-5': 'Fable 5',
  'claude-haiku-5-5': 'Haiku 5.5',
  'claude-haiku-4-5': 'Haiku 4.5',
  'gemini-4-neon': 'Gemini 4 Neon',
  'gemini-4-hydrogen': 'Gemini 4 Hydrogen',
  'gemini-4-carbon': 'Gemini 4 Carbon',
  'gemini-4-argon': 'Gemini 4 Argon',
  'gemini-3.8-flash': 'Gemini 3.8 Flash',
  'gemini-3.7-flash': 'Gemini 3.7 Flash',
  'gemini-3.6-flash': 'Gemini 3.6 Flash',
  'gemini-3.5-flash': 'Gemini 3.5 Flash',
  'gemini-3.1-pro': 'Gemini 3.1 Pro',
  'grok-4.7': 'Grok 4.7',
  'grok-4.6': 'Grok 4.6',
  'grok-4.5': 'Grok 4.5',
  'grok-4.3': 'Grok 4.3',
  'grok-4': 'Grok 4',
}

/** `provider/model[1m]`, a release date and an effort at the end are no part of the name. */
const bareId = (id: string) =>
  (id.split(/::|\//).at(-1) ?? id)
    .replace(/\[.*$/u, '')
    .replace(/-\d{8}$/u, '')
    .replace(/-(?:minimal|low|medium|high|xhigh|max)$/u, '')
    .trim()
    .toLowerCase()

export function publicName(id: string): string | null {
  const bare = bareId(id)
  return Object.hasOwn(PUBLIC, bare) ? (PUBLIC[bare] ?? null) : null
}

export function familyOf(model: string, provider?: string): Family {
  for (const text of [model, provider ?? '']) {
    if (/claude|anthropic/iu.test(text)) return 'claude'
    if (/gemini|antigravity/iu.test(text)) return 'gemini'
    if (/gpt|codex|openai/iu.test(text)) return 'gpt'
    if (/grok|xai/iu.test(text)) return 'grok'
  }
  return 'other'
}
