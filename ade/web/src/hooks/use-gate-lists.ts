import { useCallback, useEffect, useRef, useState } from 'react'
import { LOOK_AGAIN_MS, reasonOf } from '@/lib/backend/approval-gate-config'
import {
  GATE_LIST_LABEL,
  type GateListChange,
  type GateListsView,
  loadGateLists,
  saveGateListChanges,
  withGateListChanges,
} from '@/lib/backend/approval-gate-lists'
import { noteSave } from '@/lib/save-notices'

export interface GateListsState {
  /** The stored lists with the changes still being saved; null until read,
   *  and again when they could not be read. */
  view: GateListsView | null
  loadError: string | null
  saving: boolean
  reload: () => void
  change: (change: GateListChange) => void
}

function named(changes: readonly GateListChange[]): string {
  return changes
    .map(({ list, entry, listed }) =>
      listed
        ? `${entry} on "${GATE_LIST_LABEL[list]}"`
        : `${entry} off "${GATE_LIST_LABEL[list]}"`,
    )
    .join(', ')
}

/**
 * The person's lists on the approval gate. A change shows at once and goes
 * to the gate's stored entry; one that isn't in it afterwards is taken back
 * and named, with the reason (`save-notices`). Changes made while a save runs
 * go together in the next one.
 */
export function useGateLists(): GateListsState {
  const [stored, setStored] = useState<GateListsView | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [unsaved, setUnsaved] = useState<readonly GateListChange[]>([])
  const waiting = useRef<GateListChange[]>([])
  const running = useRef(false)
  const lookAgain = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(lookAgain.current), [])

  const reload = useCallback(async () => {
    setLoadError(null)
    try {
      setStored(await loadGateLists())
    } catch (error) {
      setStored(null)
      setLoadError(reasonOf(error))
    }
  }, [])

  useEffect(() => {
    void reload()
  }, [reload])

  const saveWaiting = async () => {
    running.current = true
    // A branch of the tree reports its functions one by one: take them all.
    await Promise.resolve()
    while (waiting.current.length > 0) {
      let batch = waiting.current
      waiting.current = []
      const result = await saveGateListChanges(batch)
      const { lists, missing } = result
      if (lists) {
        setStored((view) => (view ? { ...view, lists } : view))
      } else {
        // Nobody knows what is stored: what waits isn't tried either.
        batch = [...batch, ...waiting.current]
        waiting.current = []
        setStored(null)
        setLoadError(result.notSaved ?? "The lists can't be read")
      }
      noteSave(result, named(lists ? missing : batch))
      if (!result.known) {
        clearTimeout(lookAgain.current)
        lookAgain.current = setTimeout(() => void reload(), LOOK_AGAIN_MS)
      }
      setUnsaved((changes) => changes.filter((item) => !batch.includes(item)))
    }
    running.current = false
  }

  const change = (next: GateListChange) => {
    // Without the stored lists nothing is known to change.
    if (!stored) return
    waiting.current.push(next)
    setUnsaved((changes) => [...changes, next])
    if (!running.current) void saveWaiting()
  }

  return {
    view: stored && {
      ...stored,
      lists: withGateListChanges(stored.lists, unsaved),
    },
    loadError,
    saving: unsaved.length > 0,
    reload: () => void reload(),
    change,
  }
}
