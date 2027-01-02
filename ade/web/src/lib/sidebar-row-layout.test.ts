/**
 * From T3 Code (packages/client-runtime/src/threadRowLayout.test.ts and
 * packages/shared/src/sidebarRowLayout.test.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { describe, expect, it } from 'vitest'

import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  resolveSidebarRowLayout,
} from './sidebar-row-layout'

const LINES = ['top', 'middle', 'bottom', 'hidden'] as const

describe('stored thread row layouts', () => {
  it.each([
    {
      name: 'unknown ids, junk, and bad forms',
      stored: { top: ['', ':', 'bogus', 'environment:bogus'] },
    },
  ])('tolerates $name and fills in what it never mentions', ({ stored }) => {
    const layout = resolveSidebarRowLayout(stored)
    const placed = LINES.flatMap((line) => layout[line]).filter(
      (token) => token.id !== 'spacer',
    )
    const all = LINES.flatMap((line) => DEFAULT_SIDEBAR_ROW_LAYOUT[line])
    expect(placed.map((token) => token.id).sort()).toEqual(
      all
        .map((token) => token.id)
        .filter((id) => id !== 'spacer')
        .sort(),
    )
    expect(layout.hidden.map((token) => token.id)).not.toContain('title')
    expect(layout.keepLines).toEqual([])
  })
})
