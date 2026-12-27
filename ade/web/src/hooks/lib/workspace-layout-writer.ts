import { errorCode } from '@iii-dev/console-ui/format'
import type { QueryClient } from '@tanstack/react-query'
import { WindowLayout } from '@/lib/window-layout'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  WORKSPACE_CONFLICT,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import { SerializedConfigWriter } from './serialized-config-writer'

export const WORKSPACE_LAYOUT_QUERY_KEY = ['workspaceLayout'] as const

const writers = new WeakMap<QueryClient, SerializedConfigWriter>()
const layouts = new WeakMap<QueryClient, WindowLayout>()

/** This window's own layout, which the writer below changes. */
export function windowLayout(qc: QueryClient): WindowLayout {
  const existing = layouts.get(qc)
  if (existing) return existing
  const layout = new WindowLayout({
    readStored: fetchWorkspaceLayout,
    writeStored: setWorkspaceLayout,
  })
  layouts.set(qc, layout)
  return layout
}

/**
 * The one writer for this window's layout, and through it for the document the
 * ADE worker stores (`ade::workspace::get` / `set`).
 *
 * The layout used to share the `console` configuration entry — and its
 * writer — with the traces preferences. It now has its own store, so it gets
 * its own queue and cache entry: a tab switch must never rebase a saved-view
 * edit, and vice versa. Every read-modify-write of the layout still funnels
 * through this single writer, for the same reason as before: two writers
 * racing on one document lose whichever update reads first.
 */
export function workspaceLayoutWriter(qc: QueryClient): SerializedConfigWriter {
  const existing = writers.get(qc)
  if (existing) return existing
  const layout = windowLayout(qc)
  const writer: SerializedConfigWriter = new SerializedConfigWriter({
    readRemote: async () => {
      const value = await layout.read()
      if (layout.needsConfirming()) setTimeout(() => writer.enqueue((v) => v))
      return value
    },
    readForWrite: () => layout.readForWrite(),
    writeRemote: (value, base) => layout.write(value, base),
    readCached: () =>
      qc.getQueryData<WorkspaceLayoutValue | null>(WORKSPACE_LAYOUT_QUERY_KEY),
    publish: (value) => {
      qc.setQueryData(WORKSPACE_LAYOUT_QUERY_KEY, value)
    },
    cancelReads: () => {
      void qc.cancelQueries({
        queryKey: WORKSPACE_LAYOUT_QUERY_KEY,
        exact: true,
      })
    },
    // After a failed write the window's own copy counts again.
    onCommitError: () => {
      void qc.invalidateQueries({ queryKey: WORKSPACE_LAYOUT_QUERY_KEY })
    },
    // An agent's open or another window wrote between this read and write.
    retryOn: (error) => errorCode(error) === WORKSPACE_CONFLICT,
    maxAttempts: 10,
  })
  writers.set(qc, writer)
  return writer
}
