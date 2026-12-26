import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  Markdown: ({ children }: { children: string }) => <div>{children}</div>,
}))

import { cellText, gridWindow } from '../DataGrid'
import { tableNote } from '../DelimitedPreview'
import { parseDelimited } from '../delimited'
import { type PreviewState, previewModel, previewPlace } from '../preview-state'
import { isRichPreviewPath, opensAsPreview, richPreviewNode } from '../rich-preview'

function render(contents: string, state: PreviewState = {}, path = 'data/orders.csv', firstLines?: number): string {
  return renderToStaticMarkup(<>{richPreviewNode({ host: {} as Host, path, contents, state, firstLines, onShowSource: () => {} })}</>)
}

describe('a delimited file in the editor', () => {
  it('opens as its table, while Markdown and HTML still open as text', () => {
    for (const path of ['a.csv', 'b/C.TSV']) {
      expect(isRichPreviewPath(path)).toBe(true)
      expect(opensAsPreview(path)).toBe(true)
    }
    for (const path of ['README.md', 'page.html', 'logo.svg']) {
      expect(isRichPreviewPath(path)).toBe(true)
      expect(opensAsPreview(path)).toBe(false)
    }
    expect(isRichPreviewPath('csv')).toBe(false)
  })

  it('shows the header, numbered rows and its size', () => {
    const html = render('fruit,price\napple,1.50\npear,2\n')
    expect(html).toContain('2 rows, 2 columns')
    expect(html).toContain('aria-rowcount="3"')
    expect(html.match(/role="columnheader"/g)).toHaveLength(3)
    expect(html).toMatch(/role="rowheader"[^>]*>2</)
    expect(html).toContain('apple')
  })

  it('shows markup and links in a cell as the text they are', () => {
    const html = render('a\n<img src=https://example.com/x.png onerror=alert(1)>\n')
    expect(html).toContain('&lt;img src=')
    expect(html).not.toContain('<img')
  })

  it('shows the chosen cell again, unless the file no longer has it', () => {
    const state: PreviewState = { path: 'data/orders.csv', place: { selected: { row: 1, column: 0 } } }
    expect(render('fruit\napple\npear\n', state)).toContain('fruit, row 2')
    expect(render('fruit\napple\n', state)).not.toContain('Selected cell')
  })

  it('says how much of a long value it shows', () => {
    const state: PreviewState = { path: 'data/orders.csv', place: { selected: { row: 0, column: 0 } } }
    expect(render(`a\n${'x'.repeat(20_001)}\n`, state)).toContain('These are the first 20,000 of 20,001 characters')
  })

  it('reads a renamed file again, by its new name', () => {
    const state: PreviewState = {}
    expect(render('a,b\tc\n1,2\t3\n', state, 'x.csv')).toContain('b\tc')
    const html = render('a,b\tc\n1,2\t3\n', state, 'x.tsv')
    expect(html).toContain('>a,b<')
    expect(html).toContain('>c<')
  })

  it('marks the line breaks of a value it shows on one line', () => {
    expect(cellText('ring twice.\r\n  Then call.\n')).toBe('ring twice. ↵ Then call. ↵ ')
    expect(cellText('x'.repeat(5000))).toHaveLength(200)
  })

  it('draws only what fits, however large the file', () => {
    const html = render(`${'c,'.repeat(300)}c\n${`${'v,'.repeat(300)}v\n`.repeat(5000)}`)
    expect(html).toContain('5,000 rows, 301 columns')
    expect(html.match(/role="row"/g)?.length).toBeLessThan(50)
    expect(html.match(/role="gridcell"/g)?.length).toBeLessThan(1000)
  })

  it('ends in a sentence and the way to the text when there is no table', () => {
    const cases: [string, number | undefined, string][] = [
      ['', undefined, 'This table is empty'],
      ['', 0, 'This table is too large to show'],
      ['PK\u0003\u0004\0\0', undefined, 'This file is not a table of text'],
      ['a\0,\0b\0', undefined, 'This table cannot be read'],
    ]
    for (const [contents, firstLines, title] of cases) {
      const html = render(contents, {}, 'data/orders.csv', firstLines)
      expect(html).toContain(title)
      expect(html).toContain('Show source')
    }
  })
})

describe('tableNote', () => {
  it('says what is missing and why', () => {
    const cut = parseDelimited('a,b,c\n1,2,3\n4,5,6\n', ',', { rows: 1, columns: 2 })
    expect(tableNote(cut, {})).toBe('1 row, 2 columns. Showing only the first 1 row. Showing only the first 2 columns.')
    const open = parseDelimited('a,b\n1,"x\n', ',')
    expect(tableNote(open, {})).toBe(
      '1 row, 2 columns. A quote opened on line 2 never closes, so everything after it is in one cell.',
    )
    expect(tableNote(open, { firstLines: 5000, lossy: true })).toBe(
      '1 row, 2 columns. This file is large, so only its first 5,000 lines were read. Some characters are missing because the file is not saved as UTF-8.',
    )
  })
})

describe('gridWindow', () => {
  it('draws the rows and columns in view and a margin around them', () => {
    const offsets = [0, 100, 200, 300, 400, 500, 600]
    expect(gridWindow(offsets, 1000, { top: 2800, left: 250, width: 100, height: 280 })).toEqual({
      firstRow: 90,
      lastRow: 120,
      firstColumn: 1,
      lastColumn: 5,
    })
    expect(gridWindow([0], 0, { top: 0, left: 0, width: 100, height: 100 })).toEqual({
      firstRow: 0,
      lastRow: 0,
      firstColumn: 0,
      lastColumn: 0,
    })
  })
})

describe('preview state', () => {
  it('reads a text once, again when it changes, and keeps the place', () => {
    const state: PreviewState = {}
    const make = vi.fn((source: string) => source.length)
    const read = (path: string, source: string) => previewModel(state, path, source, () => make(source))
    expect(read('a.csv', 'abc')).toBe(3)
    expect(read('a.csv', 'abc')).toBe(3)
    expect(make).toHaveBeenCalledTimes(1)
    previewPlace<{ top: number }>(state).top = 40
    expect(read('a.csv', 'abcd')).toBe(4)
    expect(previewPlace<{ top: number }>(state).top).toBe(40)
    expect(read('a.tsv', 'abcd')).toBe(4)
    expect(make).toHaveBeenCalledTimes(3)
    expect(previewPlace<{ top: number }>(state).top).toBeUndefined()
  })
})
