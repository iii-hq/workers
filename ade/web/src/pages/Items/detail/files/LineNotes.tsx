// From T3 Code (MIT), see ade/NOTICE.
import { MessageSquare, Trash2, TriangleAlert } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { useItemActions } from '../item-actions'
import { forLines } from '../writing/material'
import { WritingHelp } from '../writing/WritingHelp'
import { CommentForm } from './CommentForm'
import { type CodeItem, useCode } from './code-context'
import { lineWords } from './lines'
import { OpenThere } from './OpenThere'
import {
  changeDrafts,
  type DraftComment,
  dropComments,
  isOld,
  keepComment,
  moveComment,
  ON_LINE,
  readDrafts,
  setWriting,
  useDrafts,
} from './review-drafts'
import { CARD, ThreadCard } from './ThreadCard'
import type { Notes } from './threads'

/** Everything under one line of the diff. */
export function LineNotes({ notes, item }: { notes: Notes; item: CodeItem }) {
  return (
    <div className="font-inter">
      {notes.why ? <NoPatch why={notes.why} item={item} /> : null}
      {notes.threads.map((thread) => (
        <ThreadCard key={thread.id} thread={thread} />
      ))}
      {notes.drafts.map((draft) => (
        <DraftCard key={draft.id} draft={draft} />
      ))}
      {notes.writing ? <Writing /> : null}
    </div>
  )
}

function NoPatch({ why, item }: { why: string; item: CodeItem }) {
  const { load } = useCode()
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 text-xs text-ink-faint">
      <span className="min-w-0 break-words">{why}</span>
      {item.file.no_patch === 'too_big' ? (
        <Button
          size="xs"
          variant="secondary"
          disabled={item.loading}
          onClick={() => load(item.id)}
        >
          {item.loading ? 'Reading…' : 'Read it'}
        </Button>
      ) : null}
      <OpenThere file={item.file} />
    </div>
  )
}

/** Said wherever a comment was written on an earlier commit. */
function Earlier({ children }: { children: ReactNode }) {
  return (
    <div className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-warn">
      <TriangleAlert aria-hidden className="size-4 shrink-0" />
      Written on an earlier commit{children}
    </div>
  )
}

export function DraftCard({
  draft: { id, on, body },
  showPlace = false,
}: {
  draft: DraftComment
  showPlace?: boolean
}) {
  const { drafts, read, again } = useCode()
  const now = again.get(id)
  return (
    <div className={`${CARD} border-dashed`}>
      <div className="flex items-center gap-2 text-xs text-ink-faint">
        <MessageSquare aria-hidden className="size-4 shrink-0" />
        <span className="min-w-0 truncate">
          {showPlace ? `${on.path}, ${lineWords(on)}` : 'Not sent yet'}
        </span>
        <IconButton
          size="xs"
          label="Discard this comment"
          className="ml-auto"
          onClick={() => dropComments(drafts, [id])}
        >
          <Trash2 />
        </IconButton>
      </div>
      <p dir="auto" className="mt-1 whitespace-pre-wrap break-words">
        {body}
      </p>
      {isOld(on, read) ? (
        <Earlier>
          , so it isn’t sent.
          {now ? (
            <Button
              size="xs"
              variant="secondary"
              onClick={() => moveComment(drafts, id, now)}
            >
              Place it on the same line
            </Button>
          ) : null}
        </Earlier>
      ) : null}
    </div>
  )
}

/** The comment being written, on its line or, without one, in the review. */
export function Writing() {
  const { drafts, read } = useCode()
  const { answer, me } = useItemActions()
  const { writing } = useDrafts(drafts)
  if (!writing) return null
  const write = (body: string) =>
    changeDrafts(drafts, (now) =>
      now.writing ? { ...now, writing: { ...now.writing, body } } : now,
    )
  const place = `${writing.on.path}, ${lineWords(writing.on)}`
  return (
    <div className={CARD}>
      <p className="mb-1.5 truncate text-xs text-ink-faint">{place}</p>
      <CommentForm
        label={`Comment on ${place}`}
        submit="Add to review"
        text={writing.body}
        discards
        onText={write}
        help={
          <WritingHelp
            kind="comment"
            name={ON_LINE}
            value={writing.body}
            read={() => readDrafts(drafts).writing?.body ?? ''}
            locked={false}
            material={(own) => forLines(answer, writing, own, me)}
            onChange={write}
          />
        }
        onSubmit={() => keepComment(drafts)}
        onCancel={() => setWriting(drafts, null)}
      />
      {isOld(writing.on, read) ? (
        <Earlier>. These lines may have changed.</Earlier>
      ) : null}
    </div>
  )
}
