import { createContext } from 'react'
import { makeCatalogModelKey } from '@/lib/catalog-model-key'
import { type HarnessCatalog, harnessEntry } from '@/lib/harnesses'
import { CATALOG_MODEL_KEY_SEP, type ModelOption } from '@/types/chat'

/**
 * Who ran a conversation's answers (chat harnesses D7, D13): the chat's
 * harness and the model list its replies' models are named from. Provided
 * by ChatView on an engine with the harness catalogue; absent elsewhere, so
 * the reply footer stays as it was.
 */
export interface ReplyHarness {
  id: string
  name: string
  modelOptions: readonly ModelOption[]
  catalog: HarnessCatalog
}

export const ReplyHarnessContext = createContext<ReplyHarness | null>(null)

/**
 * The footer's "<harness> · <model>" ("iii · Claude Opus 5.5"): the
 * conversation's harness, and the reply's model by its name in the list
 * (its id when the list has no row for it). The harness alone when the
 * reply names no model. A reply an earlier harness wrote (before a switch)
 * names that harness and its raw model id: the list is the current
 * harness's.
 */
export function replyRunsLabel(
  harness: ReplyHarness,
  message: { agent?: string; model?: string; provider?: string },
): string {
  const model = message.model?.trim()
  if (message.agent && message.agent !== harness.id) {
    const name = harnessEntry(harness.catalog, message.agent).name
    // acp-client stores the harness id as the model when the agent reported none.
    return model && model !== message.agent ? `${name} · ${model}` : name
  }
  if (!model) return harness.name
  const key = message.provider
    ? makeCatalogModelKey(message.provider, model)
    : null
  const row =
    (key ? harness.modelOptions.find((o) => o.id === key) : undefined) ??
    harness.modelOptions.find(
      (o) => o.id === model || o.id.endsWith(`::${model}`),
    )
  return `${harness.name} · ${row ? modelName(row.label) : model}`
}

/** A list label (kept lower case for search) as a name: `Claude Opus 5.5`. */
function modelName(label: string): string {
  return label
    .replace(/\s+\([^)]+\)\s*$/, '')
    .replace(/-/g, ' ')
    .replace(/\b[a-z]/g, (character) => character.toUpperCase())
    .replace(/\bGpt\b/g, 'GPT')
    .replace(/^GPT (?=\d)/, 'GPT-')
}

/** The model half of a reply's model id (`openrouter/aion-labs/aion-3.5` →
 *  `aion-3.5`, `openai-codex::gpt-5` → `gpt-5`). */
export function replyModelName(
  model: string,
  providerId: string | null,
): string {
  const keyed = model.split(CATALOG_MODEL_KEY_SEP)
  const bare =
    keyed.length > 1 ? keyed.slice(1).join(CATALOG_MODEL_KEY_SEP) : model
  const withoutProvider =
    providerId && bare.startsWith(`${providerId}/`)
      ? bare.slice(providerId.length + 1)
      : bare
  return withoutProvider.split('/').at(-1) || withoutProvider
}

/**
 * The provider that served a reply, from its model id's first segment
 * (`openrouter/aion-labs/aion-3.5` → `openrouter`), so the reply wears that
 * provider's logo rather than a letter tile. `null` for a bare model id.
 */
export function replyProvider(model: string | null | undefined): string | null {
  // A catalog key (`anthropic::claude-…`) names its provider before the `::`.
  const keyed = model?.indexOf(CATALOG_MODEL_KEY_SEP) ?? -1
  if (model && keyed > 0) return model.slice(0, keyed)
  const slash = model?.indexOf('/') ?? -1
  return model && slash > 0 ? model.slice(0, slash) : null
}
