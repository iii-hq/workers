import { lazy, Suspense } from 'react'
import { useIsOpenerNeeded } from '@/lib/open-item'

const Accounts = lazy(() =>
  import('@/pages/Items/beside').catch(() => ({ default: () => null })),
)

/** Lets a pull request in a chat open in the console; draws nothing. */
export function ItemOpener() {
  return useIsOpenerNeeded() ? (
    <Suspense fallback={null}>
      <Accounts />
    </Suspense>
  ) : null
}
