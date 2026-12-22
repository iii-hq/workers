/**
 * One Escape, one layer (QA R12): the page (`TracesView`) owns Escape and
 * closes the span panel first, then the trace. A keydown listener inside
 * the panel closed the panel AND let the page's handler — re-rendered
 * without a span by then — close the trace on the same keypress. This
 * pins the panel to never listening for keys itself. Source-level, like
 * `SpanPanel.redaction-coverage.test.ts`: there is no DOM in these tests.
 */

import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const DIR = dirname(fileURLToPath(import.meta.url))
const PANEL_SRC = readFileSync(join(DIR, 'SpanPanel.tsx'), 'utf8')

describe('SpanPanel Escape', () => {
  it('leaves Escape to the page', () => {
    expect(PANEL_SRC).not.toMatch(/addEventListener\(\s*['"]keydown['"]/)
  })
})
