import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useRef, useState } from 'react'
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
  /** It has been read, or cannot be: until then `value` is only the default. */
  settled: boolean
  value: NewChatProject
  save: (next: NewChatProject) => Promise<void>
  /** The last change did not reach the engine. */
  failed: boolean
} {
  const qc = useQueryClient()
  const writer = consoleConfigWriter(qc)
  const { data, status } = useQuery<ConsoleConfigValue | null>({
    queryKey: CONSOLE_CONFIG_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    staleTime: 30_000,
    retry: 1,
  })
  const [failed, setFailed] = useState(false)
  const latest = useRef(0)
  const save = useCallback(
    async (next: NewChatProject) => {
      const seq = ++latest.current
      const read = () =>
        qc.getQueryData<ConsoleConfigValue | null>(CONSOLE_CONFIG_QUERY_KEY)
      setFailed(false)
      qc.setQueryData(
        CONSOLE_CONFIG_QUERY_KEY,
        writer.enqueue((value) => withNewChatProject(value, next)),
      )
      if (await writer.lastStored()) return
      // Not stored, or its answer was lost: what is there is read. What the page
      // shows can be another change that was not stored either.
      const stored = await writer
        .readForQuery()
        .catch(() =>
          withNewChatProject(
            read() ?? {},
            parseNewChatProject(writer.lastKnown()),
          ),
        )
      if (seq !== latest.current) return
      qc.setQueryData(CONSOLE_CONFIG_QUERY_KEY, stored)
      setFailed(parseNewChatProject(stored) !== next)
    },
    [qc, writer],
  )
  return {
    available: data != null,
    settled: status !== 'pending',
    value: parseNewChatProject(data),
    save,
    failed,
  }
}
