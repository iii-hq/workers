import type { HostFile, Tone } from '@iii-dev/native-ui'
import { follows } from '../../ui/src/order'
import type { Message } from './api'

/** What a message shows, computed here: the app only draws it. */
export interface Row {
  key: string
  /** 0: a message with its author, 1: one more of the same person, 2: something that happened, 3: where new ones begin. */
  kind: 0 | 1 | 2 | 3
  name: string
  at: number
  text: string
  hasText: boolean
  picture: HostFile | null
  aspect: number
  hasPicture: boolean
  files: string
  hasFiles: boolean
  reactions: string
  hasReactions: boolean
  replies: string
  hasReplies: boolean
  note: string
  noteTone: Tone
  hasNote: boolean
}

const PICTURES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif']
const LARGEST = 8 * 1024 * 1024

export const isPicture = (f: Message['files'][number]) => PICTURES.includes(f.mime) && f.size <= LARGEST

/** A file for the app to fetch by itself. It has no `key`: with one the app would keep what is private on the device. */
export const hostFile = (message: string, file: string): HostFile => ({
  fn: 'chat-client::file::part',
  payload: { message, file },
})

export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const kb = bytes / 1024
  return kb < 1024 ? `${Math.round(kb)} KB` : `${(kb / 1024).toFixed(1)} MB`
}

/** A line break of the person is a line break: in Markdown it would be a space. Code stays as it is. */
export function markdown(text: string): string {
  let code = false
  return text
    .split('\n')
    .map((line) => {
      if (/^\s*```/.test(line)) {
        code = !code
        return line
      }
      return code || line.trim() === '' ? line : `${line}  `
    })
    .join('\n')
}

function note(m: Message): [string, Tone] {
  if (m.error) return [`Not sent: ${m.error}`, 'danger']
  if (m.sending) return ['Waiting to be sent', 'muted']
  if (m.doubt === 'changed_key') return ['Written with a key you have not accepted. Check it on their page.', 'warning']
  if (m.doubt === 'removed_machine') return ['Written from a machine that was removed', 'warning']
  return m.edited && !m.deleted ? ['Edited', 'faint'] : ['', 'faint']
}

export function row(m: Message, before: Message | undefined, first: boolean): Row {
  const picture = m.deleted ? undefined : m.files.find(isPicture)
  const files = m.deleted ? [] : m.files.filter((f) => f !== picture)
  const [words, noteTone] = note(m)
  const reactions = m.reactions.map((r) => `${r.emoji} ${r.people.length}`).join('   ')
  const text = m.deleted ? '_This message was deleted_' : markdown(m.text)
  return {
    key: m.id,
    kind: m.happened ? 2 : !first && follows(before, m) ? 1 : 0,
    name: m.happened
      ? `${m.mine ? 'You' : m.person.display_name} ${m.happened}`
      : m.person.display_name + (m.agent ? ' · agent' : ''),
    at: m.at,
    text,
    hasText: text !== '',
    picture: picture ? hostFile(m.id, picture.id) : null,
    aspect: picture?.width && picture.height ? Math.min(3, Math.max(0.5, picture.width / picture.height)) : 1.5,
    hasPicture: !!picture,
    files: files.map((f) => `${f.name} · ${size(f.size)}`).join('\n'),
    hasFiles: files.length > 0,
    reactions,
    hasReactions: reactions !== '',
    replies: m.replies
      ? `${m.replies.count === 1 ? '1 reply' : `${m.replies.count} replies`}${m.replies.unread ? `, ${m.replies.unread} new` : ''}`
      : '',
    hasReplies: !!m.replies?.count,
    note: words,
    noteTone,
    hasNote: words !== '',
  }
}

const NEW: Row = {
  ...row(
    {
      id: 'new',
      person: { name: '', display_name: '' },
      files: [],
      reactions: [],
      text: '',
      at: 0,
    } as unknown as Message,
    undefined,
    true,
  ),
  key: 'new',
  kind: 3,
}

export function rows(messages: readonly Message[], newAfter: number): Row[] {
  const out: Row[] = []
  let marked = newAfter === 0
  messages.forEach((m, i) => {
    let first = false
    if (!marked && m.seq > newAfter && !m.mine) {
      marked = true
      // At the top of what was loaded there is nothing read above it to tell it from.
      if (i > 0) out.push(NEW)
      first = true
    }
    out.push(row(m, messages[i - 1], first))
  })
  return out
}
