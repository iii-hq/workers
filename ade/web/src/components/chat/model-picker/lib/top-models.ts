/**
 * A harness can offer hundreds of models, and one uses a handful. The list
 * starts with those: the starred ones, then the ones used last, filled up with
 * the harness's own first ones. The others are one row away.
 */
import { conversationHarnessId } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { modelPickerModelKey } from '../modelPickerKeys'
import { providerModelKey } from './model-ordering'
import type { ModelPick } from './picker-props'
import type { ModelPickerItem } from './picker-rows'

/** Up to this many a list is short enough to be there whole. */
const SHORT_LIST = 12
const HANDFUL = 8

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

/**
 * The first rows of a long list, or null for one that is short. `models` come
 * starred ones first; `usedLast` as picker keys, the chat's own model first.
 */
export function topModels(
  models: ReadonlyArray<ModelPickerItem>,
  favorites: ReadonlySet<string>,
  usedLast: ReadonlyArray<string>,
): ModelPickerItem[] | null {
  if (models.length <= SHORT_LIST) return null
  const keyOf = (model: ModelPickerItem) =>
    modelPickerModelKey(model.instanceId, model.slug)
  const byKey = new Map(models.map((model) => [keyOf(model), model]))
  const always = models.filter(
    (model) =>
      model.isFixed ||
      favorites.has(providerModelKey(model.instanceId, model.slug)),
  )
  const others = [
    ...usedLast.flatMap((key) => byKey.get(key) ?? []),
    ...models.filter((model) => !model.isLegacy && !model.isUnavailable),
  ].filter((model) => !always.includes(model))
  const room = Math.max(HANDFUL - always.length, 1)
  return [...always, ...[...new Set(others)].slice(0, room)]
}
