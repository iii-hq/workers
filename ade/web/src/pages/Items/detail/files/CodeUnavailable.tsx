// From T3 Code (MIT), see ade/NOTICE.
import { TriangleAlert } from '@iii-workers/icons'
import { EmptyState } from '@/components/ui/EmptyState'
import type { Item, Problem } from '../../types'
import { webUrl } from '../ServiceLink'

const TITLES: Partial<Record<Problem['code'], string>> = {
  rate_limited: 'The service lets nobody ask right now',
  timeout: 'The service took too long',
  not_signed_in: 'Nobody is signed in',
  forbidden: 'This account can’t see the code',
  head_moved: 'New commits arrived',
  base_moved: 'It goes into another branch now',
}

/** Instead of the diff when there is nothing at all to show. */
export function CodeUnavailable({
  problem,
  item,
  onRetry,
}: {
  problem: Problem
  item: Item
  onRetry: () => void
}) {
  const url = webUrl(item.url)
  return (
    <div role="alert">
      <EmptyState
        icon={TriangleAlert}
        title={TITLES[problem.code] ?? 'The code couldn’t be read'}
        description={problem.message}
        actions={[
          { label: 'Try again', onClick: onRetry },
          ...(url
            ? [
                {
                  label: `Open on ${item.host}`,
                  onClick: () => window.open(url, '_blank', 'noopener'),
                },
              ]
            : []),
        ]}
      />
    </div>
  )
}
