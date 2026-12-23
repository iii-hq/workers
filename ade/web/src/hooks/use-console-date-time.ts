import {
  type DateTimePreferences,
  parseDateTime,
  publishDateTimeFormat,
} from '@iii-dev/console-ui/format'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useLayoutEffect } from 'react'
import { formatIds, isFormatConfiguration } from '@/lib/date-time-configuration'
import { subscribeObserved } from '@/lib/observe-events'
import {
  getConfiguration,
  getConfigurationSchema,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'

type Field = keyof DateTimePreferences

async function checkEntry(id: string) {
  const entry = await getConfigurationSchema(id)
  if (entry.id !== id || !isFormatConfiguration(entry)) {
    throw new Error('The format entry belongs to another worker.')
  }
}

export function useFormatField<K extends Field>(field: K) {
  const id = formatIds[field]
  return useQuery({
    queryKey: [id],
    queryFn: async () => {
      await checkEntry(id)
      const value = await getConfiguration(id)
      return parseDateTime({ [field]: value })[field]
    },
    staleTime: 30_000,
    retry: 1,
    refetchOnWindowFocus: true,
  })
}

export function useSaveFormat<K extends Field>(field: K) {
  const qc = useQueryClient()
  const id = formatIds[field]
  const queryKey = [id]
  return useMutation({
    scope: { id },
    mutationFn: async (value: DateTimePreferences[K]) => {
      await checkEntry(id)
      await setConfiguration({ id, value })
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
  const { data: date } = useFormatField('date')
  const { data: clock } = useFormatField('clock')
  useLayoutEffect(() => {
    publishDateTimeFormat({ date, clock })
  }, [date, clock])

  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    const refresh = () => {
      for (const id of Object.values(formatIds)) {
        void qc.invalidateQueries({ queryKey: [id] })
      }
    }
    async function watch() {
      const off = await subscribeObserved(
        'configuration::on-updated',
        {
          filters: {
            'input.id': { $in: Object.values(formatIds) },
            'input.event_type': {
              $in: ['configuration:registered', 'configuration:updated'],
            },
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
