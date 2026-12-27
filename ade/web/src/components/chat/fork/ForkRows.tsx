import { GitFork } from '@iii-workers/icons'
import { useContext, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { useMentionView } from '@/lib/mentions/views'
import { requestChatMessageFocus } from '@/lib/trace-links'
import { WorkerMentionPill } from '../mentions/WorkerMentionPill'
import { ForkContext, type Original } from './fork-links'

// viewport: phone chrome — the sm utilities here are the 48px phone touch
// targets.

/** More copies than this at one reply fold into their number. */
const SHOWN = 3

function ChatPill({
  id,
  entryId,
  opens,
}: {
  id: string
  entryId?: string
  opens: string
}) {
  return (
    <WorkerMentionPill
      name="session"
      id={id}
      openOnClick
      opens={opens}
      onOpen={() => {
        if (entryId) requestChatMessageFocus({ sessionId: id, entryId })
      }}
      className="max-sm:h-control-touch"
    />
  )
}

/** The folder a chat works in, from its session's record. */
function folderOf(record: unknown): string | null {
  const metadata = (record as { metadata?: unknown } | undefined)?.metadata
  const scope = (metadata as { fs_scope?: { root?: unknown } } | undefined)
    ?.fs_scope
  return typeof scope?.root === 'string' ? scope.root : null
}

/** Between what was copied and what is new: "Forked from ‹chat›". */
export function ForkedFrom({ original }: { original: Original }) {
  const state = useMentionView('session', original.id)
  const gone = state.status === 'missing'
  // Both chats change the same files.
  const sameFolder =
    original.folder !== null &&
    state.status === 'ready' &&
    folderOf(state.view.data) === original.folder
  return (
    <div
      data-forked-from={original.id}
      className="my-2 flex w-full min-w-0 items-center gap-3"
    >
      <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
      <div className="flex min-w-0 flex-wrap items-center justify-center gap-x-1.5 gap-y-1 font-sans text-xs text-ink-faint">
        <GitFork aria-hidden className="size-4 shrink-0" />
        {gone ? (
          <span>Forked from a deleted chat</span>
        ) : (
          <>
            <span className="shrink-0">Forked from</span>
            <ChatPill
              id={original.id}
              entryId={original.entryId}
              opens="Forked from"
            />
            {sameFolder ? <span>· Both work in the same folder</span> : null}
          </>
        )}
      </div>
      <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
    </div>
  )
}

/** Under a reply that was forked: the copies made of it. */
function Copies({ ids }: { ids: readonly string[] }) {
  const [open, setOpen] = useState(false)
  const folded = ids.length > SHOWN
  return (
    <>
      {folded ? (
        <Pressable
          aria-expanded={open}
          onClick={() => setOpen((shown) => !shown)}
          className="inline-flex items-center gap-1.5 rounded-md px-1 py-0.5 font-sans text-xs text-ink-faint hover:bg-surface-hover hover:text-ink max-sm:min-h-control-touch"
        >
          <GitFork aria-hidden className="size-4 shrink-0" />
          {ids.length} forks from here
        </Pressable>
      ) : null}
      {folded && !open
        ? null
        : ids.map((id) => (
            <div
              key={id}
              data-fork-of-here={id}
              className="flex max-w-full min-w-0 items-center gap-1.5 px-1 py-0.5 font-sans text-xs text-ink-faint"
            >
              <GitFork aria-hidden className="size-4 shrink-0" />
              <span className="shrink-0">Open fork</span>
              <ChatPill id={id} opens="Open fork" />
            </div>
          ))}
    </>
  )
}

/** What stands under one row of the chat; nothing for most of them. */
export function ForkLinesUnder({ messageId }: { messageId: string }) {
  const links = useContext(ForkContext)
  if (!links) return null
  const copies = links.copies.get(messageId)
  const original = links.original?.under === messageId ? links.original : null
  const forking = [...links.forking.values()].includes(messageId)
  if (!copies && !original && !forking) return null
  return (
    <>
      {copies || forking ? (
        <div className="flex w-full flex-col items-start gap-0.5">
          {copies ? <Copies ids={copies} /> : null}
          {forking ? (
            <span
              data-forking=""
              className="inline-flex items-center gap-1.5 px-1 py-0.5 font-sans text-xs text-ink-faint motion-safe:animate-pulse"
            >
              <GitFork aria-hidden className="size-4 shrink-0" />
              Forking…
            </span>
          ) : null}
        </div>
      ) : null}
      {original ? <ForkedFrom original={original} /> : null}
    </>
  )
}
