/**
 * What the composer does with a pasted key: it becomes a chip above the draft
 * instead of text in it, and one press keeps it out of the message.
 */

import {
  type ClipboardEvent as ReactClipboardEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from 'react'
import { readPromptClipboard } from '@/lib/attachments/prompt-clipboard'
import { onSecretCard, tellSecretCards } from '@/lib/pasted-keys/card'
import { detectPastedSecrets } from '@/lib/pasted-keys/detect'
import {
  addPastedKeys,
  doubledNames,
  forgetKept,
  keepPastedKeys,
  keepSecret,
  keptReference,
  keptValues,
  removePastedKey,
  renamePastedKey,
  replaceWithPastedKey,
  usePastedKeys,
} from '@/lib/pasted-keys/store'
import { AddSecretDialog } from './AddSecretDialog'
import { PastedKeys } from './PastedKeys'

/** How long after its keys a "paste as text" may arrive. */
const PASTE_AS_TEXT_MS = 1000

const SEND_NOTE =
  'Keep the key out of the chat, paste it as it is or remove it, then send.'

interface Options {
  /** The composer's root, inside its chat's pane. */
  readonly shell: RefObject<HTMLElement | null>
  /** The chat; none = nothing is caught. */
  readonly sessionId: string | undefined
  /** Whether the agent here can ask for a secret by name; `null` = not known yet. */
  readonly enabled: boolean | null
  /** Writes at the end of the draft, set off by a space. */
  readonly append: (text: string) => void
  /** Writes where the caret was last, or at the end. */
  readonly insert: (text: string) => void
  readonly draft: () => string
  /** A key was caught: what is written is no longer what an earlier Enter meant. */
  readonly onCaught?: () => void
}

/** `data` with `text` for its words, and its files. */
function pasteOf(data: DataTransfer, text: string): ClipboardEvent {
  const rest = new DataTransfer()
  rest.setData('text/plain', text)
  for (const file of Array.from(data.files)) rest.items.add(file)
  const event = new ClipboardEvent('paste', {
    bubbles: true,
    cancelable: true,
    composed: true,
  })
  // Firefox takes no `clipboardData` in the constructor and leaves it empty.
  Object.defineProperty(event, 'clipboardData', { value: rest })
  return event
}

export function usePastedKeysInDraft({
  shell,
  sessionId = '',
  enabled,
  append,
  insert,
  draft,
  onCaught,
}: Options): {
  strip: ReactNode
  /** Opens the dialog for a secret of any kind; absent where no agent could ask for it. */
  addSecret?: () => void
  /** The secrets this chat keeps on this page, by name: never a value. Empty
   *  where no agent could ask for one. */
  names: readonly string[]
  /** Writes the reference to one of `names` where the caret was, as adding it does. */
  referTo: (name: string) => void
  /** Goes on the shell, so it is heard before the editor is. */
  capture: {
    onPasteCapture: (event: ReactClipboardEvent) => void
    onKeyDownCapture: (event: ReactKeyboardEvent) => void
  }
  /** True when a key is still undecided: nothing is sent, and the strip says why. */
  holdsSend: () => boolean
} {
  const chat = usePastedKeys(sessionId)
  const { pending, kept } = chat
  /** The keys that were there when the send was refused. */
  const [refusedWith, setRefusedWith] = useState<typeof pending | null>(null)
  /** The chat a secret is being added to. */
  const [adding, setAdding] = useState<string | null>(null)
  // It doesn't come back by itself when the agent changes again.
  if (adding !== null && enabled === false) setAdding(null)
  const asTextUntil = useRef(0)

  useEffect(() => {
    const pane = shell.current?.closest('[data-chat-session-id]')
    if (!pane || sessionId === '') return
    const stop = onSecretCard(pane, (card) => {
      if (card.sessionId !== sessionId) return
      if (card.state === 'saved') return forgetKept(sessionId, card.names)
      const values = keptValues(sessionId, card.names)
      if (Object.keys(values).length > 0) card.fill(values)
    })
    // One may have asked before this composer was here.
    tellSecretCards(pane)
    return stop
  }, [shell, sessionId])

  const onKeyDownCapture = (event: ReactKeyboardEvent) => {
    if (
      event.shiftKey &&
      (event.metaKey || event.ctrlKey) &&
      (event.code === 'KeyV' || event.key?.toLowerCase() === 'v')
    ) {
      asTextUntil.current = Date.now() + PASTE_AS_TEXT_MS
    }
  }

  const onPasteCapture = (event: ReactClipboardEvent) => {
    const asText = Date.now() < asTextUntil.current
    asTextUntil.current = 0
    const { target } = event
    if (!enabled || sessionId === '' || asText) return
    // Also hears what is pasted into its menus, which are drawn elsewhere.
    if (!(target instanceof Element) || !shell.current?.contains(target)) return
    const editor = target.closest('[contenteditable="true"]')
    // A copied message brings its files' places in its words: it stays whole.
    if (!editor || readPromptClipboard(event.clipboardData)) return
    const paste = detectPastedSecrets(event.clipboardData.getData('text/plain'))
    if (!paste) return
    event.preventDefault()
    event.stopPropagation()
    addPastedKeys(sessionId, paste.secrets)
    onCaught?.()
    if (paste.text !== '' || event.clipboardData.files.length > 0) {
      target.dispatchEvent(pasteOf(event.clipboardData, paste.text))
    }
  }

  /** Names kept secrets in the message, and tells an open card of them. */
  const refer = (names: readonly string[], write = append) => {
    const text = draft()
    const references = names
      .map(keptReference)
      .filter((reference) => !text.includes(reference))
    if (references.length > 0) write(references.join('\n'))
    tellSecretCards(shell.current?.closest('[data-chat-session-id]'))
  }
  const keptNames = [...kept.keys()]
  const pendingNames = pending.map(({ name }) => name)

  const chips =
    pending.length === 0 ? null : (
      <PastedKeys
        items={pending}
        canKeep={enabled}
        doubled={doubledNames(chat)}
        takenNames={[...keptNames, ...pendingNames]}
        note={
          refusedWith !== pending
            ? null
            : enabled !== false
              ? SEND_NOTE
              : 'Paste the key as it is or remove it, then send.'
        }
        onKeep={() => refer(keepPastedKeys(sessionId))}
        onRemove={(id) => removePastedKey(sessionId, id)}
        onPlain={(id) => {
          const key = pending.find((item) => item.id === id)
          if (!key) return
          removePastedKey(sessionId, id)
          append(key.text)
        }}
        onRename={(id, name) => renamePastedKey(sessionId, id, name)}
        onReplace={(id) => replaceWithPastedKey(sessionId, id)}
      />
    )

  const strip = (
    <>
      {chips}
      {adding === sessionId && enabled !== false ? (
        <AddSecretDialog
          takenNames={pendingNames}
          keptNames={keptNames}
          onAdd={(name, value) => {
            keepSecret(sessionId, name, value)
            refer([name], insert)
          }}
          onClose={() => setAdding(null)}
        />
      ) : null}
    </>
  )

  return {
    strip,
    addSecret:
      enabled && sessionId !== '' ? () => setAdding(sessionId) : undefined,
    names: enabled && sessionId !== '' ? keptNames : [],
    referTo: (name) => {
      if (!kept.has(name)) return
      // Picked again it is written again: a message can name one twice.
      insert(keptReference(name))
      tellSecretCards(shell.current?.closest('[data-chat-session-id]'))
    },
    capture: { onPasteCapture, onKeyDownCapture },
    holdsSend: () => {
      if (pending.length === 0) return false
      setRefusedWith(pending)
      return true
    },
  }
}
