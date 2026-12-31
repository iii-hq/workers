import type { Conversation } from '@/types/chat'

/**
 * `join`, the same copy for the same chat and value. What is joined onto the
 * list is joined again whenever any chat changes, and a row is only left alone
 * while its chat is the same object.
 */
export function joinedCopies<Value>(
  join: (conversation: Conversation, value: Value) => Conversation,
) {
  const known = new WeakMap<
    Conversation,
    { value: Value; copy: Conversation }
  >()
  return (conversation: Conversation, value: Value): Conversation => {
    const held = known.get(conversation)
    if (held && held.value === value) return held.copy
    const copy = join(conversation, value)
    known.set(conversation, { value, copy })
    return copy
  }
}
