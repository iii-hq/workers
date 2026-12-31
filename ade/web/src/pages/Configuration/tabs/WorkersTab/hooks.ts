/**
 * TanStack Query hooks for the worker configuration registry. Shares a
 * single key namespace (`['configuration', …]`) so mutations can target
 * everything that depends on a given id with one `invalidateQueries` call.
 */

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect } from 'react'
import { useWorkersChanged } from '@/hooks/use-workers-changed'
import { getDefaultBackend } from '@/lib/backend'
import { configurationFormFamily } from '@/lib/configuration-family'
import { notifyHarnessConfigSaved } from '@/lib/harness-config-events'
import { subscribeObserved } from '@/lib/observe-events'
import {
  type ConfigurationSchemaView,
  getConfiguration,
  getConfigurationSchema,
  type JsonValue,
  listConfigurations,
  MAX_SAVE_ATTEMPTS,
  type SetConfigurationPayload,
  type SetResponse,
  setConfiguration,
} from './api'

/* ------------------------------------------------------------------ */
/*  Query keys                                                         */
/* ------------------------------------------------------------------ */

const KEY_ROOT = ['configuration'] as const

export const configurationKeys = {
  all: KEY_ROOT,
  list: () => [...KEY_ROOT, 'list'] as const,
  schema: (id: string) => [...KEY_ROOT, 'schema', id] as const,
  /**
   * Raw value (env templates preserved). Used by the editor so saves are
   * lossless. Cached separately from the env-expanded preview below.
   */
  rawValue: (id: string) => [...KEY_ROOT, 'value', id, 'raw'] as const,
  /** Env-expanded value. Used by preview tooltips. */
  expandedValue: (id: string) =>
    [...KEY_ROOT, 'value', id, 'expanded'] as const,
}

/* ------------------------------------------------------------------ */
/*  Queries                                                            */
/* ------------------------------------------------------------------ */

export function useConfigurationsList() {
  return useQuery<ConfigurationSchemaView[]>({
    queryKey: configurationKeys.list(),
    queryFn: () => listConfigurations(),
  })
}

/** Browser-local handler id observing `engine::on-workers-changed`. */
const WORKER_REGISTRY_WATCH_FN = 'ade::workers-config-watch'
/** Browser-local handler id observing `configuration::on-updated`. */
const CONFIGURATION_WATCH_FN = 'iii::console::configuration-list-watch'

/**
 * Keep the worker configuration list fresh when workers are added or removed
 * out of band — e.g. `iii call compose::add worker=harness` run in a
 * terminal — purely off engine-hosted sources. No polling. A worker connects
 * before it registers its entry, so the list is re-pulled on both
 * `engine::on-workers-changed` and `configuration::on-updated`
 * registered/updated events.
 */
export function useWorkerRegistryReactivity(): void {
  const qc = useQueryClient()
  const enabled = getDefaultBackend().id === 'real'

  useWorkersChanged({
    enabled,
    fnId: WORKER_REGISTRY_WATCH_FN,
    onChange: () => {
      qc.invalidateQueries({ queryKey: configurationKeys.list() })
    },
  })

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let dispose: (() => void) | undefined
    // No configuration id in the filters: a per-id observer would hold that
    // entry's TTL slot (see waitForConfiguration).
    subscribeObserved<{ id?: string } | undefined>(
      'configuration::on-updated',
      {
        filters: {
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
      (event) => {
        qc.invalidateQueries({ queryKey: configurationKeys.list() })
        // An open form takes the change in under its own edits.
        if (event?.id) {
          qc.invalidateQueries({
            queryKey: configurationKeys.rawValue(event.id),
          })
        }
      },
      { handler: CONFIGURATION_WATCH_FN },
    )
      .then((off) => {
        if (cancelled) off()
        else dispose = off
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
      dispose?.()
    }
  }, [enabled, qc])
}

export function useConfigurationSchema(id: string | null | undefined) {
  return useQuery<ConfigurationSchemaView>({
    queryKey: configurationKeys.schema(id ?? ''),
    queryFn: () => getConfigurationSchema(id as string),
    enabled: !!id,
  })
}

export function useConfigurationValue(id: string | null | undefined) {
  return useQuery<JsonValue>({
    queryKey: configurationKeys.rawValue(id ?? ''),
    queryFn: () => getConfiguration(id as string, { raw: true }),
    enabled: !!id,
  })
}

/**
 * The entry as it is right now, for a save. The answer goes into the cache
 * `useConfigurationValue` shows, and a read of the page still under way is
 * dropped: it is older, and landing late it would pass for a change.
 */
export function useReadForSave(): (id: string) => Promise<JsonValue> {
  const qc = useQueryClient()
  return useCallback(
    async (id) => {
      const queryKey = configurationKeys.rawValue(id)
      const reads = () => qc.getQueryState(queryKey)?.dataUpdateCount
      let dropped = false
      try {
        for (let attempt = 1; ; attempt++) {
          dropped ||= qc.isFetching({ queryKey, exact: true }) > 0
          await qc.cancelQueries({ queryKey, exact: true })
          const before = reads()
          const value = await getConfiguration(id, { raw: true })
          if (reads() === before) {
            qc.setQueryData(queryKey, value)
            return value
          }
          // A read that began later answered first, so this one may be older.
          if (attempt >= MAX_SAVE_ATTEMPTS) {
            throw Object.assign(new Error('the value keeps changing'), {
              code: 'VALUE_CHANGED',
            })
          }
        }
      } catch (error) {
        if (dropped) void qc.invalidateQueries({ queryKey, exact: true })
        throw error
      }
    },
    [qc],
  )
}

/* ------------------------------------------------------------------ */
/*  Mutations                                                          */
/* ------------------------------------------------------------------ */

export function useSetConfiguration(id: string | null | undefined) {
  const qc = useQueryClient()
  return useMutation<SetResponse, Error, SetConfigurationPayload>({
    mutationFn: (payload) => setConfiguration(payload),
    onSuccess: (data, variables) => {
      const targetId = variables.id ?? id ?? ''
      if (targetId) {
        const entry =
          qc.getQueryData<ConfigurationSchemaView>(
            configurationKeys.schema(targetId),
          ) ??
          qc
            .getQueryData<ConfigurationSchemaView[]>(configurationKeys.list())
            ?.find((item) => item.id === targetId)
        notifyHarnessConfigSaved(
          entry ? configurationFormFamily(entry) : targetId,
        )
        // Until the read below answers, the cache would show the old value.
        qc.setQueryData(configurationKeys.rawValue(targetId), data.new_value)
        qc.invalidateQueries({
          queryKey: configurationKeys.rawValue(targetId),
        })
        qc.invalidateQueries({
          queryKey: configurationKeys.expandedValue(targetId),
        })
      }
      qc.invalidateQueries({ queryKey: configurationKeys.list() })
    },
  })
}
