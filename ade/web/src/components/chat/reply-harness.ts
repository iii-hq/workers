import { createContext } from 'react'
import { makeCatalogModelKey } from '@/lib/catalog-model-key'
import { type HarnessCatalog, harnessEntry } from '@/lib/harnesses'
import { CATALOG_MODEL_KEY_SEP, type ModelOption } from '@/types/chat'
import {
  formatModelLabel,
  formatProviderLabel,
} from './model-picker-presentation'

/**
 * What a conversation's answers are named from (chat harnesses D7, D13): the
 * agents the engine lists and the chat's model list. Provided by ChatView on
 * an engine with the harness catalogue; elsewhere names are read off the ids.
 */
export interface ReplyHarness {
  modelOptions: readonly ModelOption[]
  catalog: HarnessCatalog
}

export const ReplyHarnessContext = createContext<ReplyHarness | null>(null)

/**
 * An agent as a person knows it: its name in the catalogue, else its id
 * spelled out. acp-client's ids carry its own prefix (`acp-codex`), which is
 * no part of the name.
 */
export function replyAgentLabel(catalog: HarnessCatalog, id: string): string {
  const { name } = harnessEntry(catalog, id)
  return name === id
    ? (formatProviderLabel(id.replace(/^acp-(?=.)/, '')) ?? id)
    : name
}

/**
 * The reply's model by its name in the chat's list, else its id spelled out
 * (the list is the chat's own harness's, so a reply from before a switch may
 * not be in it). `null` when the reply names none: acp-client stores the
 * agent's id as the model when the agent reported none.
 */
export function replyModelLabel(
  options: readonly ModelOption[],
  message: { agent?: string; model?: string; provider?: string },
): string | null {
  const model = message.model?.trim()
  if (!model || model === message.agent) return null
  const key = message.provider
    ? makeCatalogModelKey(message.provider, model)
    : model
  const row =
    options.find((option) => option.id === key) ??
    options.find((option) =>
      option.id.endsWith(`${CATALOG_MODEL_KEY_SEP}${model}`),
    )
  return formatModelLabel(
    row?.label ??
      // `claude-opus-5-6` is version 5.6; a longer number is a date.
      replyModelName(model, message.provider ?? null).replace(
        /(?<!\d)(\d{1,2})-(\d{1,2})(?!\d)/,
        '$1.$2',
      ),
  )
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
