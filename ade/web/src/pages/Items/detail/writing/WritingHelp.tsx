import { type InfiniteData, useQueryClient } from '@tanstack/react-query'
import { useMemo } from 'react'
import { useWriter } from '@/components/writing/use-writer'
import { useWriting, type Written } from '@/components/writing/use-writing'
import { WritingRow } from '@/components/writing/WritingRow'
import { useWritingScope } from '@/hooks/use-writing-scope'
import { getIiiClient } from '@/lib/iii-client'
import { itemFilesKey } from '../../api/queries'
import type { FilesAnswer } from '../../types'
import {
  historyIn,
  readDrafts,
  setHistory,
  useDrafts,
} from '../files/review-drafts'
import { useItemActions } from '../item-actions'
import type { Own, WritingKind } from './material'
import { hidesParts } from './visible'

/** The worker ends by itself before that. */
const TIMEOUT_MS = 120_000

/**
 * Under a box of an item, inside its form: Generate, Shorter, Try again and
 * Undo. There is nothing to see without a worker that writes.
 */
export function WritingHelp({
  kind,
  name,
  value,
  read,
  locked,
  from = '',
  isRewrite = false,
  material,
  onChange,
  finish = (text) => text,
}: {
  kind: WritingKind
  /** What the text goes by in the drafts. */
  name: string
  value: string
  /** As it is kept right now. */
  read: () => string
  locked: boolean
  /** The text the box began with, where one was there. */
  from?: string
  /** Whether one was there, also when it is gone by now. */
  isRewrite?: boolean
  material: (own: Own, files: readonly FilesAnswer[]) => string
  onChange: (text: string) => void
  finish?: (text: string) => string
}) {
  const { worker, answer, drafts } = useItemActions()
  const { host, scope: place, id, title, branch } = answer.item
  const queries = useQueryClient()
  const writer = useWriter(kind)
  const { scope, readScope } = useWritingScope(host, place, writer !== null)
  const writing = useWriting({
    value,
    onChange,
    read,
    locked,
    history: historyIn(useDrafts(drafts), name),
    onHistory: (history) => setHistory(drafts, name, history),
    write: async ({ own, revision }) => {
      // Only what the code tab has read, nothing is asked for.
      const files =
        queries.getQueryData<InfiniteData<FilesAnswer>>(
          itemFilesKey(worker, id, branch?.head_sha),
        )?.pages ?? []
      const text = material({ text: own, isRewrite }, files)
      const where = await readScope()
      const client = await getIiiClient()
      const isTitled = kind === 'pull-request'
      const written = await client.call<Written>(
        `ade::texts::${kind}`,
        {
          text,
          scope: where,
          ...revision,
          // As it was written: with its title above it.
          ...(revision && isTitled
            ? { previous: `${title}\n\n${revision.previous}` }
            : {}),
        },
        { timeoutMs: TIMEOUT_MS },
      )
      return { ...written, text: finish(written.text) }
    },
  })
  const isHiding = useMemo(() => hidesParts(from), [from])
  if (isHiding)
    return writer ? (
      <p className="text-xs text-ink-faint">
        This text has parts that the page doesn’t show, such as marks of bots.
        They would be lost if it was written anew.
      </p>
    ) : null
  return <WritingRow writing={writing} kind={kind} scope={scope} />
}

/** What a box of the drafts holds right now. */
export const readAnswer = (drafts: string, name: string) => () =>
  readDrafts(drafts).answers[name] ?? ''
