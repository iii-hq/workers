/**
 * A harness can offer hundreds of models, and one uses a handful. The list
 * starts with those: the starred ones, then the ones used last, filled up with
 * the newest of each line of models. The others are one row away.
 */
import { conversationHarnessId } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { modelPickerModelKey } from '../modelPickerKeys'
import { providerModelKey } from './model-ordering'
import type { ModelPick } from './picker-props'
import type { ModelPickerItem } from './picker-rows'

/** The models of the person's own chats, the one used last first. */
export function modelsUsedLast(
  conversations: ReadonlyArray<
    Pick<Conversation, 'model' | 'harness' | 'updatedAt' | 'kind' | 'draft'>
  >,
): ModelPick[] {
  const seen = new Set<string>()
  return [...conversations]
    .sort((a, b) => b.updatedAt - a.updatedAt)
    .flatMap((chat) => {
      // One not sent yet names a model nobody has used there.
      if (!chat.model || chat.draft || (chat.kind && chat.kind !== 'user'))
        return []
      const instanceId = conversationHarnessId(chat)
      const key = providerModelKey(instanceId, chat.model)
      if (seen.has(key)) return []
      seen.add(key)
      return [{ instanceId, model: chat.model }]
    })
}

const VERSION = /\d+(?:\.\d+)*/
/** "2026-04-23" and "20260423", as in the name of one day's copy. */
const DAY = /\(?\b20\d{2}([ -]?\d{2}){2}\b\)?/

/**
 * Of Opus 4.8, 5 and 5.6 only 5.6: a catalogue gives no dates, and may list its
 * models in any order, but a name says which one follows which.
 */
export function newestOfEach<T extends { name: string }>(
  models: ReadonlyArray<T>,
): T[] {
  const newest = new Map<string, { model: T; version: string }>()
  for (const model of models) {
    const name = model.name.replace(DAY, ' ')
    const version = name.match(VERSION)?.[0] ?? ''
    // "Claude 4.6 Opus" and "Claude Opus 5" are one line.
    const line = name
      .replace(VERSION, ' ')
      .toLowerCase()
      .split(/[\s-]+/)
      .filter(Boolean)
      .sort()
      .join(' ')
    const known = newest.get(line)
    if (
      !known ||
      version.localeCompare(known.version, 'en', { numeric: true }) > 0
    )
      newest.set(line, { model, version })
  }
  // By name: the same model of two providers is two rows, and one chooses.
  const kept = new Set([...newest.values()].map(({ model }) => model.name))
  return models.filter((model) => kept.has(model.name))
}

/**
 * The first rows of a long list, or null for one that is short. `models` come
 * starred ones first; `usedLast` as picker keys, the chat's own model first.
 */
export function topModels(
  models: ReadonlyArray<ModelPickerItem>,
  favorites: ReadonlySet<string>,
  usedLast: ReadonlyArray<string>,
  canPick: (model: ModelPickerItem) => boolean,
  { short, first, stars }: { short: number; first: number; stars?: number },
): ModelPickerItem[] | null {
  if (models.length <= short) return null
  const keyOf = (model: ModelPickerItem) =>
    modelPickerModelKey(model.instanceId, model.slug)
  const byKey = new Map(models.map((model) => [keyOf(model), model]))
  const always = [
    // "Automatic" is no model among others.
    ...models.filter((model) => model.isFixed),
    ...models
      .filter(
        (model) =>
          !model.isFixed &&
          favorites.has(providerModelKey(model.instanceId, model.slug)),
      )
      .slice(0, stars),
  ]
  const offered = models.filter(
    (model) => !model.isLegacy && !model.isUnavailable && canPick(model),
  )
  const others = [
    ...usedLast.flatMap((key) => byKey.get(key) ?? []),
    ...newestOfEach(offered),
    ...offered,
    ...models,
  ].filter((model) => !always.includes(model))
  // The chat's own model is among them in any case.
  const own = byKey.get(usedLast[0] ?? '')
  const room = Math.max(
    first - always.length,
    own && !always.includes(own) ? 1 : 0,
  )
  return [...always, ...[...new Set(others)].slice(0, room)]
}
