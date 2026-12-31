// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.
import { describe, expect, it, vi } from 'vitest'
import * as listContinuation from './list-continuation'

import { nextOrderedMarkerText } from './list-continuation'
import { listIndentForTab, listOutdentForTab } from './list-edit-indent'

function applyEdit(
  value: string,
  edit: { start: number; end: number; replacement: string },
) {
  return value.slice(0, edit.start) + edit.replacement + value.slice(edit.end)
}

describe('composer list indentation', () => {
  // regression: #17124 Tab must nest a numbered item at its parent's content column
  it.each([
    ['1. parent\n2. child', '1. parent\n   1. child'],
    ['10. parent\n11. child', '10. parent\n    1. child'],
  ])(
    'nests %j as a first child and keeps the caret on its text',
    (value, expected) => {
      const cursor = value.lastIndexOf('child') + 2
      const edit = listIndentForTab(value, cursor, cursor)!
      expect(applyEdit(value, edit)).toBe(expected)
      expect(edit.cursorAfter).toBe(expected.lastIndexOf('child') + 2)
    },
  )

  it.each(['- parent\n- child', '1. parent\n2. child'])(
    'undoes Tab on %j with Shift+Tab and keeps the caret on its text',
    (value) => {
      const cursor = value.lastIndexOf('child') + 2
      const nest = listIndentForTab(value, cursor, cursor)!
      const nested = applyEdit(value, nest)
      const edit = listOutdentForTab(
        nested,
        nest.cursorAfter,
        nest.cursorAfter,
      )!
      expect(applyEdit(nested, edit)).toBe(value)
      expect(edit.cursorAfter).toBe(cursor)
    },
  )

  // regression: #54824 Tab over a multi-line selection must indent every selected item
  // Prevents: a line of code renumbered as if it were the next item.
  it('leaves the numbers in an indented code block alone', () => {
    const value = '1. a\n2. b\n   ```\n3. x\n   ```\n3. c'
    expect(applyEdit(value, listIndentForTab(value, 5, 5)!)).toBe(
      '1. a\n   1. b\n   ```\n3. x\n   ```\n3. c',
    )
  })

  // Prevents: YAML between two items that a Tab over both breaks.
  it.each([
    [
      '- a\n```yaml\nsteps:\n  - b\n```\n- c',
      0,
      '  - a\n```yaml\nsteps:\n  - b\n```\n  - c',
    ],
    // The selection begins inside the block.
    ['```yaml\n- b\n- c\n```\n- d', 8, '```yaml\n- b\n- c\n```\n  - d'],
    ['```\n- b\n- c', 4, null],
  ])(
    'leaves code between the selected items alone: %j',
    (value, from, expected) => {
      const edit = listIndentForTab(value, from, value.length)
      expect(edit && applyEdit(value, edit)).toBe(expected)
    },
  )

  it('indents every selected bullet line by one level', () => {
    const value = '- test\n- test\n- test\n  - test\n    - test'
    const end = value.indexOf('\n', 7)
    const edit = listIndentForTab(value, 0, end)
    expect(edit).not.toBeNull()
    expect(applyEdit(value, edit!)).toBe(
      '  - test\n  - test\n- test\n  - test\n    - test',
    )
  })

  // A draft is read by what an indent starts with: a tab is no two spaces.
  it('keeps siblings siblings when one of them is indented with a tab', () => {
    const value = '- a\n  - b\n\t- c\n\t\t- d'
    const edit = listIndentForTab(value, 0, value.length)!
    expect(applyEdit(value, edit)).toBe('  - a\n    - b\n  \t- c\n  \t\t- d')
  })

  // Select All in the rich-text composer starts after the first item's marker.
  it.each([
    ['- a\n* [ ] b\n+\tc', 2, '  - a\n  * [ ] b\n  +\tc'],
    ['- [ ] a\n- b\n', 6, '  - [ ] a\n  - b\n'],
    ['Notes:\n- a\n- b\n\n- c\n- d', 0, 'Notes:\n  - a\n  - b\n\n  - c\n  - d'],
    ['-   a\n  - x\n- b\n- c', 13, '-   a\n  - x\n  - b\n  - c'],
    ['-   a\n- b\n- c\n\n- d', 7, '-   a\n    - b\n    - c\n\n  - d'],
  ])(
    'indents every selected top-level bullet of %j alike',
    (value, start, expected) => {
      const edit = listIndentForTab(value, start, value.length)!
      expect(applyEdit(value, edit)).toBe(expected)
      expect(edit.cursorAfter).toBe(expected.length)
    },
  )

  it.each([
    ['- a\n- b\n  - c\n- d', '- a\n  - b\n    - c\n- d'],
    ['1. a\n2. b\n3. c\n4. d', '1. a\n   1. b\n   2. c\n2. d'],
    [
      '1. a\n2. b\n   1. x\n   2. y\n3. c',
      '1. a\n   1. b\n      1. x\n      2. y\n   2. c',
    ],
  ])(
    'nests the selected lines of %j and undoes it with Shift+Tab',
    (value, expected) => {
      const start = value.indexOf('b')
      const end = value.indexOf('c') + 1
      const nest = listIndentForTab(value, start, end)!
      const nested = applyEdit(value, nest)
      expect(nested).toBe(expected)
      expect(nest.cursorAfter).toBe(expected.indexOf('c') + 1)
      const outdent = listOutdentForTab(
        nested,
        nested.indexOf('b'),
        nest.cursorAfter,
      )!
      expect(applyEdit(nested, outdent)).toBe(value)
    },
  )

  it.each([
    ['10. a\n- b\n  - c', '10. a\n    - b\n      - c'],
    ['- a\n  - b\n- c', '- a\n    - b\n  - c'],
    [
      '1. a\n2. b\n   1. c\n   2. d\n3. e',
      '1. a\n   1. b\n      1. c\n   2. d\n2. e',
    ],
    // Tab padding after a moved child's marker widens its content column past its indent.
    ['- a\n- b\n  -\td\n    - c', '- a\n  - b\n    -\td\n        - c'],
  ])('keeps the nesting of the selected lines of %j', (value, expected) => {
    const edit = listIndentForTab(
      value,
      value.indexOf('b'),
      value.indexOf('c') + 1,
    )!
    expect(applyEdit(value, edit)).toBe(expected)
  })

  // regression: children follow their parent's content column when renumbering widens it
  it('keeps the selected children nested when Shift+Tab renumbers their parent to 10', () => {
    const value = '9. a\n   1. b\n      - c'
    const edit = listOutdentForTab(value, value.indexOf('b'), value.length)!
    expect(applyEdit(value, edit)).toBe('9. a\n10. b\n    - c')
  })

  it("keeps an unselected sibling's children nested when Shift+Tab renumbers it to 10", () => {
    const value = '8. Plan\n   1. Review\n9. Build\n   - Test'
    const start = value.indexOf('Review')
    const edit = listOutdentForTab(value, start, start + 'Review'.length)!
    expect(applyEdit(value, edit)).toBe(
      '8. Plan\n9. Review\n10. Build\n    - Test',
    )
  })

  it.each([
    [
      '1. a\n   1. b\n   2. c\n   3. e\n2. d',
      'b',
      '1. a\n2. b\n   1. c\n   2. e\n3. d',
    ],
    // A lifted item that starts its own list, or whose number widens, has a deeper content column.
    ['- a\n  1. b\n  2. c\n     - d', 'b', '- a\n1. b\n   1. c\n      - d'],
    [
      '9. a\n   1. b\n   2. c\n      - d',
      'b',
      '9. a\n10. b\n    1. c\n       - d',
    ],
    // The padding cancels the narrower number, and d's tab no longer starts with c's indent.
    [
      '9. a\n   9. b\n   10. c\n   \t   - d',
      'b',
      '9. a\n10. b\n    1. c\n       - d',
    ],
    // e's tab keeps it beside d; as spaces one column deeper it would nest under d.
    [
      '9. a\n   1. b\n   2. c\n      - d\n   \t   - e',
      'b',
      '9. a\n10. b\n    1. c\n       - d\n       - e',
    ],
    // One column wider, e reaches d's content column but still lacks d's indent.
    [
      '9. a\n   1. b\n   2. c\n      - d\n   \t    - e',
      'b',
      '9. a\n10. b\n    1. c\n       - d\n       - e',
    ],
    // A selected sibling is lifted too and leaves its unselected child in place.
    [
      '- a\n  1. b\n  2. c\n     - d\n  3. e',
      'b\n  2. c',
      '- a\n1. b\n2. c\n     - d\n   1. e',
    ],
  ])(
    'restarts and aligns the items Shift+Tab on %j leaves under %j',
    (value, lifted, expected) => {
      const start = value.indexOf(lifted)
      const edit = listOutdentForTab(value, start, start + lifted.length - 1)!
      expect(applyEdit(value, edit)).toBe(expected)
    },
  )

  it('keeps a selected grandchild under its parent when lifting renumbers that parent', () => {
    const value = '1. a\n   1. b\n   10. c\n       - d\n2. e'
    const edit = listOutdentForTab(
      value,
      value.indexOf('b'),
      value.indexOf('d') + 1,
    )!
    expect(applyEdit(value, edit)).toBe('1. a\n2. b\n3. c\n   - d\n4. e')
  })

  it('keeps the caret off a renumbered marker when the selection ends at a line start', () => {
    const value = '8. a\n   1. b\n9. c'
    const edit = listOutdentForTab(
      value,
      value.indexOf('b'),
      value.indexOf('9'),
    )!
    const result = applyEdit(value, edit)
    expect(result).toBe('8. a\n9. b\n10. c')
    expect(edit.cursorAfter).toBe(result.indexOf('10.'))
  })

  it.each([
    [
      '1. a\n2. b\n   1. x\n   2. y\n3. c',
      '1. a\n   1. b\n   2. x\n   3. y\n2. c',
    ],
    [
      '1. a\n   1. a1\n2. b\n   1. x\n   2. y\n3. c',
      '1. a\n   1. a1\n   2. b\n   3. x\n   4. y\n2. c',
    ],
    // A wider number pushes the item's own children to its new content column.
    [
      '1. a\n   8. a1\n2. b\n   1. x\n      - deep\n   2. y\n3. c',
      '1. a\n   8. a1\n   9. b\n   10. x\n       - deep\n   11. y\n2. c',
    ],
    [
      '1. a\n2. b\n   1) x\n   2) y\n3. c',
      '1. a\n   1. b\n   1) x\n   2) y\n2. c',
    ],
    [
      '1. a\n2. b\n   1. x\n   2. y\n\n3. c',
      '1. a\n   1. b\n   2. x\n   3. y\n\n3. c',
    ],
    // Sub-items indented differently from the new siblings stay a separate list.
    [
      '1. a\n\t1. a1\n2. b\n    1. x\n    2. y\n3. c',
      '1. a\n\t1. a1\n\t2. b\n    1. x\n    2. y\n2. c',
    ],
  ])(
    'renumbers former ordered sub-items when Tab indents %j',
    (value, expected) => {
      const cursor = value.indexOf('b') + 1
      const edit = listIndentForTab(value, cursor, cursor)!
      const result = applyEdit(value, edit)
      expect(result).toBe(expected)
      expect(edit.cursorAfter).toBe(result.indexOf('b') + 1)
    },
  )

  it.each([
    [
      '1. a\n   1. a1\n2. b\n   1. x\n   2. y\n3. c',
      '1. a\n   1. a1\n   2. b\n      1. x\n   3. y\n2. c',
    ],
    // The selected child's own indent does not end the list it leaves behind.
    [
      '1. a\n   1. a1\n2. b\n\t1. x\n   2. y\n3. c',
      '1. a\n   1. a1\n   2. b\n       1. x\n   3. y\n2. c',
    ],
    [
      '1. a\n     1. a1\n2. b\n\t1. x\n     2. y\n3. c',
      '1. a\n     1. a1\n     2. b\n         1. x\n     3. y\n2. c',
    ],
  ])(
    'renumbers unselected former sub-items while Tab moves selected ones in %j',
    (value, expected) => {
      const edit = listIndentForTab(
        value,
        value.indexOf('b'),
        value.indexOf('x') + 1,
      )!
      const result = applyEdit(value, edit)
      expect(result).toBe(expected)
      expect(edit.cursorAfter).toBe(result.indexOf('x') + 1)
    },
  )
})

