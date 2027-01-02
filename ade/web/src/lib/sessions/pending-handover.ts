/**
 * The agent a person picked for a chat's next message, as `harness::switch`
 * with `when: "next_message"` keeps it with the chat
 * (`metadata.pending_handover`). The chat stays with the agent that has it
 * until that message goes out.
 */
import type { ProviderOptionSelection } from '@/components/chat/model-picker/lib/types'
import { conversationHarnessId, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  type Conversation,
  DEFAULT_SPEED,
  DEFAULT_THINKING_LEVEL,
  type ModelId,
  type SpeedLevel,
  type ThinkingLevel,
} from '@/types/chat'

export const PENDING_HANDOVER_KEY = 'pending_handover'

/** What was picked for the new agent; what is left open is its default. */
export interface HandoverChoice {
  model: ModelId | null
  thinkingLevel: ThinkingLevel
  speed: SpeedLevel
  modelOptions?: ProviderOptionSelection[]
  /** The chat moves although its old agent's worker is gone. Only sent: the
   *  chat's metadata does not say it. */
  anyway?: boolean
}

/** What the person has to agree to before the chat goes there. */
export interface HandoverQuestion {
  /** The approval gate checks the id and the sentence together. */
  id: string
  sentence: string
  mode?: string
  valid_for_ms?: number
}

export function canConfirmMove(
  question: HandoverQuestion | undefined,
): question is Required<HandoverQuestion> {
  return (
    (question?.mode === 'manual' ||
      question?.mode === 'auto' ||
      question?.mode === 'full') &&
    typeof question.valid_for_ms === 'number' &&
    Number.isSafeInteger(question.valid_for_ms) &&
    question.valid_for_ms > 0 &&
    question.valid_for_ms <= 24 * 60 * 60 * 1000
  )
}

export interface PendingHandover extends HandoverChoice {
  harness: string
  /** The agent's name when it was picked. */
  name?: string
  /** What changes about what the chat asks before it acts, in a sentence;
   *  absent when nothing does. */
  permissions?: string
  /** No message goes there until the person agreed. Its sentence holds
   *  `permissions`. */
  question?: HandoverQuestion
}

/** The pick as the chat's metadata has it, for the page to keep as it came. */
export type StoredPick = Readonly<Record<string, unknown>>

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

/** A chat's speed from its metadata (`speed`); absent = standard. */
export function speedFromMetadata(
  md: Readonly<Record<string, unknown>>,
): SpeedLevel {
  return text(md.speed) ?? DEFAULT_SPEED
}

/** What was chosen for the model beside effort and speed; absent = nothing. */
export function modelOptionsFromMetadata(
  md: Readonly<Record<string, unknown>>,
): ProviderOptionSelection[] | undefined {
  if (!Array.isArray(md.model_options)) return undefined
  return md.model_options.flatMap((row): ProviderOptionSelection[] => {
    const { id, value } = (row ?? {}) as Record<string, unknown>
    return typeof id === 'string' &&
      (typeof value === 'string' || typeof value === 'boolean')
      ? [{ id, value }]
      : []
  })
}

/** A `needs_yes` of the harness, in a pick or a refusal. */
export function parseHandoverQuestion(
  value: unknown,
): HandoverQuestion | undefined {
  const { id, sentence, mode, valid_for_ms } = (value ?? {}) as Record<
    string,
    unknown
  >
  return typeof id === 'string' &&
    id.trim() &&
    typeof sentence === 'string' &&
    sentence.trim()
    ? {
        id,
        sentence,
        ...(typeof mode === 'string' ? { mode } : {}),
        ...(typeof valid_for_ms === 'number' ? { valid_for_ms } : {}),
      }
    : undefined
}

export function parsePendingHandover(value: unknown): PendingHandover | null {
  if (!value || typeof value !== 'object') return null
  const pick = value as Record<string, unknown>
  const harness = text(pick.harness)
  if (!harness) return null
  const name = text(pick.name)
  const modelOptions = modelOptionsFromMetadata(pick)
  const permissions = text(pick.permissions)
  const question = parseHandoverQuestion(pick.needs_yes)
  return {
    harness,
    ...(name ? { name } : {}),
    model: text(pick.model) ?? null,
    thinkingLevel: text(pick.thinking_level) ?? DEFAULT_THINKING_LEVEL,
    speed: speedFromMetadata(pick),
    ...(modelOptions ? { modelOptions } : {}),
    ...(permissions ? { permissions } : {}),
    ...(question ? { question } : {}),
  }
}

/** A return to iii without a model uses the last one from this chat, then
 *  the engine default. Keep the actual pick unchanged for confirmation. */
export function returningToIii(
  pick: PendingHandover,
  past: unknown,
  defaultModel: unknown,
): PendingHandover {
  if (pick.harness !== DEFAULT_HARNESS_ID || pick.model) return pick
  const entries: StoredPick[] = Array.isArray(past) ? past : []
  const last = [...entries]
    .reverse()
    .find((row) => row?.harness === DEFAULT_HARNESS_ID && text(row.model))
  const row = last ?? (defaultModel as StoredPick | null)
  if (!row || typeof row !== 'object') return pick
  return {
    ...pick,
    model: text(row.model) ?? null,
    thinkingLevel:
      pick.thinkingLevel === DEFAULT_THINKING_LEVEL
        ? (text(row.thinking_level) ?? DEFAULT_THINKING_LEVEL)
        : pick.thinkingLevel,
    speed:
      pick.speed === DEFAULT_SPEED && last
        ? speedFromMetadata(row)
        : pick.speed,
  }
}

/** What was picked, to be sent again: without what the harness says of it. */
export function choiceOf({
  model,
  thinkingLevel,
  speed,
  modelOptions,
}: HandoverChoice): HandoverChoice {
  return {
    model,
    thinkingLevel,
    speed,
    ...(modelOptions ? { modelOptions } : {}),
  }
}

/** The chat's pick. One that names the agent the chat is with is over. */
export function pendingHandoverOf(
  chat: Pick<Conversation, 'harness' | 'sessionMetadata'>,
): PendingHandover | null {
  const pick = parsePendingHandover(
    chat.sessionMetadata?.[PENDING_HANDOVER_KEY],
  )
  return pick && pick.harness !== conversationHarnessId(chat) ? pick : null
}

/** A choice under the names `harness::switch` and the metadata have for it.
 *  A default is left out: the new agent has its own. */
export function handoverChoiceFields(
  choice: HandoverChoice,
): Record<string, unknown> {
  return {
    ...(choice.model ? { model: choice.model } : {}),
    ...(choice.thinkingLevel !== DEFAULT_THINKING_LEVEL
      ? { thinking_level: choice.thinkingLevel }
      : {}),
    ...(choice.speed !== DEFAULT_SPEED ? { speed: choice.speed } : {}),
    ...(choice.modelOptions ? { model_options: choice.modelOptions } : {}),
    ...(choice.anyway ? { anyway: true } : {}),
  }
}
