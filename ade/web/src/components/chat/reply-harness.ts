import { createContext } from 'react'
import { makeCatalogModelKey } from '@/lib/catalog-model-key'
import {
  BUILT_IN_CATALOG,
  DEFAULT_HARNESS_ID,
  type HarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import { replyModelId } from '@/lib/turn-summary'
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
 * not be in it). `null` when the reply names none.
 */
export function replyModelLabel(
  options: readonly ModelOption[],
  message: { agent?: string; model?: string; provider?: string },
): string | null {
  const model = replyModelId(message)
  if (!model) return null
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
      replyModelName(model, message.provider ?? null)
        // The release date is no part of the name; the tooltip has the id.
        .replace(/-(\d{8}|\d{4}-\d{2}-\d{2})$/, '')
        // `claude-opus-5-6` is version 5.6; `llama-3-8b` is no 3.8.
        .replace(/(?<!\d)(\d{1,2})-(\d{1,2})(?![\da-z])/i, '$1.$2'),
  )
}

/** Who answers next, as the composer shows it. */
export interface ComposerSays {
  agent: string
  /** Null while it names no model. */
  model: string | null
}

/**
 * Whether the composer already says who wrote `reply`: the same agent, and a
 * model that reads the same. Names are compared, not ids: a chat continued
 * from Codex runs on `acp-codex`, and an agent may report `claude-haiku-4-5-20251001` or `claude-opus-5-6[1m]` for the model
 * picked without the date or the window.
 */
export function composerNames(
  composer: ComposerSays,
  reply: { agent?: string; model?: string; provider?: string },
  harness: ReplyHarness | null,
): boolean {
  const agent = (id: string) =>
    replyAgentLabel(harness?.catalog ?? BUILT_IN_CATALOG, id)
  if (agent(reply.agent || DEFAULT_HARNESS_ID) !== agent(composer.agent)) {
    return false
  }
  const read = (message: Parameters<typeof replyModelLabel>[1]) =>
    replyModelLabel(harness?.modelOptions ?? [], {
      ...message,
      model: message.model?.replace(/\[[^\]]*\]$/, ''),
    })
  const picked = composer.model ? read({ model: composer.model }) : null
  const wrote = read(reply)
  return picked === null || wrote === null || picked === wrote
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