describe('nextOrderedMarkerText', () => {
  it.each([
    ['1.', '2.'],
    ['1)', '2)'],
  ])('counts %s up to %s', (marker, expected) => {
    expect(nextOrderedMarkerText(marker)).toBe(expected)
  })
})

describe('a list item that goes on in the next line', () => {
  const tab = (value: string, at: string, edit = listIndentForTab) => {
    const cursor = value.indexOf(at)
    const result = edit(value, cursor, cursor)
    if (!result) return null
    const { start, end, replacement, cursorAfter } = result
    const next = value.slice(0, start) + replacement + value.slice(end)
    expect(next.slice(cursorAfter)).toMatch(new RegExp(`^${at}`))
    return next
  }

  it('is nested under and numbered on across its lines', () => {
    expect(tab('1. a\n   more\n2. b\n3. c', 'b')).toBe(
      '1. a\n   more\n   1. b\n2. c',
    )
  })

  it('is nested like the items selected with it', () => {
    const value = '- x\n    - kid\n- a\n  more\n- b'
    const edit = listIndentForTab(value, value.indexOf('a'), value.length)!
    expect(
      value.slice(0, edit.start) + edit.replacement + value.slice(edit.end),
    ).toBe('- x\n    - kid\n    - a\n  more\n    - b')
  })

  it.each(['b', 'more'])('is moved from either line: %s', (at) => {
    const nested = tab('1. a\n2. b\n   more\n3. c', at)
    expect(nested).toBe('1. a\n   1. b\n   more\n2. c')
    expect(tab(nested!, at, listOutdentForTab)).toBe(
      '1. a\n2. b\n   more\n3. c',
    )
  })
})

// A selected list must not rescan every token for every item it moves.
it.each([
  ['indent', listIndentForTab, '    '],
  ['outdent', listOutdentForTab, ''],
] as const)(
  'scans tokens once when %s moves many single-line items',
  (_, edit, indent) => {
    const lines = Array.from(
      { length: 80 },
      (_, index) => `  - #file(file${index}.ts)`,
    )
    const value = lines.join('\n')
    const scan = vi.spyOn(listContinuation, 'inlineTokenRanges')
    try {
      const result = edit(value, 0, value.length)!
      expect(applyEdit(value, result)).toBe(
        lines.map((line) => indent + line.slice(2)).join('\n'),
      )
      expect(scan).toHaveBeenCalledTimes(1)
    } finally {
      scan.mockRestore()
    }
  },
)
