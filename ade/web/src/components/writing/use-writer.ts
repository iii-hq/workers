import { errorCode } from '@iii-dev/console-ui/format'
import {
  keepPreviousData,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import {
  formatModelLabel,
  providerName,
} from '@/components/chat/model-picker-presentation'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

const ROOT = 'who-writes'
/** The router came or went, or somebody has changed which models write. */
const CHANGES = ['engine::on-functions-changed', 'configuration::on-updated']

type Kinds = { id: string; asks?: string[] | null }[]

export interface Writer {
  /**
   * Every model that may get a text of this kind here, in the order they are
   * asked. `null` when that isn't known.
   */
  asks: readonly string[] | null
}

/**
 * Who writes a text of `kind` that belongs to `scope`. `null` without a router
 * that writes, and before that is known. Without a `scope` that is known yet
 * nobody is named: a project's settings can lead to another model.
 */
export function useWriter(
  kind: string,
  scope: readonly string[] | null = [],
): Writer | null {
  const queries = useQueryClient()
  const { data, isError, isPlaceholderData } = useQuery({
    queryKey: [ROOT, scope ?? []],
    queryFn: async () => {
      const client = await getIiiClient()
      try {
        const { kinds } = await client.call<{ kinds: Kinds }>('router::kinds', {
          scope: [...(scope ?? [])],
        })
        return kinds
      } catch (error) {
        if (errorCode(error) === 'function_not_found') return null
        throw error
      }
    },
    // The row stays, and the focus in it, while another scope is read.
    placeholderData: keepPreviousData,
  })
  // A scope that can't be read has no data of its own, not even the placeholder.
  const [last, setLast] = useState<Kinds | null>()
  if (data !== undefined && data !== last) setLast(data)
  useEffect(() => {
    let isOver = false
    const ends: (() => void)[] = []
    for (const change of CHANGES)
      void subscribeObserved(change, {}, () => {
        void queries.invalidateQueries({ queryKey: [ROOT] })
      }).then(
        (end) => {
          if (isOver) end()
          else ends.push(end)
        },
        () => {
          // Read again with the next look at the page.
        },
      )
    return () => {
      isOver = true
      for (const end of ends) end()
    }
  }, [queries])
  const kinds = data === undefined && isError ? last : data
  if (!kinds) return null
  // Names of another scope, or from before a change that can't be read, may be
  // wrong.
  if (!scope || isError || isPlaceholderData) return { asks: null }
  return { asks: kinds.find(({ id }) => id === kind)?.asks ?? null }
}

/** `openai-codex::codex/gpt-6-luna` → `GPT-6 Luna (Codex)`: two services can have the same model. */
export function writerName(id: string): string {
  const [provider, ...rest] = id.split('::')
  const model = rest.join('::').split('/').at(-1)
  if (!model) return id
  // Versions are written with a hyphen there: `haiku-5-5`.
  const name = formatModelLabel(model.replace(/\b(\d)-(?=\d\b)/g, '$1.'))
  return `${name} (${providerName(provider)})`
}

/** Where a text goes when it is written, before anybody asks for one. */
export function goesTo({ asks }: Writer): string {
  if (!asks) return 'Goes to the model your Writing settings lead to'
  const [first, second, ...others] = asks.map(writerName)
  if (!first) return 'No model can write right now'
  if (!second) return `Goes to ${first}`
  const rest = others.length > 0 ? ` or ${others.length} more` : ''
  return `Goes to ${first}, or to ${second}${rest} if that one can’t write`
}
