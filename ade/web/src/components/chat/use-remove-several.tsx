import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
import {
  getRemovalPreview,
  type RemovalPreview,
} from '@/lib/sessions/removal-preview'
import type { Conversation } from '@/types/chat'

/** So many chats are looked at at once: each is a few reads. */
const AT_ONCE = 4

const named = (chats: readonly { title: string }[]) =>
  chats.map(({ title }) => `“${title || 'untitled chat'}”`).join(', ')

/** Deletes chats together, after one question that names those at work. */
export function useRemoveSeveral({
  chats,
  remove,
}: {
  chats: readonly Conversation[]
  remove: (id: string) => Promise<void>
}): {
  ask: (ids: readonly string[]) => void
  checking: boolean
  dialog: ReactNode
} {
  const latest = useRef(chats)
  useEffect(() => {
    latest.current = chats
  })
  const [checking, setChecking] = useState(false)
  const [asked, setAsked] = useState<readonly RemovalPreview[]>([])
  const [open, setOpen] = useState(false)
  const busy = useRef(false)

  const ask = useCallback((ids: readonly string[]) => {
    if (busy.current) return
    const found = latest.current.filter((c) => ids.includes(c.id))
    const check = async () => {
      const previews: RemovalPreview[] = []
      for (let at = 0; at < found.length; at += AT_ONCE)
        previews.push(
          ...(await Promise.all(
            found.slice(at, at + AT_ONCE).map(getRemovalPreview),
          )),
        )
      return previews
    }
    if (found.length === 0) return
    busy.current = true
    setChecking(true)
    tellListFailure(null)
    check()
      .then(
        (previews) => {
          setAsked(previews)
          setOpen(true)
        },
        // Nothing is deleted that could not be looked at.
        (error) =>
          tellListFailure(`The chats were not deleted: ${errText(error)}`),
      )
      .finally(() => {
        busy.current = false
        setChecking(false)
      })
  }, [])

  const confirm = async () => {
    const stay: { chat: RemovalPreview; why: string }[] = []
    for (const chat of asked)
      try {
        await remove(chat.id)
      } catch (error) {
        stay.push({ chat, why: errText(error) })
      }
    if (stay.length === 0) return
    // The question stays, for those that are left.
    setAsked(stay.map(({ chat }) => chat))
    throw new Error(
      `Not deleted: ${stay.map(({ chat, why }) => `${named([chat])} (${why})`).join(', ')}`,
    )
  }

  const works = asked.filter((chat) => chat.hasRunningWork)
  const dialog = (
    <ConfirmDialog
      open={open}
      onOpenChange={setOpen}
      title={
        asked.length === 1 ? 'Delete chat?' : `Delete ${asked.length} chats?`
      }
      description={
        <>
          {asked.some((chat) => chat.hasChildren)
            ? 'They and their subagent chats will be permanently deleted. '
            : 'They will be permanently deleted. '}
          {works.length > 0
            ? `${named(works)} still ${works.length === 1 ? 'works: its' : 'work: their'} work will be stopped first. `
            : null}
          This cannot be undone.
        </>
      }
      confirmLabel={works.length > 0 ? 'Stop and delete' : 'Delete'}
      busyLabel="Deleting…"
      tone="danger"
      onConfirm={confirm}
    />
  )
  return { ask, checking, dialog }
}
