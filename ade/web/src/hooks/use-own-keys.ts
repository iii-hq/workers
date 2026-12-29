import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useLayoutEffect } from 'react'
import {
  CONSOLE_CONFIG_QUERY_KEY,
  consoleConfigWriter,
} from '@/hooks/lib/console-config-writer'
import type { ConsoleConfigValue } from '@/lib/console-config'
import { getIiiClient } from '@/lib/iii-client'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { readOwnKeys, setOwnKeys, withKeys } from '@/lib/keybindings/own-keys'
import { subscribeObserved } from '@/lib/observe-events'

const SECTION = 'keybindings'

function useConsoleConfig() {
  const qc = useQueryClient()
  const writer = consoleConfigWriter(qc)
  return useQuery<ConsoleConfigValue | null>({
    queryKey: CONSOLE_CONFIG_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    staleTime: 30_000,
    retry: 1,
  })
}

/** Keeps the person's own keys as the ADE's configuration entry has them,
 *  also when it was changed on another device or by hand. */
export function ConsoleOwnKeys() {
  const qc = useQueryClient()
  const { data } = useConsoleConfig()
  useLayoutEffect(() => {
    // Not read yet, or the engine is away: the last ones hold.
    if (data) setOwnKeys(readOwnKeys(data[SECTION]))
  }, [data])
  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    const refresh = () =>
      void qc.invalidateQueries({ queryKey: CONSOLE_CONFIG_QUERY_KEY })
    async function watch() {
      const id = await resolveConfigurationId(await getIiiClient(), 'ade')
      const off = await subscribeObserved(
        'configuration::on-updated',
        {
          filters: {
            'input.id': { $in: [id] },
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

/** Gives an action other keys on this platform, or with `null` its default
 *  ones; `undefined` where the engine keeps no configuration. */
export function useSaveKeys():
  | ((id: string, keys: readonly string[] | null) => void)
  | undefined {
  const qc = useQueryClient()
  const { data } = useConsoleConfig()
  const save = useCallback(
    (id: string, keys: readonly string[] | null) => {
      const writer = consoleConfigWriter(qc)
      const next = writer.enqueue((value) => {
        const { [SECTION]: section, ...rest } = value
        const left = withKeys(section, id, shortcutPlatform(), keys)
        return left ? { ...rest, [SECTION]: left } : rest
      })
      qc.setQueryData(CONSOLE_CONFIG_QUERY_KEY, next)
      // A write that failed is taken back by what the engine has.
      void writer
        .whenIdle()
        .then(() =>
          qc.invalidateQueries({ queryKey: CONSOLE_CONFIG_QUERY_KEY }),
        )
    },
    [qc],
  )
  return data ? save : undefined
}
