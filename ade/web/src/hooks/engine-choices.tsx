import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import type { ChoiceValue, EngineChoice } from '@/lib/kept-choice'
import { subscribeObserved } from '@/lib/observe-events'
import { loadChoice, storeChoice } from '@/lib/part-entries'

/** Keeps the choices in step with the engine. Mounted once for the page. */
export function EngineChoices({
  choices,
}: {
  choices: readonly EngineChoice[]
}) {
  return choices.map((choice) => <Follow key={choice.entry} choice={choice} />)
}

function Follow({ choice }: { choice: EngineChoice }) {
  const { entry } = choice
  const qc = useQueryClient()
  // Without the entry (an older ADE worker) each browser keeps its own.
  const { data, dataUpdatedAt } = useQuery({
    queryKey: [entry],
    queryFn: () => loadChoice(entry),
    staleTime: 30_000,
    retry: 1,
    refetchOnWindowFocus: true,
  })
  // biome-ignore lint/correctness/useExhaustiveDependencies: every answer counts, the same one too.
  useEffect(() => {
    if (data === undefined) return
    const save = async (value: ChoiceValue | null) => {
      await storeChoice(entry, value)
      // Another device may have chosen since: what the engine has now counts,
      // not what was sent. This also ends a read that began before.
      void qc.invalidateQueries({ queryKey: [entry] })
    }
    choice.storeWith(save)
    choice.receive(data)
  }, [choice, entry, data, dataUpdatedAt, qc])

  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    let offConnection: (() => void) | undefined
    const refresh = () => void qc.invalidateQueries({ queryKey: [entry] })
    // Nothing else says that an engine is back.
    getIiiClient().then(
      (client) => {
        if (cancelled) return
        offConnection = client.addConnectionStateListener((state) => {
          if (state === 'connected') refresh()
        })
      },
      () => undefined,
    )
    subscribeObserved(
      'configuration::on-updated',
      {
        filters: {
          'input.id': { $eq: entry },
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
      refresh,
    ).then(
      (off) => {
        if (cancelled) return off()
        dispose = off
        refresh()
      },
      // Without an observer, the query still refreshes on focus.
      () => undefined,
    )
    return () => {
      cancelled = true
      dispose?.()
      offConnection?.()
    }
  }, [entry, qc])
  return null
}
