import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useSyncExternalStore } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import { loadPartChoice, storePartChoice } from '@/lib/part-entries'
import type { PartKind, PartOffer, PartView } from '@/lib/parts/part-kind'

export function usePart<T extends PartOffer>(kind: PartKind<T>): PartView<T> {
  return useSyncExternalStore(kind.subscribe, kind.view, kind.view)
}

/** Keeps the choices in step with the engine. Mounted once for the page. */
export function PartChoices({ kinds }: { kinds: readonly PartKind[] }) {
  return kinds.map((kind) => <PartChoice key={kind.entry} kind={kind} />)
}

function PartChoice({ kind }: { kind: PartKind }) {
  const { entry } = kind
  const qc = useQueryClient()
  // Without the entry (an older ADE worker) each browser keeps its own.
  const { data, dataUpdatedAt } = useQuery({
    queryKey: [entry],
    queryFn: () => loadPartChoice(entry),
    staleTime: 30_000,
    retry: 1,
    refetchOnWindowFocus: true,
  })
  // biome-ignore lint/correctness/useExhaustiveDependencies: every answer counts, the same one too.
  useEffect(() => {
    if (data === undefined) return
    const save = async (value: string | null) => {
      await storePartChoice(entry, value)
      // Another device may have chosen since: what the engine has now counts,
      // not what was sent. This also ends a read that began before.
      void qc.invalidateQueries({ queryKey: [entry] })
    }
    kind.storeWith(save)
    kind.receive(data)
  }, [kind, entry, data, dataUpdatedAt, qc])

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
