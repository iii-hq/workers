import { type DragEvent, useCallback, useEffect, useState } from 'react'

/** Over no group, for a chat that is in one: letting go takes it out. */
const OUT = ''

/** A place a chat can be let go in, as the items of the list name it. */
const GROUP = 'group:'
const PROJECT = 'project:'
export const groupPlace = (id: string) => GROUP + id
export const projectPlace = (id: string) => PROJECT + id

/** Farther than the gap between two rows. */
const GAP_PX = 3

const itemOf = (el: Element | null) =>
  el?.closest<HTMLElement>('[data-flip-key]')

/**
 * The group or project the pointer is over, or `null` for none. Between two
 * items, or in the list's margin beside them, it is the one they are both in,
 * and `undefined` where one part of the list ends: what held before still does.
 */
function placeAt({
  target,
  currentTarget,
  clientY,
}: DragEvent): string | null | undefined {
  const item = itemOf(target as Element)
  if (item) return item.dataset.place ?? null
  const { left, width } = currentTarget.getBoundingClientRect()
  const [above, below] = [-GAP_PX, GAP_PX].map((by) =>
    itemOf(document.elementFromPoint(left + width / 2, clientY + by)),
  )
  if (!above || !below) return null
  const { place } = above.dataset
  return place === below.dataset.place ? (place ?? null) : undefined
}

/**
 * Dragging a chat into a group or to another project, onto the heading or
 * between the chats there, and out of a group, anywhere else. The items say
 * where they stand (`data-place`), so the rows themselves need to know nothing.
 * A chat that is moved among pins or its project's chats at the same time keeps
 * that until it comes over another place.
 */
export function useGroupDrag({
  groupOf,
  mayJoin,
  projectOf,
  onEnter,
  join,
  leave,
  toProject,
}: {
  groupOf: (id: string) => string | undefined
  /** A side chat that was kept goes into no group. */
  mayJoin: (id: string) => boolean
  projectOf: (id: string) => string
  /** It is over another place now: whatever else its own showed is off. */
  onEnter: () => void
  join: (id: string, groupId: string) => void
  leave: (id: string) => void
  /** `grouped`: it is in a group, and leaves that too. */
  toProject: (id: string, projectId: string, grouped: boolean) => void
}) {
  const [drag, setDrag] = useState<{
    id: string
    /** The group it is in. */
    from?: string
    /** The project it is in, or that it is in none. */
    project: string
    mayJoin: boolean
  } | null>(null)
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
    // Its row went while it was dragged: then nobody hears the end.
    window.addEventListener('pointerdown', reset, true)
    return () => {
      window.removeEventListener('dragend', reset)
      window.removeEventListener('drop', reset)
      window.removeEventListener('pointerdown', reset, true)
    }
  }, [drag, reset])
  return {
    id: drag?.id,
    /** Where a chat would go if it were let go now. */
    into: over || undefined,
    start(id: string, event: DragEvent) {
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData('application/x-iii-chat-list-item', id)
      // After the browser has taken the picture that follows the pointer.
      const group = groupOf(id)
      const project = projectPlace(projectOf(id))
      requestAnimationFrame(() =>
        setDrag({
          id,
          from: group && groupPlace(group),
          project,
          mayJoin: mayJoin(id),
        }),
      )
    },
    /** For the list, on the way down: a row may keep the event for itself. */
    track(event: DragEvent) {
      if (!drag) return
      const at = placeAt(event)
      if (at === undefined) return
      const place = at?.startsWith(GROUP) && !drag.mayJoin ? null : at
      const next =
        place && place !== drag.project
          ? place === drag.from
            ? null
            : place
          : drag.from && OUT
      if ((next ?? null) === over) return
      setOver(next ?? null)
      if (next) onEnter()
    },
    /** Whether letting go put it somewhere. */
    drop(): boolean {
      if (!drag || over === null) {
        reset()
        return false
      }
      if (over === OUT) leave(drag.id)
      else if (over.startsWith(PROJECT))
        toProject(drag.id, over.slice(PROJECT.length), drag.from !== undefined)
      else join(drag.id, over.slice(GROUP.length))
      reset()
      return true
    },
  }
}
