/**
 * What stands in a field besides its words: a change of a message, and what is being said aloud. It is kept above the
 * page that draws the field, for a window that is made narrower draws it anew.
 */
import { batch, createSignal, iii, onCleanup } from '@iii-dev/native-ui'
import type { Message } from './api'
import { createRecorder } from './recorder'
import { conversation } from './state'

/** A page of its own is on its way: the app was asked for it. */
const COMES_MS = 2_000

export const discards = () =>
  iii.ui.confirm({
    title: 'Discard your changes?',
    message: 'The message stays as it was.',
    confirm: 'Discard',
    destructive: true,
  })

/** Of what was passed on only the note is one's own. */
const ownWords = (m: Message) => (m.forward ? m.forward.note : m.said)

function createField(id: string) {
  const [editing, setEditing] = createSignal<Message | null>(null)
  const [edited, setEdited] = createSignal('')
  /** In a thread: the answer goes to the conversation, too. Off again after each. */
  const [also, setAlso] = createSignal(false)
  /** What stands over the words, for the list to go on above it. */
  const [stands, setStands] = createSignal('')
  const recorder = createRecorder(id)
  return {
    editing,
    edited,
    setEdited,
    also,
    setAlso,
    stands,
    setStands,
    recorder,
    /** On how many pages it is. */
    pages: 0,
    edit: (message: Message | null) => {
      // The words that are heard would go into the other message.
      if (message && recorder.isBegun()) iii.ui.toast('Send what you say first, or throw it away.')
      else
        batch(() => {
          setEdited(message ? ownWords(message) : '')
          setEditing(message)
        })
    },
    isChanged: () => {
      const message = editing()
      return !!message && edited().trim() !== ownWords(message).trim()
    },
  }
}
export type Field = ReturnType<typeof createField>

const fields = new Map<string, Field>()

/**
 * The field of a conversation or a thread, on the page that shows it. The app does not say that somebody is about to go
 * back: who left a change half done is asked once they went, and `back` leads them there when they want to go on.
 * `moves`: whether it goes from here to a page of its own, which is opened next.
 */
export function useField(key: string, id: string, back: () => void, moves: () => boolean): Field {
  const field = fields.get(key) ?? createField(id)
  fields.set(key, field)
  field.pages += 1
  const leave = async () => {
    if (field.pages > 0) return
    fields.delete(key)
    field.recorder.drop()
    if (!field.isChanged() || !conversation(id)?.member || (await discards())) return
    fields.set(key, field)
    back()
  }
  onCleanup(() => {
    field.pages -= 1
    if (moves()) setTimeout(() => void leave(), COMES_MS)
    else void leave()
  })
  return field
}
