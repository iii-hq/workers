import { createContext } from 'react'
import { makeCatalogModelKey } from '@/lib/catalog-model-key'
import type { ModelOption } from '@/types/chat'

/**
 * Who ran a conversation's answers (chat harnesses D7, D13): the chat's
 * harness and the model list its replies' models are named from. Provided
 * by ChatView on an engine with the harness catalogue; absent elsewhere, so
 * the reply footer stays as it was.
 */
export interface ReplyHarness {
  name: string
  modelOptions: readonly ModelOption[]
}

export const ReplyHarnessContext = createContext<ReplyHarness | null>(null)

/**
 * The footer's "<harness> · <model>" ("iii · Claude Opus 5.5"): the
 * conversation's harness, and the reply's model by its name in the list
 * (its id when the list has no row for it). The harness alone when the
 * reply names no model.
 */
export function replyRunsLabel(
  harness: ReplyHarness,
  message: { model?: string; provider?: string },
): string {
  const model = message.model?.trim()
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
