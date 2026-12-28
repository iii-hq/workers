import { errorCode } from '@iii-dev/console-ui/format'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { modelNameFromId } from '@/components/chat/model-picker-presentation'
import { useWorkersChanged } from '@/hooks/use-workers-changed'
import { getIiiClient } from '@/lib/iii-client'

const ROOT = 'writing-worker'

export interface Writer {
  /**
   * Every model that may get a text of this kind here, in the order they are
   * asked. `null` when the worker can't say, or is one from before it could.
   */
  asks: readonly string[] | null
}

/** Who writes a text of `kind` that belongs to `scope`. `null` without a worker that does, and before that is known. */
export function useWriter(
  kind: string,
  scope: readonly string[] = [],
): Writer | null {
  const queries = useQueryClient()
  const { data } = useQuery({
    queryKey: [ROOT, scope],
    queryFn: async () => {
      const client = await getIiiClient()
      try {
        const { kinds } = await client.call<{
          kinds: { id: string; asks?: string[] | null }[]
        }>('writing::kinds', { scope: [...scope] })
        return kinds
      } catch (error) {
        if (errorCode(error) === 'function_not_found') return null
        throw error
      }
    },
  })
  useWorkersChanged({
    enabled: true,
    fnId: 'iii::console::writing::workers',
    onChange: () => void queries.invalidateQueries({ queryKey: [ROOT] }),
  })
  if (!data) return null
  return { asks: data.find(({ id }) => id === kind)?.asks ?? null }
}

/** Where a text goes when it is written, before anybody asks for one. */
export function goesTo({ asks }: Writer): string {
  if (!asks) return 'Goes to your Writing model'
  const [first, second, ...others] = asks.map(modelNameFromId)
  if (!first) return 'No model can write right now'
  if (!second) return `Goes to ${first}`
  const rest = others.length > 0 ? ` or ${others.length} more` : ''
  return `Goes to ${first}, or to ${second}${rest} if ${first} can’t write`
}
