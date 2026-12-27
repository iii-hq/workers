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
  keptReference,
  keptValues,
  removePastedKey,
  renamePastedKey,
  replaceWithPastedKey,
  usePastedKeys,
} from '@/lib/pasted-keys/store'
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
  readonly draft: () => string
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
  draft,
}: Options): {
  strip: ReactNode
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
    if (paste.text !== '' || event.clipboardData.files.length > 0) {
      target.dispatchEvent(pasteOf(event.clipboardData, paste.text))
    }
  }

  const keep = () => {
    const text = draft()
    const references = keepPastedKeys(sessionId)
      .map(keptReference)
      .filter((reference) => !text.includes(reference))
    if (references.length > 0) append(references.join('\n'))
    tellSecretCards(shell.current?.closest('[data-chat-session-id]'))
  }

  const strip =
    pending.length === 0 ? null : (
      <PastedKeys
        items={pending}
        canKeep={enabled}
        doubled={doubledNames(chat)}
        takenNames={[...kept.keys(), ...pending.map(({ name }) => name)]}
        note={
          refusedWith !== pending
            ? null
            : enabled !== false
              ? SEND_NOTE
              : 'Paste the key as it is or remove it, then send.'
        }
        onKeep={keep}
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

  return {
    strip,
    capture: { onPasteCapture, onKeyDownCapture },
    holdsSend: () => {
      if (pending.length === 0) return false
      setRefusedWith(pending)
      return true
    },
  }
}
