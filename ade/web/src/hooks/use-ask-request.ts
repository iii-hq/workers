import {
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { listSavedFolders } from '@/lib/backend/folders'
import type { ChatCapabilities } from '@/lib/chat-capabilities'
import { type DraftStore, unsentChat } from '@/lib/new-chat-draft'
import { placeWasChosen } from '@/lib/new-chat-places'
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

/** Whoever has not been asked by then has started without an answer. */
const LET_GO_AFTER_MS = 3_000

/** Where somebody put the chat; empty while nobody did. */
const pickedPlace = (chat: Conversation) =>
  placeWasChosen(chat)
    ? JSON.stringify([chat.workingDir, chat.noProject, chat.projectId])
    : ''

/** The part of this chat's composer that is written in, not its buttons. */
const inComposer = (at: EventTarget | null, chatId: string) =>
  at instanceof Element &&
  at.closest('button') === null &&
  at
    .closest('.composer-shell')
    ?.closest('[data-chat-session-id]')
    ?.getAttribute('data-chat-session-id') === chatId

/** A dialog is open. Some stay in the page when they are closed. */
function isDialogOpen(): boolean {
  const dialogs = document.querySelectorAll(
    '[role="dialog"], [role="alertdialog"]',
  )
  return [...dialogs].some(
    (dialog) =>
      dialog.closest('[hidden], [inert], [data-closed]') === null &&
      dialog.checkVisibility?.() !== false,
  )
}

/** The person is at work somewhere else, or no longer sees this pane. */
function busyElsewhere(chatId: string, pane: HTMLElement | null): boolean {
  const at = document.activeElement
  return (
    isDialogOpen() ||
    (at?.matches(
      'input, textarea, select, iframe, [contenteditable="true"]',
    ) === true &&
      !inComposer(at, chatId)) ||
    pane?.closest('[inert]') != null ||
    pane?.checkVisibility?.() === false
  )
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
  pane,
  drafts,
  onAsk,
}: {
  settled: boolean
  chats: readonly Conversation[]
  /** The chat this pane shows. */
  shownId: string | null | undefined
  pane: RefObject<HTMLElement | null>
  drafts: DraftStore
  onAsk: (chatId: string) => void
}): (chatId: string) => void {
  const [request, setRequest] = useState<Request | null>(null)
  const waited = useRef(false)
  const placeAtFirst = useRef<string | null>(null)
  const store = useRef(drafts)
  store.current = drafts
  const textOf = (id: string) => store.current.getDraftText(id) ?? ''
  const filesOf = (id: string) =>
    store.current.getDraftAttachments(id)?.length ?? 0

  // On every render: a request is short-lived, and what it depends on is not
  // all state. Before paint, so letters typed at once go into the search.
  useLayoutEffect(() => {
    if (!request) return
    const { chatId, text, files } = request
    const chat = unsentChat(chats, chatId)
    const place = chat ? pickedPlace(chat) : ''
    placeAtFirst.current ??= place
    if (
      !chat ||
      shownId !== chatId ||
      textOf(chatId) !== text ||
      filesOf(chatId) !== files ||
      (place !== '' && place !== placeAtFirst.current) ||
      (waited.current && busyElsewhere(chatId, pane.current))
    ) {
      setRequest(null)
      return
    }
    waited.current = !settled
    if (!settled) return
    setRequest(null)
    onAsk(chatId)
  })

  // Only a request that has to wait is still there after the commit.
  // biome-ignore lint/correctness/useExhaustiveDependencies: textOf and filesOf read a ref.
  useEffect(() => {
    if (!request) return
    const { chatId } = request
    const letGo = () => setRequest(null)
    const onInput = (event: Event) => {
      const untouched = textOf(chatId) === '' && filesOf(chatId) === 0
      if (!untouched || !inComposer(event.target, chatId)) letGo()
    }
    // A click into a frame reaches this window only as a loss of focus, and
    // not every browser has named the frame by then.
    let looking: ReturnType<typeof setTimeout> | undefined
    const onBlur = () => {
      looking = setTimeout(() => {
        if (document.activeElement?.tagName === 'IFRAME') letGo()
      })
    }
    const timer = setTimeout(letGo, LET_GO_AFTER_MS)
    window.addEventListener('pointerdown', onInput, true)
    window.addEventListener('keydown', onInput, true)
    window.addEventListener('blur', onBlur)
    return () => {
      clearTimeout(timer)
      clearTimeout(looking)
      window.removeEventListener('pointerdown', onInput, true)
      window.removeEventListener('keydown', onInput, true)
      window.removeEventListener('blur', onBlur)
    }
  }, [request])

  return (chatId) => {
    waited.current = false
    placeAtFirst.current = null
    setRequest({ chatId, text: textOf(chatId), files: filesOf(chatId) })
  }
}
