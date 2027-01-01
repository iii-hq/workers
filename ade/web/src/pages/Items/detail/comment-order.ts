import { createPrefStore } from '@iii-workers/editor-prefs'

export type Order = 'oldest' | 'newest'

const store = createPrefStore<{ order: Order }>({
  key: 'iii::items-comment-order',
  event: 'iii:items-comment-order',
  defaults: { order: 'oldest' },
  parse: ({ order }) => ({ order: order === 'newest' ? 'newest' : 'oldest' }),
})

// React Compiler knows a hook by its name; `store.use()` would stand still.
const useStored = store.use

/** Which comments come first: one choice for all items, kept on this device. */
export function useCommentOrder(): [Order, (order: Order) => void] {
  const [{ order }, write] = useStored()
  return [order, (next) => write({ order: next })]
}
