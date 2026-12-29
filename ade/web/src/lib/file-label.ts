import { type FileMentionRef, formatLineRange } from './file-mention-token'

/** Names so many folders have that they say nothing without theirs. */
const EVERYWHERE =
  /^(?:index|mod|main|lib|page|route|layout|types|utils|README|package|Cargo|__init__|SKILL|iii\.worker)\.\w+$/i

/** How a file or a folder is called in a sentence: `timeline.ts`,
    `chat/index.ts`, `components`, `greet.ts:12`. The whole path is in its
    tooltip and in what is copied. */
export function fileLabel({ path, range }: FileMentionRef): string {
  const parts = path.split('/').filter(Boolean)
  const name = parts.at(-1) ?? path
  const folder = parts.at(-2)
  const label = folder && EVERYWHERE.test(name) ? `${folder}/${name}` : name
  return range ? `${label}:${formatLineRange(range)}` : label
}
