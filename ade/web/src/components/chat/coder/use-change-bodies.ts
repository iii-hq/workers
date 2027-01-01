import { useEffect, useMemo, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import type { ChangeBodies, FileChange } from './file-changes'

export type ChangeBody =
  | { state: 'loading' }
  | { state: 'ready'; bodies: ChangeBodies }
  | { state: 'binary' }
  /** The worker no longer keeps this change, or never recorded it. */
  | { state: 'gone' }

interface ChangeDiffResponse {
  old_contents?: string | null
  new_contents?: string | null
  is_binary?: boolean
}

const LOADING: ChangeBody = { state: 'loading' }
const GONE: ChangeBody = { state: 'gone' }

/** What a change can show without asking: a new file is its whole body. */
function known(change: FileChange): ChangeBody | null {
  if (change.error) return GONE
  if (change.changeId) return null
  return change.kind === 'created' && change.content !== undefined
    ? { state: 'ready', bodies: { before: '', after: change.content } }
    : GONE
}

/** The text of every change before and after it, from `coder::change-diff`:
 *  the worker keeps what it wrote for a while, so an old one may be gone. */
export function useChangeBodies(
  changes: readonly FileChange[],
): readonly ChangeBody[] {
  const [loaded, setLoaded] = useState<ReadonlyMap<string, ChangeBody>>(
    () => new Map(),
  )
  const wanted = changes
    .filter((change) => !known(change))
    .map((change) => change.changeId as string)
    .join('\u0000')
  useEffect(() => {
    if (!wanted) return
    let live = true
    const settle = (id: string, body: ChangeBody) => {
      if (live) setLoaded((current) => new Map(current).set(id, body))
    }
    for (const id of new Set(wanted.split('\u0000'))) {
      getIiiClient()
        .then((client) =>
          client.call<ChangeDiffResponse>('coder::change-diff', {
            change_id: id,
          }),
        )
        .then((found) =>
          settle(
            id,
            found?.is_binary
              ? { state: 'binary' }
              : typeof found?.new_contents === 'string' ||
                  typeof found?.old_contents === 'string'
                ? {
                    state: 'ready',
                    bodies: {
                      before: found.old_contents ?? '',
                      after: found.new_contents ?? '',
                    },
                  }
                : GONE,
          ),
        )
        .catch(() => settle(id, GONE))
    }
    return () => {
      live = false
    }
  }, [wanted])
  return useMemo(
    () =>
      changes.map((change) => {
        const body =
          known(change) ?? loaded.get(change.changeId as string) ?? LOADING
        // A new file the worker forgot is still in the call's own arguments.
        return body.state === 'gone' &&
          !change.error &&
          change.kind === 'created' &&
          change.content !== undefined
          ? {
              state: 'ready' as const,
              bodies: { before: '', after: change.content },
            }
          : body
      }),
    [changes, loaded],
  )
}
