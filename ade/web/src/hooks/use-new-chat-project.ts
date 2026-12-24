import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback } from 'react'
import {
  CONSOLE_CONFIG_QUERY_KEY,
  consoleConfigWriter,
} from '@/hooks/lib/console-config-writer'
import {
  type NewChatProject,
  parseNewChatProject,
  withNewChatProject,
} from '@/lib/ask-project'
import type { ConsoleConfigValue } from '@/lib/console-config'

/** The setting "Ask which project"; `available` once it can be saved. */
export function useNewChatProject(): {
  available: boolean
  value: NewChatProject
  save: (next: NewChatProject) => void
} {
  const qc = useQueryClient()
  const writer = consoleConfigWriter(qc)
  const { data } = useQuery<ConsoleConfigValue | null>({
    queryKey: CONSOLE_CONFIG_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    staleTime: 30_000,
    retry: 1,
  })
  const save = useCallback(
    (next: NewChatProject) => {
      qc.setQueryData(
        CONSOLE_CONFIG_QUERY_KEY,
        writer.enqueue((value) => withNewChatProject(value, next)),
      )
      // A write that failed is not kept on screen as if it had been saved.
      void writer
        .whenIdle()
        .then(() =>
          qc.invalidateQueries({ queryKey: CONSOLE_CONFIG_QUERY_KEY }),
        )
    },
    [qc, writer],
  )
  return { available: data != null, value: parseNewChatProject(data), save }
}
