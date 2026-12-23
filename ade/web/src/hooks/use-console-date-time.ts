import {
  type DateTimePreferences,
  parseDateTime,
  publishDateTimeFormat,
} from '@iii-dev/console-ui/format'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useLayoutEffect } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

// configuration::set replaces a whole document. Only display preferences
// belong here, so a save can never revert a concurrent runtime edit.
const id = 'console-date-time'
const queryKey = [id] as const

async function readPreferences() {
  const client = await getIiiClient()
  const entry = await client.call<{ value: unknown }>('configuration::get', {
    id,
    raw: true,
  })
  // A custom configuration name could already occupy this id. Never
  // replace an unrelated document with just the two display fields.
  const value = entry.value
  if (
    value &&
    typeof value === 'object' &&
    Object.keys(value).some((key) => key !== 'date' && key !== 'clock')
  ) {
    throw new Error('The date and time entry contains unrelated settings.')
  }
  return parseDateTime(value)
}

export function useDateTimePreferences() {
  return useQuery({
    queryKey,
    queryFn: readPreferences,
    staleTime: 30_000,
    retry: 1,
    refetchOnWindowFocus: true,
  })
}

export function useSaveDateTime() {
  const qc = useQueryClient()
  return useMutation({
    // Serialize rapid choices and re-read the other field before every write.
    scope: { id },
    mutationFn: async (patch: Partial<DateTimePreferences>) => {
      const value = { ...(await readPreferences()), ...patch }
      const client = await getIiiClient()
      await client.call('configuration::set', { id, value })
      return value
    },
    onSuccess: async (value) => {
      await qc.cancelQueries({ queryKey })
      qc.setQueryData(queryKey, value)
    },
    // Keep the last confirmed value on failure, even if this read also fails.
    onSettled: () => {
      void qc.invalidateQueries({ queryKey })
    },
  })
}

/** One subscription for the whole page, including independently bundled workers. */
export function ConsoleDateTime() {
  const qc = useQueryClient()
  const { data } = useDateTimePreferences()
  useLayoutEffect(() => {
    publishDateTimeFormat(data)
  }, [data])

  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    const refresh = () => {
      void qc.invalidateQueries({ queryKey })
    }
    async function watch() {
      const off = await subscribeObserved(
        'configuration::on-updated',
        {
          filters: {
            'input.id': { $eq: id },
            'input.event_type': { $eq: 'configuration:updated' },
          },
        },
        refresh,
      )
      if (cancelled) off()
      else {
        dispose = off
        refresh()
      }
    }
    // Without an observer, the query still refreshes on focus.
    void watch().catch(() => undefined)
    return () => {
      cancelled = true
      dispose?.()
    }
  }, [qc])
  return null
}
