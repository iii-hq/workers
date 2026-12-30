/** Which setting counts for a kind of text, as `WritingConfig::rules` in the worker decides it. */
import type { JsonValue } from '@iii-dev/console-ui'
import { asObject, at, type JsonObject, type Path, put, putText, textAt } from './value'

export const TITLE = 'title'
export const CHAT = 'chat'
/** The title instructions of an older version, from before there were kinds. */
const OLD_TITLE_INSTRUCTIONS = 'title_instructions'

/** Where a kind's settings are, in general (`base` is empty) or in one project. */
export function kindPath(base: Path, kind: string): Path {
  return [...base, 'kinds', kind]
}

export type KindField = 'model' | 'thinking' | 'instructions' | 'template' | 'max_chars'

export function kindText(root: JsonValue, base: Path, kind: string, field: KindField): string {
  const text = textAt(root, [...kindPath(base, kind), field])
  const old = field === 'instructions' && kind === TITLE && base.length === 0
  return old && !text.trim() ? textAt(root, [OLD_TITLE_INSTRUCTIONS]) : text
}

/** The older field goes with the first change, or it would come back when this one is emptied. */
export function putInstructions(root: JsonValue, base: Path, kind: string, text: string): JsonObject {
  const next = putText(root, [...kindPath(base, kind), 'instructions'], text)
  return kind === TITLE && base.length === 0 ? put(next, [OLD_TITLE_INSTRUCTIONS], undefined) : next
}

export function isChanged(root: JsonValue, base: Path, kind: string): boolean {
  const saved = Object.keys(asObject(at(root, kindPath(base, kind)))).length > 0
  return saved || kindText(root, base, kind, 'instructions').trim() !== ''
}

/** The person's own text that counts while a kind's field is empty. */
export function textWhenEmpty(root: JsonValue, base: Path, kind: string, field: KindField): string {
  // A chat's title is a title, and a project follows the general settings.
  const above: [Path, string][] = kind === CHAT ? [[base, TITLE]] : []
  if (base.length > 0) above.push([[], kind])
  if (base.length > 0 && kind === CHAT) above.push([[], TITLE])
  for (const [where, name] of above) {
    const text = kindText(root, where, name, field)
    if (text.trim()) return text
  }
  return ''
}

/** What an empty model or thinking level of a kind follows, in words. */
export function sameAs(root: JsonValue, base: Path, kind: string, field: 'model' | 'thinking'): string {
  if (base.length === 0) return kind === CHAT ? 'Same as titles' : 'Same as above'
  if (kind === CHAT && kindText(root, base, TITLE, field)) return 'Same as titles'
  return textAt(root, [...base, field]) ? 'Same as above' : AS_USUAL
}

/** What an empty field of a project follows. */
export const AS_USUAL = 'As usual'
