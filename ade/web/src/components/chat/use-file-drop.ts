/**
 * Dropping a file, or a chat from the chat list, anywhere on a chat, and
 * pasting a file into it.
 *
 * Two things make this harder than an `onDrop` prop, and both were live
 * failures before this hook existed.
 *
 * The editor eats the event. A drop lands on the innermost element under the
 * cursor, which over the composer is Lexical's `contenteditable`, and its
 * plain-text plugin handles `dragover`/`drop`/`paste` on that element. React
 * props on an ancestor run afterwards, if at all. So the listeners here are
 * NATIVE and CAPTURE-phase: capture runs root to target, so a file drop is
 * claimed and stopped before the editor ever sees it. Text drags are left
 * alone — dragging a word out of the transcript into the composer still works.
 *
 * The target is the whole conversation, not the composer box. People drop a
 * screenshot onto the message they are reading, which is the transcript, a
 * hundred pixels above the box. Scoping the zone to the composer meant most
 * real drops hit nothing at all, which reads as "drag and drop does not work".
 * The zone is the enclosing chat pane, found from the composer's own node, so
 * two chats side by side keep separate zones and a worker page's own drop zone
 * is untouched.
 */

import { type RefObject, useEffect, useRef, useState } from 'react'
import { CHAT_DRAG_MIME, draggedChatId } from '@/lib/chat-drag'
import { findMentionProvider } from '@/lib/mentions/providers'
import { primeMentionView } from '@/lib/mentions/views'

/** Marks the chat pane. `ChatView` puts this on its root `<section>`. */
const CHAT_PANE_SELECTOR = '[data-chat-session-id]'

type DropKind = 'files' | 'chat'

/**
 * What a drag carries, `null` for anything else, such as selected text. During
 * a drag the browser withholds the data itself, so `types` is the only thing
 * to read.
 */
function dropKind(e: DragEvent): DropKind | null {
  // `types` is already a readonly array of strings, and this runs on every
  // `dragover` for the whole gesture, so there is nothing to copy it into.
  const types = e.dataTransfer?.types ?? []
  if (types.includes('Files')) return 'files'
  return types.includes(CHAT_DRAG_MIME) ? 'chat' : null
}

/**
 * The files a drop or a paste brings, and the names of the folders among them.
 * A folder comes as a `File` too, but one that cannot be read. Only the
 * event's own items say which it is, and only while the event runs.
 */
function takeFiles(data: DataTransfer | null): {
  files: File[]
  folders: string[]
} {
  const all = Array.from(data?.files ?? [])
  const items = Array.from(data?.items ?? []).filter(
    (item) => item.kind === 'file',
  )
  const isFolder = (index: number) =>
    items.length === all.length &&
    items[index].webkitGetAsEntry()?.isDirectory === true
  const files: File[] = []
  const folders: string[] = []
  for (const [index, file] of all.entries()) {
    if (isFolder(index)) folders.push(file.name)
    else files.push(file)
  }
  return { files, folders }
}

interface FileDropOptions {
  /** Any node inside the pane that should accept drops. */
  anchorRef: RefObject<HTMLElement | null>
  /** No attaching while the composer is blocked or a turn is locked. */
  disabled: boolean
  /** `folders`: the names of those that came along, which cannot be attached. */
  onFiles: (files: File[], folders: string[]) => void
  /** Whether this chat takes chat `id`; `null` = not known before the drop. */
  acceptsChat: (id: string | null) => boolean
  onChat: (id: string) => void
}

/** The mention provider a chat is named through: `@session(id="…")`. */
const SESSION_MENTION = 'session'

/**
 * Takes a dropped chat as the `@` menu has it: while a worker provides
 * `@session`, and never the chat the message is written in.
 */
export function mentionDroppedChat({
  sessionId,
  chatTitle,
  mention,
}: {
  sessionId: string | undefined
  /** The title of a known chat; absent = no chat can be dropped here. */
  chatTitle: ((id: string) => string | undefined) | undefined
  /** Writes the mention into the message. */
  mention: (provider: string, id: string) => void
}): Pick<FileDropOptions, 'acceptsChat' | 'onChat'> {
  return {
    acceptsChat: (id) =>
      chatTitle !== undefined &&
      findMentionProvider(SESSION_MENTION) !== undefined &&
      (id === null || (id !== sessionId && chatTitle(id) !== undefined)),
    onChat: (id) => {
      primeMentionView(SESSION_MENTION, { id, label: chatTitle?.(id) ?? id })
      mention(SESSION_MENTION, id)
    },
  }
}

