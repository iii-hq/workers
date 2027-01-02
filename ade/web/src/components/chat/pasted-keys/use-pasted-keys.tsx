/**
 * What the composer does with a pasted key: it becomes a chip above the draft
 * instead of text in it, and one press keeps it out of the message.
 */

import {
  type ClipboardEvent as ReactClipboardEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
  useRef,
  useState,
} from 'react'
import {
  readPromptClipboard,
  writePromptClipboard,
} from '@/lib/attachments/prompt-clipboard'
import { detectPastedSecrets } from '@/lib/pasted-keys/detect'
import {
  addPastedKeys,
  doubledNames,
  keepPastedKeys,
  keepSecret,
  keptReference,
  removePastedKey,
  renamePastedKey,
  replaceWithPastedKey,
  takePastedText,
  usePastedKeys,
} from '@/lib/pasted-keys/store'
import { AddSecretDialog } from './AddSecretDialog'
import { KeptKeys } from './KeptKeys'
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
  /** Whether the agent here can open a private form; `null` = not known yet. */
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
  const prompt = readPromptClipboard(data)
  if (prompt) {
    // The words changed. Let the composer place the attachments at the caret.
    writePromptClipboard(rest, {
      ...prompt,
      attachments: prompt.attachments.map(({ offset: _, ...file }) => file),
    })
  }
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
  if (adding !== null && (!enabled || adding !== sessionId)) setAdding(null)
  const asTextUntil = useRef(0)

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
    // Not known yet counts as yes: once in the draft, the key is saved with it.
    if (enabled === false || sessionId === '' || asText) return
    // Also hears what is pasted into its menus, which are drawn elsewhere.
    if (!(target instanceof Element) || !shell.current?.contains(target)) return
    const editor = target.closest('[contenteditable="true"]')
    if (!editor) return
    const paste = detectPastedSecrets(event.clipboardData.getData('text/plain'))
    if (!paste) return
    event.preventDefault()
    event.stopPropagation()
    addPastedKeys(sessionId, paste.secrets)
    onCaught?.()
    if (
      paste.text !== '' ||
      event.clipboardData.files.length > 0 ||
      readPromptClipboard(event.clipboardData)
    ) {
      target.dispatchEvent(pasteOf(event.clipboardData, paste.text))
    }
  }

  /** Write each name once. */
  const refer = (names: readonly string[], write = append) => {
    const text = draft()
    const references = names
      .map(keptReference)
      .filter((reference) => !text.includes(reference))
    if (references.length > 0) write(references.join('\n'))
  }
  const keptNames = kept.map(({ name }) => name)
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
          const text = takePastedText(sessionId, id)
          if (text !== undefined) append(text)
        }}
        onRename={(id, name) => renamePastedKey(sessionId, id, name)}
        onReplace={(id) => replaceWithPastedKey(sessionId, id)}
      />
    )

  const strip = (
    <>
      {chips}
      {kept.length > 0 ? (
        <KeptKeys
          key={sessionId}
          sessionId={sessionId}
          items={kept}
          enabled={enabled === true}
        />
      ) : null}
      {adding === sessionId && enabled ? (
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
    capture: { onPasteCapture, onKeyDownCapture },
    holdsSend: () => {
      if (pending.length === 0) return false
      setRefusedWith(pending)
      return true
    },
  }
}
