import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import type { MineListing } from './MineView'

export interface SetupRow {
  id: string
  kind: Exclude<MineListing['items'][number]['kind'], 'memories'> | 'memory' | 'browser_setting'
  name: string
  state: 'new' | 'same' | 'differs' | 'only_named'
  theirs: Record<string, string>
  here: Record<string, string>
  harmless: boolean
  hidden_characters: boolean
  programs: string[]
}

export interface Review {
  made_at: number
  sum: string
  rows: SetupRow[]
  left_out: string[]
}
export interface Result {
  taken: number
  left: string[]
  // What the worker takes to undo it, when it wrote anything.
  way_back?: string
}

export function missingFunction(error: unknown) {
  const code = errorCode(error)?.toLowerCase()
  return (
    code === 'function_not_found' ||
    code === 'not_found' ||
    /function_not_found|function (?:directory::mine::\w+ )?not (?:found|registered)/i.test(errorMessage(error))
  )
}

export const older = 'This needs a newer iii-directory.'
export const changed = 'Something has changed since you looked. Look at the file again.'

// Only the worker's plain sentences belong here. Transport errors can echo the request.
export function problem(error: unknown, password?: string, file?: string) {
  if (missingFunction(error)) return older
  const message = errorMessage(error).replace(/^handler error: /i, '')
  if (
    (password && message.includes(password)) ||
    (file && message.includes(file)) ||
    !/^[\w ."',?-]{1,240}[.!?]$/.test(message)
  )
    return 'Couldn’t finish. Try again.'
  return message
}

// Keep in step with is_hidden in mine_file.rs, including supplementary characters.
const hidden =
  /\u034f|[\u00ad\u061c\u180e\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb\u{e0000}-\u{e0fff}]|(?![\n\r\t])\p{Cc}/gu
export function visible(text: string) {
  return text.replace(hidden, (c) => `⟨U+${c.codePointAt(0)?.toString(16).toUpperCase().padStart(4, '0')}⟩`)
}

export const groupTitles = {
  instruction: 'Instructions',
  learned_instructions: 'Learned from your chats',
  memories: 'Memories',
  skill: 'Skills',
  agent: 'Agents',
  setting: 'Settings',
  browser_setting: 'Settings of this browser',
  secret: 'Secrets',
}
