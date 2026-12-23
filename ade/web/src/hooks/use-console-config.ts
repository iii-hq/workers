import { useQuery, useQueryClient } from '@tanstack/react-query'
import {
  CONSOLE_CONFIG_QUERY_KEY,
  consoleConfigWriter,
} from '@/hooks/lib/console-config-writer'
import type { ConsoleConfigValue } from '@/lib/console-config'

export function useConsoleConfig() {
  const qc = useQueryClient()
  const writer = consoleConfigWriter(qc)
  return useQuery<ConsoleConfigValue | null>({
    queryKey: CONSOLE_CONFIG_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    staleTime: 30_000,
    retry: 1,
    refetchOnWindowFocus: true,
  })
}
