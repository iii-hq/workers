/** What a file is, by the worker's type and its name, with the words, the icon and the hue it is shown with. */
import type { Hue, IconName } from '@iii-dev/native-ui'

export type Kind =
  | 'picture'
  | 'drawing'
  | 'video'
  | 'audio'
  | 'document'
  | 'markdown'
  | 'table'
  | 'code'
  | 'log'
  | 'text'
  | 'archive'
  | 'other'

const BY_ENDING: readonly (readonly [Kind, string])[] = [
  ['picture', 'png jpg jpeg webp gif bmp heic heif avif'],
  ['drawing', 'svg'],
  ['video', 'mp4 m4v mov webm mkv 3gp'],
  ['audio', 'mp3 m4a aac wav ogg oga opus flac mid midi'],
  ['document', 'pdf'],
  ['markdown', 'md markdown mdown mkd'],
  ['table', 'csv tsv tab'],
  ['log', 'log'],
  ['text', 'txt rst adoc tex'],
  [
    'code',
    'json jsonl ndjson yaml yml toml xml html htm css js mjs ts tsx jsx kt kts java rs go py rb sh sql ini conf env c h cpp cc hpp swift m mm cs php lua pl r scala dart vue svelte gradle properties cfg tf proto graphql diff patch bat ps1 zsh bash fish lock',
  ],
  ['archive', 'zip tar gz tgz bz2 xz zst 7z rar jar apk ipa aar war'],
]
const KIND_OF = new Map(BY_ENDING.flatMap(([kind, all]) => all.split(' ').map((e) => [e, kind] as const)))

const LOOK: Record<Kind, { word: string; icon: IconName; hue: Hue }> = {
  picture: { word: 'picture', icon: 'image', hue: 'blue' },
  drawing: { word: 'drawing', icon: 'image', hue: 'blue' },
  video: { word: 'video', icon: 'film', hue: 'rose' },
  audio: { word: 'audio', icon: 'file-audio', hue: 'amber' },
  document: { word: 'PDF', icon: 'file-text', hue: 'none' },
  markdown: { word: 'text', icon: 'file-text', hue: 'none' },
  table: { word: 'table', icon: 'table', hue: 'green' },
  code: { word: 'code', icon: 'file-code', hue: 'purple' },
  log: { word: 'log', icon: 'scroll-text', hue: 'teal' },
  text: { word: 'text', icon: 'file-text', hue: 'none' },
  archive: { word: 'archive', icon: 'file-archive', hue: 'amber' },
  other: { word: 'file', icon: 'file', hue: 'purple' },
}

export const nameOf = (key: string) => {
  const path = key.endsWith('/') ? key.slice(0, -1) : key
  return path.slice(path.lastIndexOf('/') + 1) || '(no name)'
}

export const folderOf = (key: string) => key.slice(0, key.replace(/\/$/, '').lastIndexOf('/') + 1)

/** The folders on the way to one, the bucket's root first: "a/b/" is "", "a/", "a/b/". */
export const wayTo = (prefix: string): string[] => {
  const way = ['']
  for (let at = prefix.indexOf('/'); at >= 0; at = prefix.indexOf('/', at + 1)) way.push(prefix.slice(0, at + 1))
  return way
}

export const endingOf = (name: string) => {
  const at = name.lastIndexOf('.')
  return at > 0 && at < name.length - 1 ? name.slice(at + 1).toLowerCase() : ''
}

export function kindOf(key: string, type?: string | null): Kind {
  const said = (type ?? '').split(';')[0]
  if (said === 'image/svg+xml') return 'drawing'
  if (said.startsWith('image/')) return 'picture'
  if (said.startsWith('video/')) return 'video'
  if (said.startsWith('audio/')) return 'audio'
  return KIND_OF.get(endingOf(nameOf(key))) ?? (said.startsWith('text/') ? 'text' : 'other')
}

export const look = (kind: Kind) => LOOK[kind]

/** What the worker makes a light copy of. */
export const drawable = (key: string) => /\.(png|jpe?g|webp|gif)$/i.test(key)

/** The kind in its details: "PDF", "Picture (PNG)", "FIG file". */
export function kindWords(key: string, type?: string | null): string {
  const ending = endingOf(nameOf(key)).toUpperCase()
  const kind = kindOf(key, type)
  if (kind === 'other') return ending && ending.length <= 8 ? `${ending} file` : 'File'
  const word = LOOK[kind].word
  const title = word[0].toUpperCase() + word.slice(1)
  return ending && ending !== word.toUpperCase() ? `${title} (${ending})` : title
}

/** The largest picture, and the largest video, that the catalogue fetches (limits.maxPictureBytes, maxFileBytes). */
const PICTURE = 8 * 1024 * 1024
const PLAYS = 100 * 1024 * 1024

/** Whether the app's viewer has pages for a file. Beside a list one that it has none for keeps its face, which is lower. */
export function hasPages(f: { key: string; size: number; content_type?: string | null }): boolean {
  const kind = kindOf(f.key, f.content_type)
  if (kind === 'archive') return endingOf(nameOf(f.key)) === 'zip'
  return kind !== 'audio' && kind !== 'other' && shownAs(f) === 'viewer'
}

/** Which of the catalogue's pieces shows a file; none: a picture or a film that they can't draw. */
export function shownAs(f: {
  key: string
  size: number
  content_type?: string | null
}): 'picture' | 'video' | 'viewer' | 'none' {
  const kind = kindOf(f.key, f.content_type)
  if (kind === 'picture') return drawable(f.key) && f.size <= PICTURE ? 'picture' : 'none'
  if (kind === 'video') return /\.(mp4|m4v|webm)$/i.test(f.key) && f.size <= PLAYS ? 'video' : 'none'
  return 'viewer'
}
