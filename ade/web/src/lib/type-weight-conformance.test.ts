import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

/*
 * Three weights, set once in index.css: regular 450 (`font-normal`), medium
 * 550 (`font-medium`) and semibold 600 (`font-semibold`, the ceiling, for
 * headings). There is no bold. Code names a weight by its token so a change
 * to the token moves every screen.
 */

const srcRoot = fileURLToPath(new URL('..', import.meta.url))

function sources(ext: string): string[] {
  return readdirSync(srcRoot, { recursive: true, encoding: 'utf8' })
    .filter(
      (file) =>
        file.endsWith(ext) &&
        !file.startsWith('demo/') &&
        !file.endsWith('.test.tsx') &&
        !file.endsWith('.test.ts'),
    )
    .sort()
}

function offenders(files: string[], pattern: RegExp): string[] {
  const out: string[] = []
  for (const file of files) {
    const text = readFileSync(join(srcRoot, file), 'utf8')
    for (const hit of text.match(pattern) ?? []) out.push(`${file}: ${hit}`)
  }
  return out
}

describe('Type weight conformance', () => {
  it('never uses a bold class or a bracketed weight', () => {
    expect(
      offenders(
        [...sources('.tsx'), ...sources('.ts')],
        /\bfont-(?:bold|extrabold|black|\[\d+\])(?![\w-])/g,
      ),
    ).toEqual([])
  })

  it('names CSS weights by token, never a number or bold', () => {
    expect(
      offenders(
        sources('.css'),
        /font-weight:\s*(?!\s|var\(--font-weight-|var\(--(?:selected|row)-weight, (?:inherit|var\(--font-weight-)|inherit|initial|unset)[^;}]+/g,
      ),
    ).toEqual([])
  })

  it('declares the three weights and caps bold at semibold', () => {
    const css = readFileSync(join(srcRoot, 'index.css'), 'utf8')
    expect(css).toMatch(/--font-weight-normal: 450;/)
    expect(css).toMatch(/--font-weight-medium: 550;/)
    expect(css).toMatch(/--font-weight-semibold: 600;/)
    expect(css).toMatch(/--font-weight-bold: 600;/)
  })
})
