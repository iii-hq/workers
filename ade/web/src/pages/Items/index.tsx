import { CircleDot, GitPullRequest, RefreshCw } from '@iii-workers/icons'
import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { EmptyState } from '@/components/ui/EmptyState'
import { IconButton } from '@/components/ui/IconButton'
import {
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
} from '@/components/ui/PageChrome'
import { cn } from '@/lib/utils'
import { lookAgain } from './api/fresh'
import { useItemSources, useItemsChange, useItemWorkers } from './api/queries'
import { ItemsList } from './list/ItemsList'
import type { ItemKind, ItemRow } from './types'

const PAGES = {
  pull_request: { title: 'Pull requests', icon: GitPullRequest },
  issue: { title: 'Issues', icon: CircleDot },
} as const

export interface ItemsPageProps {
  kind: ItemKind
  visible: boolean
  onRequestClose: () => void
}

/** Only what a browser opens as a page. */
const openThere = ({ url }: ItemRow) => {
  if (/^https?:\/\//i.test(url)) window.open(url, '_blank', 'noopener')
}

/**
 * The pull requests page and the issues page: what is open on every service a
 * worker has lists for. The only way into this folder.
 */
export default function ItemsPage({
  kind,
  visible,
  onRequestClose,
}: ItemsPageProps) {
  const queries = useQueryClient()
  const { workers, isPending, error, refetch } = useItemWorkers()
  const {
    sources,
    failed,
    isPending: readsSources,
  } = useItemSources(kind, workers, visible)
  useItemsChange(kind, workers, visible)
  const reading = useIsFetching({ queryKey: ['items'] }) > 0
  const { title, icon: Icon } = PAGES[kind]

  return (
    <PageShell>
      <PageHeader
        icon={<Icon />}
        title={title}
        actions={
          <IconButton
            label="Look again"
            disabled={reading || workers.length === 0}
            onClick={() => void lookAgain(queries, ['items'])}
          >
            <RefreshCw className={cn(reading && 'motion-safe:animate-spin')} />
          </IconButton>
        }
        onClose={onRequestClose}
      />
      <PageBody>
        {workers.length === 0 ? (
          <PageMain>
            {isPending ? null : error ? (
              <EmptyState
                title="Could not ask which services are connected"
                description={error.message}
                action={{ label: 'Try again', onClick: () => void refetch() }}
              />
            ) : (
              <EmptyState
                icon={Icon}
                title="No service offers this list yet"
                description="It comes with the worker of a service such as GitHub. Install one, or update the one you have."
              />
            )}
          </PageMain>
        ) : (
          <PageMain>
            <ItemsList
              kind={kind}
              workers={workers}
              sources={sources}
              sourceProblems={failed}
              readsSources={readsSources}
              visible={visible}
              onSelect={openThere}
            />
          </PageMain>
        )}
      </PageBody>
    </PageShell>
  )
}
