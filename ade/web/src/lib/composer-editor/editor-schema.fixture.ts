// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import {
  getSchemaByResolvedExtensions,
  Node,
  resolveExtensions,
} from '@tiptap/core'
import { TaskList } from '@tiptap/extension-task-list'
import { Node as ProseMirrorNode } from '@tiptap/pm/model'
import StarterKit from '@tiptap/starter-kit'
import {
  ComposerBlockExtensions,
  ComposerCodeBlockExtension,
  ComposerListExtensions,
  ComposerTaskItemExtension,
} from './block-extensions'
import { buildDocJson } from './from-markdown'
import { ComposerCodeExtension } from './inline-marks'
import { serializeEditorDoc } from './to-markdown'
import { COMPOSER_TOKEN_NODE } from './tokens'

export function stubAtom(
  name: string,
  attrs: Record<string, { default: unknown }>,
) {
  return Node.create({
    name,
    group: 'inline',
    inline: true,
    atom: true,
    addAttributes: () => attrs,
  })
}

export const schema = getSchemaByResolvedExtensions(
  resolveExtensions([
    StarterKit.configure({
      blockquote: false,
      bulletList: false,
      codeBlock: false,
      heading: false,
      horizontalRule: false,
      listItem: false,
      orderedList: false,
      dropcursor: false,
      gapcursor: false,
      trailingNode: false,
      code: false,
    }),
    ComposerCodeExtension,
    stubAtom(COMPOSER_TOKEN_NODE, {
      kind: { default: '' },
      source: { default: '' },
    }),
    TaskList,
    ComposerTaskItemExtension,
    ComposerCodeBlockExtension,
    ...ComposerListExtensions,
    ...ComposerBlockExtensions,
  ]),
)

export function roundTrip(value: string) {
  const json = buildDocJson(value)
  const doc = ProseMirrorNode.fromJSON(schema, json)
  // `insertContent` validates every node against the schema; `fromJSON` does not.
  doc.check()
  return serializeEditorDoc(doc)
}

// Plain mode: the same engine with the mark extensions off. Markers stay
// literal characters and task lines stay paragraphs.
export const plainSchema = getSchemaByResolvedExtensions(
  resolveExtensions([
    StarterKit.configure({
      blockquote: false,
      bulletList: false,
      codeBlock: false,
      heading: false,
      horizontalRule: false,
      listItem: false,
      orderedList: false,
      dropcursor: false,
      gapcursor: false,
      trailingNode: false,
      bold: false,
      italic: false,
      strike: false,
      code: false,
    }),
    stubAtom(COMPOSER_TOKEN_NODE, {
      kind: { default: '' },
      source: { default: '' },
    }),
    TaskList,
    ComposerTaskItemExtension,
  ]),
)

export function roundTripPlain(value: string) {
  const json = buildDocJson(value, {
    styling: false,
  })
  const doc = ProseMirrorNode.fromJSON(plainSchema, json)
  return serializeEditorDoc(doc)
}
