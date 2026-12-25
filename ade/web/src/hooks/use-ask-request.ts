import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { listSavedFolders } from '@/lib/backend/folders'
import type { ChatCapabilities } from '@/lib/chat-capabilities'
import { type DraftStore, unsentChat } from '@/lib/new-chat-draft'
import type { Conversation } from '@/types/chat'

/** Whether the saved folders are known. A failed read is tried again. */
export function useSavedFoldersRead(
  caps: Pick<ChatCapabilities, 'loaded' | 'folders'>,
): { state: 'pending' | 'read' | 'failed'; retry: () => void } {
  const [state, setState] = useState<'pending' | 'read' | 'failed'>('pending')
  const latest = useRef(0)
  const read = useCallback(() => {
    const seq = ++latest.current
    const settle = (next: 'read' | 'failed') => () => {
      if (seq === latest.current) setState(next)
    }
    setState('pending')
    listSavedFolders().then(settle('read'), settle('failed'))
  }, [])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a harness that came up later has the folders.
  useEffect(() => {
    if (caps.loaded) read()
  }, [caps.loaded, caps.folders, read])
  const retry = useCallback(() => {
    if (state === 'failed') read()
  }, [state, read])
  return { state, retry }
}

interface Request {
  chatId: string
  text: string
  files: number
}

/**
 * A new chat's question, remembered until it can be decided. It is let go
 * once the person writes, attaches, sends or does something else: the list
 * never opens over somebody at work.
 */
export function useAskRequest({
  settled,
  chats,
  shownId,
  drafts,
  onAsk,
}: {
  settled: boolean
  chats: readonly Conversation[]
  /** The chat this pane shows. */
  shownId: string | null | undefined
  drafts: DraftStore
  onAsk: (chatId: string) => void
}): (chatId: string) => void {
  const [request, setRequest] = useState<Request | null>(null)
  const waited = useRef(false)
  const textOf = (id: string) => drafts.getDraftText(id) ?? ''
  const filesOf = (id: string) => drafts.getDraftAttachments(id)?.length ?? 0

  // On every render: a request is short-lived, and what it depends on is not
  // all state. Before paint, so letters typed at once go into the search.
  useLayoutEffect(() => {
    if (!request) return
    const { chatId, text, files } = request
    const busyElsewhere =
      waited.current &&
      (document.querySelector('[role="dialog"], [role="alertdialog"]') !==
        null ||
        document.activeElement?.matches('input, textarea') === true)
    if (
      !unsentChat(chats, chatId) ||
      shownId !== chatId ||
      textOf(chatId) !== text ||
      filesOf(chatId) !== files ||
      busyElsewhere
    ) {
      setRequest(null)
      return
    }
    waited.current = !settled
    if (!settled) return
    setRequest(null)
    onAsk(chatId)
  })

  return (chatId) => {
    waited.current = false
    setRequest({ chatId, text: textOf(chatId), files: filesOf(chatId) })
  }
}