/** What is being dragged over the pane, for the drop affordance. */
export function useFileDrop({
  anchorRef,
  disabled,
  onFiles,
  acceptsChat,
  onChat,
}: FileDropOptions): DropKind | null {
  const [dragging, setDragging] = useState<DropKind | null>(null)

  // Read through refs so a re-render never rebinds the listeners: rebinding
  // mid-drag drops the depth count and the highlight sticks on.
  const disabledRef = useRef(disabled)
  disabledRef.current = disabled
  const onFilesRef = useRef(onFiles)
  onFilesRef.current = onFiles
  const acceptsChatRef = useRef(acceptsChat)
  acceptsChatRef.current = acceptsChat
  const onChatRef = useRef(onChat)
  onChatRef.current = onChat

  useEffect(() => {
    const anchor = anchorRef.current
    if (!anchor) return
    const host = anchor.closest(CHAT_PANE_SELECTOR) ?? anchor

    // Depth counter, not a boolean: dragging across a child fires `dragleave`
    // on the element being left before `dragenter` on the one being entered,
    // so a boolean flickers the highlight off over every control in the pane.
    let depth = 0

    const refuses = (kind: DropKind) =>
      disabledRef.current ||
      (kind === 'chat' && !acceptsChatRef.current(draggedChatId()))

    // A file drag is consumed whether or not the composer will accept it.
    // Returning early while disabled leaves the browser's own handling in
    // place, and the browser's handling of a dropped PDF is to navigate to it:
    // the console is replaced by a document viewer and the conversation is
    // gone. Disabled means "do not attach", not "let the page eat itself".
    const handleDragEnter = (e: DragEvent) => {
      const kind = dropKind(e)
      if (!kind) return
      e.preventDefault()
      if (refuses(kind)) return
      depth += 1
      setDragging(kind)
    }

    const handleDragOver = (e: DragEvent) => {
      const kind = dropKind(e)
      if (!kind) return
      // Without a prevented `dragover` the browser never fires `drop` at all.
      e.preventDefault()
      e.stopPropagation()
      if (refuses(kind)) {
        // The pointer says no before the chat is let go.
        if (kind === 'chat' && e.dataTransfer) {
          e.dataTransfer.dropEffect = 'none'
        }
        return
      }
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
    }

    const handleDragLeave = (e: DragEvent) => {
      if (!dropKind(e)) return
      depth = Math.max(0, depth - 1)
      if (depth === 0) setDragging(null)
    }

    const handleDrop = (e: DragEvent) => {
      const kind = dropKind(e)
      if (!kind) return
      e.preventDefault()
      e.stopPropagation()
      depth = 0
      setDragging(null)
      if (disabledRef.current) return
      if (kind === 'chat') {
        const id = e.dataTransfer?.getData(CHAT_DRAG_MIME)
        if (id && acceptsChatRef.current(id)) onChatRef.current(id)
        return
      }
      const { files, folders } = takeFiles(e.dataTransfer)
      if (files.length + folders.length > 0) onFilesRef.current(files, folders)
    }

    // A screenshot pasted from the clipboard carries no text, and a file copied
    // from a file manager carries only its name as text — which would land in
    // the message beside its own chip. Consume the paste in both cases.
    const handlePaste = (e: ClipboardEvent) => {
      const { files, folders } = takeFiles(e.clipboardData)
      if (files.length + folders.length === 0) return
      e.preventDefault()
      e.stopPropagation()
      if (disabledRef.current) return
      onFilesRef.current(files, folders)
    }

    // `host` is an `Element`, whose overloads type every listener as taking a
    // bare `Event`; the drag and clipboard events are narrowed above.
    const bindings: Array<[string, EventListener]> = [
      ['dragenter', handleDragEnter as EventListener],
      ['dragover', handleDragOver as EventListener],
      ['dragleave', handleDragLeave as EventListener],
      ['drop', handleDrop as EventListener],
      ['paste', handlePaste as EventListener],
    ]
    for (const [type, listener] of bindings) {
      host.addEventListener(type, listener, true)
    }
    return () => {
      for (const [type, listener] of bindings) {
        host.removeEventListener(type, listener, true)
      }
    }
  }, [anchorRef])

  return disabled ? null : dragging
}
