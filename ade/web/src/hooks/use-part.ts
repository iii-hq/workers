import { useSyncExternalStore } from 'react'
import type { PartKind, PartOffer, PartView } from '@/lib/parts/part-kind'

export function usePart<T extends PartOffer>(kind: PartKind<T>): PartView<T> {
  return useSyncExternalStore(kind.subscribe, kind.view, kind.view)
}
