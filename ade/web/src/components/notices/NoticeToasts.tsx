/**
 * The toasts of the chat notices. From T3 Code
 * (apps/web/src/components/ThreadNotificationCoordinator.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: which ones are up is decided in `lib/notices`, this only
 * draws them.
 */
import {
  CircleAlert,
  CircleCheck,
  MessageCircleQuestionMark,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useSyncExternalStore } from 'react'
import { toastManager } from '@/components/ui/Toast'
import type { NoticeDesk } from '@/lib/notices/desk'
import type { Notice, NoticeKind } from '@/lib/notices/harness'
import { noticeTitle } from '@/lib/notices/words'

/** "Done" goes by itself; the rest stays until it is settled or closed. */
export const DONE_TOAST_MS = 5_000

const ICON: Record<NoticeKind, ReactNode> = {
  done: <CircleCheck aria-hidden className="size-4 text-ok" />,
  'needs-you': (
    <MessageCircleQuestionMark aria-hidden className="size-4 text-warn" />
  ),
  limit: <CircleAlert aria-hidden className="size-4 text-warn" />,
  failed: <CircleAlert aria-hidden className="size-4 text-alert" />,
}

export function NoticeToasts({
  desk,
  name,
}: {
  desk: NoticeDesk
  name: (notice: Notice) => string | undefined
}) {
  const toasts = useSyncExternalStore(desk.subscribe, desk.toasts)
  /** What is up here, by the toast's id, and the name it says. */
  const up = useRef(new Map<string, { notice: Notice; name: string }>())

  const put = (id: string, notice: Notice, name: string) =>
    // One that is up keeps its place and changes its words.
    toastManager.add({
      id,
      timeout: 0,
      priority: notice.kind === 'done' ? 'low' : 'high',
      title: noticeTitle(notice),
      description: name,
      data: {
        leadingIcon: ICON[notice.kind],
        dismissAfterVisibleMs:
          notice.kind === 'done' ? DONE_TOAST_MS : undefined,
        onReadable: (readable) => desk.readable(notice, readable),
      },
      // Closed by the person or by its time, not because it went.
      onClose: () => {
        if (up.current.get(id)?.notice === notice) desk.dismiss(notice)
      },
      // Several chats are in the list beside it already.
      actionProps: notice.chats
        ? { children: '' }
        : { children: 'Open chat', onClick: () => desk.open(notice) },
    })

  // With every drawing: the names in them change by themselves.
  useEffect(() => {
    const ids = new Set(toasts.map(({ key }) => toastId(key)))
    for (const id of [...up.current.keys()]) {
      if (ids.has(id)) continue
      up.current.delete(id)
      toastManager.close(id)
    }
    for (const { key, notice } of toasts) {
      const id = toastId(key)
      const said = name(notice) ?? ''
      const was = up.current.get(id)
      if (was?.notice === notice && was.name === said) continue
      up.current.set(id, { notice, name: said })
      put(id, notice, said)
    }
  })

  useEffect(() => {
    const shown = up.current
    return () => {
      const ids = [...shown.keys()]
      shown.clear()
      for (const id of ids) toastManager.close(id)
    }
  }, [])

  return null
}

/** News has a toast of its own, so it comes to the front. */
const toastId = (key: string) => `notice:${key}`
