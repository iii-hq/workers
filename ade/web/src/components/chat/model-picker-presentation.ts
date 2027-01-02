import {
  CATALOG_MODEL_KEY_SEP,
  type ModelId,
  type ModelOption,
} from '@/types/chat'

export function providerForModel(modelId: ModelId | undefined): string | null {
  return modelId?.split(CATALOG_MODEL_KEY_SEP)[0] || null
}

/**
 * A version as an id spells it: `4-5`, but no date (`20251001`, `2025-08-07`,
 * `03-25`), size (`70b`, `1.7b`) or number behind another.
 */
const ID_VERSION =
  /(?<!\d[-.]?)([1-9])-(\d{1,2})(?![\da-z_]|\.\d|-\d{1,2}(?![\da-z]))/gi

/**
 * The family mark beside the name already says Claude: `Fable 5`. A model whose
 * provider gives it no name is called by its id, `claude-sonnet-5-6`.
 */
export function formatModelLabel(label: string): string {
  return label
    .replace(/\s+\([^)]+\)\s*$/, '')
    .replace(/^claude[\s-]+(?=\S)/i, '')
    .replace(ID_VERSION, '$1.$2')
    .replace(/-/g, ' ')
    .replace(/\b[a-z]/g, (character) => character.toUpperCase())
    .replace(/\bGpt\b/g, 'GPT')
    .replace(/^GPT (?=\d)/, 'GPT-')
}

/** A model's name from its id alone, for one no list in reach has:
 *  `claude-opus-5-6` reads `Opus 5.6`, `opencode/big-pickle` `Big Pickle`. */
export function modelNameOfId(id: string): string {
  return formatModelLabel(
    id
      .replace(/^.*(?:\/|::)/, '')
      .replace(/-\d{8}$/, '')
      .replace(/(\d)-(?=\d{1,2}(?:-|$))/g, '$1.'),
  )
}

export type ModelFamily = 'claude' | 'gpt'

/**
 * The family a model belongs to, read off its id and label, for the logo of
 * a model whose provider has none (`ModelMark`). `null` for any other family.
 */
export function modelFamily(
  modelId: ModelId | null | undefined,
  label?: string | null,
): ModelFamily | null {
  // The model half of `provider::model`: a `claude-code` provider serving
  // a GPT model is still a GPT.
  const model = modelId?.split(CATALOG_MODEL_KEY_SEP).slice(1).join('') ?? ''
  const hay = `${model} ${label ?? ''}`.toLowerCase()
  if (/\b(claude|fable|opus|sonnet|haiku)\b/.test(hay)) return 'claude'
  if (/\b(gpt|codex|o[134](-mini|-pro)?)\b/.test(hay)) return 'gpt'
  return null
}

export function formatProviderLabel(provider: string | null): string | null {
  if (!provider) return null
  const knownProviders: Record<string, string> = {
    anthropic: 'Anthropic',
    codex: 'Codex',
    deepseek: 'DeepSeek',
    elevenlabs: 'ElevenLabs',
    gemini: 'Gemini',
    'github-copilot': 'GitHub Copilot',
    google: 'Google',
    llamacpp: 'llama.cpp',
    openai: 'OpenAI',
    'openai-codex': 'Codex',
    'opencode-go': 'OpenCode Go',
    sarvam: 'Sarvam AI',
    openrouter: 'OpenRouter',
    xai: 'xAI',
    zai: 'Z.ai',
  }
  return (
    knownProviders[provider] ??
    provider
      .replace(/-/g, ' ')
      .replace(/\b[a-z]/g, (character) => character.toUpperCase())
  )
}

/**
 * Names the picker shows over a worker's own `display_name`, one per way of
 * paying: `OpenAI` and `Anthropic` spend API credits, `Codex` and `Claude
 * Code` use the subscription. The subscription workers declare `OpenAI Codex`
 * and `Claude (subscription)`, which read as the API providers at a glance.
 */
const PROVIDER_NAMES: ReadonlyMap<string, string> = new Map([
  ['openai-codex', 'Codex'],
  ['claude-code', 'Claude Code'],
])

/** A provider's name in the picker: the override, its `display_name`, its id spelled out. */
export function providerName(
  id: string | null | undefined,
  displayName?: string | null,
): string | null {
  if (!id) return displayName ?? null
  return PROVIDER_NAMES.get(id) ?? displayName ?? formatProviderLabel(id)
}

/** A model's name read off its id alone (`openai-codex::gpt-5` → `GPT-5`),
 *  for a chat whose model the catalog does not list right now. */
export function modelNameFromId(modelId: ModelId): string {
  const model = modelId
    .split(CATALOG_MODEL_KEY_SEP)
    .slice(1)
    .join(CATALOG_MODEL_KEY_SEP)
  return formatModelLabel(model || modelId)
}

/**
 * A model as a details row names it. A model the catalog does not list
 * (its provider restarting) keeps its own name and `unavailable` is set,
 * so the row never reads as if the chat had no model.
 */
export function getModelPresentation(
  value: ModelId | null,
  options: readonly ModelOption[],
  providers: readonly { id: string; display_name: string }[] = [],
): { label: string; provider: string | null; unavailable: boolean } {
  const selected = options.find((option) => option.id === value)
  const providerId = providerForModel(value ?? undefined)
  const entry = providers.find((provider) => provider.id === providerId)
  return {
    label: selected
      ? formatModelLabel(selected.label)
      : value
        ? modelNameFromId(value)
        : 'No model',
    provider: providerName(providerId, entry?.display_name),
    unavailable: Boolean(value && !selected),
  }
}

/** The effort as a label: `high` → `High`. `default` is the quiet absence. */
export function formatEffortLabel(effort: string): string {
  if (!effort || effort === 'default') return ''
  return effort.charAt(0).toUpperCase() + effort.slice(1)
}

export interface ProviderPresentation {
  id: string | null
  /** The router's `display_name` when the provider is present, else the id spelled out. */
  label: string | null
  /** The mark the worker declared, when it did. */
  iconSvg?: string
}

/**
 * Who serves the selected model, for the composer's trigger: the provider
 * worker's own name (`Anthropic` vs `Claude Code`) and its
 * mark, so two providers of the same model family tell apart at a glance.
 */
export function providerPresentationFor(
  modelId: ModelId | null | undefined,
  providers: readonly { id: string; display_name: string; icon_svg?: string }[],
): ProviderPresentation {
  const id = providerForModel(modelId ?? undefined)
  if (!id) return { id: null, label: null }
  const entry = providers.find((provider) => provider.id === id)
  return {
    id,
    label: providerName(id, entry?.display_name),
    iconSvg: entry?.icon_svg,
  }
}
