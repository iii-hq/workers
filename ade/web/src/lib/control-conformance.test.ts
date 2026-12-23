import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

/*
 * One source for every control. Colours, sizes, corners and heights live
 * as tokens in index.css; the looks live in the primitives under
 * components/shadcn and components/ui. Feature code composes those and
 * never re-creates them, so changing a token or a variant changes every
 * screen at once.
 *
 * The ceilings below are zero: a raw <button> is a Pressable, Button or
 * IconButton; a bracketed size is a step on the scale.
 */

const srcRoot = fileURLToPath(new URL('..', import.meta.url))

/** Feature `.tsx` sources: not the primitives, demo, stories or tests. */
function featureSources(): string[] {
  return readdirSync(srcRoot, { recursive: true, encoding: 'utf8' })
    .filter(
      (file) =>
        file.endsWith('.tsx') &&
        !file.startsWith('components/ui/') &&
        !file.startsWith('components/shadcn/') &&
        !file.startsWith('demo/') &&
        !file.startsWith('stories/') &&
        !file.endsWith('.stories.tsx') &&
        !file.endsWith('.test.tsx'),
    )
    .sort()
}

function count(pattern: RegExp): { total: number; byFile: string[] } {
  const byFile: string[] = []
  let total = 0
  for (const file of featureSources()) {
    // Comments may name a <button>; only code counts.
    const code = readFileSync(join(srcRoot, file), 'utf8')
      .split('\n')
      .filter((line) => !/^\s*(?:\/\/|\*|\/\*)/.test(line))
      .join('\n')
    const hits = code.match(pattern)
    if (hits?.length) {
      total += hits.length
      byFile.push(`${file}: ${hits.length}`)
    }
  }
  return { total, byFile }
}

/** Ratchet ceilings, all at zero since the ADE moved onto the primitives
 *  (2026-12-08). Keep them there. */
const MAX_RAW_BUTTONS = 0
const MAX_BRACKET_TEXT = 0
const MAX_BRACKET_BOX = 0

describe('Control conformance', () => {
  it('draws buttons through Button / IconButton / Pressable, never a raw <button>', () => {
    const { total, byFile } = count(/<button\b/g)
    expect(
      total,
      `raw <button> in feature code (use Button, IconButton or Pressable):\n${byFile.join('\n')}`,
    ).toBeLessThanOrEqual(MAX_RAW_BUTTONS)
  })

  it('sizes text from the type scale, never a bracketed size', () => {
    const { total, byFile } = count(/\btext-\[\d[\d.]*(?:px|rem)\]/g)
    expect(
      total,
      `bracketed text sizes (use text-meta / text-xs / text-body / text-sm / text-base):\n${byFile.join('\n')}`,
    ).toBeLessThanOrEqual(MAX_BRACKET_TEXT)
  })

  it('sizes boxes and corners from the scales, never a bracketed px', () => {
    const { total, byFile } = count(
      /\b(?:h|w|size|min-h|min-w|rounded|p|px|py|pt|pb|pl|pr|gap)-\[\d[\d.]*px\]/g,
    )
    expect(
      total,
      `bracketed px (use the spacing, control-* or radius steps):\n${byFile.join('\n')}`,
    ).toBeLessThanOrEqual(MAX_BRACKET_BOX)
  })

  it('keeps the Button heights on the control tokens', () => {
    const button = readFileSync(
      join(srcRoot, 'components/shadcn/button.tsx'),
      'utf8',
    )
    // A height or square written as a number (`h-8`, `size-[30px]`), not a
    // token; the svg selector's `:size-4` icon size is not a control size.
    expect(button).not.toMatch(/[\s"'](?:h|size)-(?:\d|\[)/)
    expect(button).not.toMatch(/text-\[/)
  })
})
