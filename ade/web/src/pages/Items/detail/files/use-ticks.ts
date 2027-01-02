import { type InfiniteData, useQueryClient } from '@tanstack/react-query'
import { useState, useSyncExternalStore } from 'react'
import { runAction } from '../../api/calls'
import type { ChangedFile, FilesAnswer } from '../../types'
import { findAction } from '../allowed-actions'
import { failureOf } from './actions'
import { createTicks } from './ticks'

const withTick = (answer: FilesAnswer, path: string, viewed: boolean) =>
  answer.files.some((file) => file.path === path)
    ? {
        ...answer,
        files: answer.files.map((file) =>
          file.path === path ? { ...file, viewed, changed_since: false } : file,
        ),
      }
    : answer

/** The "Viewed" boxes of one item. */
export function useTicks(
  worker: string,
  id: string,
  onFailure: (text: string) => void,
) {
  const queries = useQueryClient()
  const [ticks] = useState(() =>
    createTicks({
      done: (path, viewed) => {
        queries.setQueriesData<InfiniteData<FilesAnswer>>(
          { queryKey: ['items', 'files', worker, id] },
          (data) =>
            data && {
              ...data,
              pages: data.pages.map((page) => withTick(page, path, viewed)),
            },
        )
        const threads = { queryKey: ['items', 'threads', worker, id] }
        // One that began before this tick would take it back.
        const isReading = queries.isFetching(threads) > 0
        queries.setQueriesData<FilesAnswer>(
          threads,
          (data) => data && withTick(data, path, viewed),
        )
        if (isReading) void queries.invalidateQueries(threads)
      },
      failed: (path, error) =>
        onFailure(`“Viewed” wasn’t kept for ${path}. ${failureOf(error)}`),
    }),
  )
  const pressed = useSyncExternalStore(ticks.subscribe, ticks.read)
  return {
    isViewed: (file: ChangedFile) =>
      pressed.get(file.path) ?? (file.viewed === true && !file.changed_since),
    hasChanged: (file: ChangedFile) =>
      file.changed_since === true && !pressed.has(file.path),
    tick: (file: ChangedFile, viewed: boolean) => {
      const action = findAction(file.can, 'view_file')
      if (!action) return
      const field = action.needs?.find(({ of }) => of === 'boolean')?.field
      ticks.press(file.path, viewed, (wanted) =>
        runAction(action, { [field ?? 'viewed']: wanted }),
      )
    },
  }
}
