/**
 * What a new chat starts on (`new_chats` in the harness's chat settings and in
 * a project's record): a model with its options, in one of the harnesses. The
 * harness keeps it, so it counts on every device and for a schedule's chats, and
 * one on iii for those of agents and the terminal too. T3 Code's default model.
 */
import {
  type ChosenOptions,
  chosenOptions,
  isSpeedField,
  speedOf,
} from '@/components/chat/model-picker/lib/iii-models'
import type {
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from '@/components/chat/model-picker/lib/types'
import { getIiiClient } from '@/lib/iii-client'
import {
  DEFAULT_SPEED,
  DEFAULT_THINKING_LEVEL,
  type ModelId,
  type ModelOption,
} from '@/types/chat'

/** A model of one harness and what was chosen for it; none named is its own. */
export interface ModelSelection {
  harness: string
  /** `provider::id`. */
  model: ModelId
  options?: ProviderOptionSelection[]
}

export interface NewChats {
  /** Null is automatic: the model that was used last. */
  default: ModelSelection | null
}

export type ProjectNewChats =
  | { mode: 'inherit' }
  | { mode: 'set'; default: ModelSelection }

/** A stored one that can't be read: a new chat there has no default then. */
export type UnreadableNewChats = { mode: 'set'; default: null }

const record = (raw: unknown): Record<string, unknown> | null =>
  raw && typeof raw === 'object' && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : null

export function parseModelSelection(raw: unknown): ModelSelection | null {
  const row = record(raw)
  if (typeof row?.harness !== 'string' || !row.harness) return null
  if (typeof row.model !== 'string' || !row.model) return null
  const options = (Array.isArray(row.options) ? row.options : []).flatMap(
    (one): ProviderOptionSelection[] => {
      const option = record(one)
      return typeof option?.id === 'string' &&
        (typeof option.value === 'string' || typeof option.value === 'boolean')
        ? [{ id: option.id, value: option.value }]
        : []
    },
  )
  return {
    harness: row.harness,
    model: row.model,
    ...(options.length > 0 ? { options } : {}),
  }
}

/** Null on a harness from before it: then nothing of this shows. */
export function parseNewChats(settings: unknown): NewChats | null {
  const row = record(record(settings)?.new_chats)
  return row ? { default: parseModelSelection(row.default) } : null
}

/**
 * A project's own. The harness takes a stored one whole or not at all
 * (`validate_project_setting`), so one it refuses is not shown as if it counted.
 */
export function parseProjectNewChats(
  raw: unknown,
): ProjectNewChats | UnreadableNewChats {
  const row = record(raw)
  // A harness from before the setting sends none.
  if (raw === undefined || row?.mode === 'inherit') return { mode: 'inherit' }
  const stored = row?.mode === 'set' ? record(row.default) : null
  const own = parseModelSelection(stored)
  const parts = own?.model.split('::') ?? []
  const options = stored?.options === undefined ? [] : stored.options
  const whole =
    parts.length === 2 &&
    parts.every((part) => part.trim()) &&
    Array.isArray(options) &&
    options.length === (own?.options?.length ?? 0)
  return own && whole
    ? { mode: 'set', default: own }
    : { mode: 'set', default: null }
}

const isSpeed = ({ id }: ProviderOptionSelection) =>
  id === 'fastMode' || id === 'serviceTier'

/** Whether a speed is among the options, and not only in the chat's field. */
export const namesSpeed = (
  options: ReadonlyArray<ProviderOptionSelection> = [],
) => options.some(isSpeed)

/** The options as a chat keeps them: effort and speed in fields of their own. */
export function chatFields(
  options: ReadonlyArray<ProviderOptionSelection> = [],
): Required<ChosenOptions> {
  const find = (id: string) => options.find((one) => one.id === id)
  const effort = find('effort')?.value
  const speed = options.find(isSpeed)
  return {
    thinkingLevel: typeof effort === 'string' ? effort : DEFAULT_THINKING_LEVEL,
    speed: speed ? speedOf(speed) : DEFAULT_SPEED,
    // Fast stays in the list too: some agents have it as an option like others.
    modelOptions: options.filter(({ id }) => id !== 'effort'),
  }
}

/** The same model at the effort an agent profile names; `default` is its own. */
export const atEffort = (
  selection: ModelSelection,
  effort: string,
): ModelSelection => ({
  ...selection,
  options: [
    ...(effort === DEFAULT_THINKING_LEVEL
      ? []
      : [{ id: 'effort', value: effort }]),
    ...(selection.options ?? []).filter(({ id }) => id !== 'effort'),
  ],
})

/** What was picked, as it is stored. */
export function toSelection(
  harness: string,
  option: ModelOption,
  chosen: ChosenOptions,
): ModelSelection {
  const speedField = isSpeedField(option)
  const options = chosenOptions(option, chosen).filter(
    // The normal speed says nothing where it is the chat's own field. Where Fast
    // is one of the agent's options it may be on by itself: off is a choice.
    ({ id, value }) =>
      !(value === false && speedField({ id } as ProviderOptionDescriptor)),
  )
  return {
    harness,
    model: option.id,
    ...(options.length > 0 ? { options } : {}),
  }
}

export const NEW_CHAT_MODEL_FN = 'harness::new-chat-model'

/** What a new chat starts on now. */
export interface NewChatStart {
  selection: ModelSelection
}

export function parseNewChatStart(raw: unknown): NewChatStart | null {
  const selection = parseModelSelection(record(raw)?.selection)
  return selection && { selection }
}

/**
 * The options of the default that count only in chats a person starts, by id:
 * a schedule or an agent gets the model's own instead.
 */
export async function readPersonOnly(): Promise<string[]> {
  const client = await getIiiClient()
  const ids = record(await client.call(NEW_CHAT_MODEL_FN, {}))?.person_only
  return Array.isArray(ids) ? ids.filter((id) => typeof id === 'string') : []
}

/** Null when nothing is set, or nothing of it can run. */
export async function readNewChatStart(input: {
  projectId?: string
  root?: string
}): Promise<NewChatStart | null> {
  const client = await getIiiClient()
  return parseNewChatStart(
    await client.call(NEW_CHAT_MODEL_FN, {
      ...(input.projectId ? { project_id: input.projectId } : {}),
      ...(input.root ? { root: input.root } : {}),
    }),
  )
}
