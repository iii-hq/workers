// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import { serializeEditorDoc } from './to-markdown'
import { COMPOSER_TOKEN_NODE, splitComposerTokens } from './tokens'

export interface TokenReplacement {
  from: number
  to: number
  node: ProseMirrorNode
}

/**
 * The finished tokens that still sit in the document as text, as the chips
 * they become. Uses the same boundaries as loading a draft. Apply them in
 * the order given, last first, so the positions stay valid.
 */
export function tokenReplacements(doc: ProseMirrorNode): TokenReplacement[] {
  const type = doc.type.schema.nodes[COMPOSER_TOKEN_NODE]
  if (!type) return []
  const replacements: TokenReplacement[] = []
  const map = serializeEditorDoc(doc)
  let end = 0
  let runIndex = 0
  for (const segment of splitComposerTokens(map.value, { typing: true })) {
    const start = end
    end += segment.type === 'text' ? segment.text.length : segment.source.length
    if (segment.type === 'text') continue
    // Segments and runs are both contiguous in Markdown order, so only this run can hold the token.
    while (runIndex < map.runs.length) {
      const { mdStart, mdLen } = map.runs[runIndex]!
      if (mdStart + mdLen > start) break
      runIndex += 1
    }
    const run = map.runs[runIndex]
    // Only text needs converting; an existing chip is a token run.
    if (
      !run ||
      run.kind !== 'text' ||
      run.nodeName === 'codeBlock' ||
      start < run.mdStart + run.openLen ||
      end > run.mdStart + run.openLen + run.docLen
    ) {
      continue
    }
    const from = run.pmPos + (start - run.mdStart - run.openLen)
    replacements.push({
      from,
      to: from + segment.source.length,
      node: type.create(
        { kind: segment.type, source: segment.source },
        null,
        doc.nodeAt(from)?.marks,
      ),
    })
  }
  return replacements.reverse()
}
