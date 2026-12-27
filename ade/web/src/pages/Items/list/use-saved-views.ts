import { errorMessage } from '@iii-dev/console-ui/format'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { getIiiClient } from '@/lib/iii-client'
import type { ItemKind } from '../types'
import { type View, viewFrom } from './view'

export interface SavedView {
  id: string
  name: string
  view: View
}

async function call<Answer>(name: string, input: Record<string, unknown>) {
  const client = await getIiiClient()
  return client.call<Answer>(`ade::saved-views::${name}`, input)
}

const NONE: SavedView[] = []

/**
 * The views saved on the server, the same in every browser. A change names only
 * what changes in one view, so two windows don't undo each other's.
 */
export function useSavedViews(kind: ItemKind) {
  const queries = useQueryClient()
  const queryKey = ['items', 'saved-views', kind]
  const query = useQuery({
    queryKey,
    queryFn: async () => {
      const { views } = await call<{ views: SavedView[] }>('list', { kind })
      return views.map(({ id, name, view }) => ({
        id,
        name,
        view: viewFrom(kind, view),
      }))
    },
  })
  const change = useMutation({
    mutationFn: ({ name, input }: { name: string; input: object }) =>
      call(name, { kind, ...input }),
    // Also after a failure: it may have been saved all the same.
    onSettled: () => queries.invalidateQueries({ queryKey }),
  })
  const run = (name: string, input: object) =>
    change.mutateAsync({ name, input }).then(
      () => true,
      () => false,
    )
  const words = (error: unknown) => (error ? errorMessage(error) : null)
  return {
    views: query.data ?? NONE,
    /** Whether they are known: a new name can only be compared then. */
    ready: query.data !== undefined,
    busy: change.isPending,
    /** Why they could not be read, and why the last change was not done. */
    unread: words(query.error),
    undone: words(change.error),
    /** Read them again, and forget what went wrong before. */
    refresh: () => {
      // One on its way still has to say how it ended.
      if (!change.isPending) change.reset()
      void query.refetch()
    },
    /** Resolves to whether it was done. */
    save: (view: SavedView) => run('save', view),
    change: (id: string, what: Partial<Pick<SavedView, 'name' | 'view'>>) =>
      run('change', { id, ...what }),
    remove: (id: string) => run('delete', { id }),
  }
}
