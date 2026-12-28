// From T3 Code (MIT), see ade/NOTICE.
import { Button } from '@/components/shadcn/button'
import { type CodeItem, useCode } from './code-context'
import { OpenThere } from './OpenThere'
import { ThreadCard } from './ThreadCard'
import type { Notes } from './threads'

/** Everything under one line of the diff. */
export function LineNotes({ notes, item }: { notes: Notes; item: CodeItem }) {
  return (
    <div className="font-inter">
      {notes.why ? <NoPatch why={notes.why} item={item} /> : null}
      {notes.threads.map((thread) => (
        <ThreadCard key={thread.id} thread={thread} />
      ))}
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
