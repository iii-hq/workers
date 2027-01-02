import { type DragEvent, useCallback, useEffect, useState } from 'react'

/** Over no group, for a chat that is in one: letting go takes it out. */
const OUT = ''

/** Farther than the gap between two rows. */
const GAP_PX = 3

const itemOf = (el: Element | null) =>
  el?.closest<HTMLElement>('[data-flip-key]')

/**
 * The group the pointer is over, or `null` for none. Between two items, or in
 * the list's margin beside them, it is the one they are both in, and
 * `undefined` where one part of the list ends: what held before still does.
 */
function groupAt({
  target,
  currentTarget,
  clientY,
}: DragEvent): string | null | undefined {
  const item = itemOf(target as Element)
  if (item) return item.dataset.chatGroup ?? null
  const { left, width } = currentTarget.getBoundingClientRect()
  const [above, below] = [-GAP_PX, GAP_PX].map((by) =>
    itemOf(document.elementFromPoint(left + width / 2, clientY + by)),
  )
  if (!above || !below) return null
  const { chatGroup } = above.dataset
  return chatGroup === below.dataset.chatGroup ? (chatGroup ?? null) : undefined
}

/**
 * Dragging a chat into a group, onto its heading or between its chats, and out
 * of one, anywhere else. The items say which group they stand in
 * (`data-chat-group`), so the rows themselves need to know nothing. A chat that
 * is moved among pins or a project's chats at the same time keeps that until it
 * comes over a group.
 */
export function useGroupDrag({
  groupOf,
  onEnterGroup,
  join,
  leave,
}: {
  groupOf: (id: string) => string | undefined
  /** It is over a group now: whatever else its place showed is off. */
  onEnterGroup: () => void
  join: (id: string, groupId: string) => void
  leave: (id: string) => void
}) {
  const [drag, setDrag] = useState<{ id: string; from?: string } | null>(null)
  const [over, setOver] = useState<string | null>(null)
  const reset = useCallback(() => {
    setDrag(null)
    setOver(null)
  }, [])
  // It can end anywhere, and its row may be gone by then.
  useEffect(() => {
    if (!drag) return
    window.addEventListener('dragend', reset)
    window.addEventListener('drop', reset)
    return () => {
      window.removeEventListener('dragend', reset)
      window.removeEventListener('drop', reset)
    }
  }, [drag, reset])
  return {
    id: drag?.id,
    /** The group a chat would join if it were let go now. */
    into: over || undefined,
    start(id: string, event: DragEvent) {
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData('application/x-iii-chat-list-item', id)
      // After the browser has taken the picture that follows the pointer.
      requestAnimationFrame(() => setDrag({ id, from: groupOf(id) }))
    },
    /** For the list, on the way down: a row may keep the event for itself. */
    track(event: DragEvent) {
      if (!drag) return
      const group = groupAt(event)
      if (group === undefined) return
      const next = group
        ? group === drag.from
          ? null
          : group
        : drag.from && OUT
      if ((next ?? null) === over) return
      setOver(next ?? null)
      if (next) onEnterGroup()
    },
    /** Whether letting go did something with a group. */
    drop(): boolean {
      if (!drag || over === null) {
        reset()
        return false
      }
      if (over === OUT) leave(drag.id)
      else join(drag.id, over)
      reset()
      return true
    },
  }
}
