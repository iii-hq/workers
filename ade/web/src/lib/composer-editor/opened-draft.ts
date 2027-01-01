import type { Node as ProseMirrorNode, Schema } from '@tiptap/pm/model'
import { buildDocJson } from './from-markdown'
import { withSkillSpaces } from './skill-space'
import { serializeEditorDoc } from './to-markdown'

/** A saved draft as the editor opened it. */
export interface OpenedDraft {
  readonly text: string
  readonly doc: ProseMirrorNode
}

export function openDraft(schema: Schema, text: string): OpenedDraft {
  return { text, doc: schema.nodeFromJSON(buildDocJson(text)) }
}

/** Which blocks follow each other, and which of them are empty. */
function blockShape(doc: ProseMirrorNode): string {
  return doc.children
    .map((block) => `${block.type.name}${block.content.size > 0 ? '' : ' -'}`)
    .join()
}

/**
 * The text to save for `doc`. Until the person changes something (or after
 * they undo it) that is the text they had, byte for byte: writing the document
 * out again can add a blank line where Markdown would otherwise read two
 * blocks as one, and respell doubled emphasis (`**~~a~~**`), and opening a
 * draft must not change it. An empty line somebody adds where that blank line
 * would go anyway leaves the same text, so the blocks are compared too.
 *
 * Offsets into the document (`RichDocMap`) belong to `serializeEditorDoc`'s
 * own `value`, not to this text.
 */
export function draftText(doc: ProseMirrorNode, opened: OpenedDraft): string {
  const map = serializeEditorDoc(doc)
  const openedMap = serializeEditorDoc(opened.doc)
  const { text } = withSkillSpaces(map)
  // `value` alone can't tell the skill `reviewplease` from `review` and a word.
  const unchanged =
    map.value === openedMap.value &&
    text === withSkillSpaces(openedMap).text &&
    blockShape(doc) === blockShape(opened.doc)
  return unchanged ? opened.text : text
}
