import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useRef } from 'react'
import { itemKey } from '../api/queries'
import type { ItemAnswer, ItemRow } from '../types'

/**
 * An item that was moved is read under another `id` than it was opened with,
 * and goes on under that one.
 */
export function useMove(
  worker: string,
  from: string,
  latest: ItemAnswer | undefined,
  onMoved?: (row: ItemRow) => void,
) {
  const queries = useQueryClient()
  const goOn = useRef(onMoved)
  useEffect(() => {
    goOn.current = onMoved
  }, [onMoved])
  useEffect(() => {
    if (!latest || latest.item.id === from || !goOn.current) return
    const { item } = latest
    // It may have been open under that one already, and be newer there.
    const [readAt = 0, there = 0] = [from, item.id].map(
      (id) => queries.getQueryState(itemKey(worker, id))?.dataUpdatedAt,
    )
    if (readAt > there)
      queries.setQueryData(itemKey(worker, item.id), latest, {
        updatedAt: readAt,
      })
    goOn.current({ ...item, worker })
  }, [latest, from, worker, queries])
}
