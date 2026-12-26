import { expect, it } from 'vitest'
import { schema } from './editor-schema.fixture'
import { serializeEditorDoc } from './to-markdown'
import { tokenReplacements } from './token-replacements'
import { COMPOSER_TOKEN_NODE } from './tokens'

const typed = (...lines: string[]) =>
  schema.node(
    'doc',
    null,
    lines.map((line) =>
      schema.node('paragraph', null, line ? [schema.text(line)] : []),
    ),
  )

function chipsAfter(...lines: string[]) {
  let doc = typed(...lines)
  for (const { from, to, node } of tokenReplacements(doc)) {
    doc = doc.replace(
      from,
      to,
      schema
        .node('doc', null, [schema.node('paragraph', null, [node])])
        .slice(1, 2),
    )
  }
  const chips: string[] = []
  doc.descendants((node) => {
    if (node.type.name === COMPOSER_TOKEN_NODE) chips.push(node.attrs.source)
  })
  return { chips, text: serializeEditorDoc(doc).value }
}

it('turns finished tokens into chips where they stand', () => {
  const lines = ['see #file(a.ts) and @fn(a::b)', 'then /skill:review it']
  expect(chipsAfter(...lines)).toEqual({
    chips: ['#file(a.ts)', '@fn(a::b)', '/skill:review'],
    text: lines.join('\n'),
  })
})

it('leaves a skill alone while its line still ends in it', () => {
  expect(chipsAfter('/skill:r', 'next line').chips).toEqual([])
})
