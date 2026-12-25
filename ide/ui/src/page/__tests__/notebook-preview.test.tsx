import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  AnsiText: ({ text }: { text: string }) => <span>{text}</span>,
  Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  CodeHighlight: ({ code, language }: { code: string; language: string }) => <pre data-language={language}>{code}</pre>,
  ImageThumbnailButton: undefined,
  ImageViewer: undefined,
  InertMarkdown: ({ children, attachments }: { children: string; attachments?: object }) => <article data-pictures={Object.keys(attachments ?? {}).join()}>{children}</article>,
  useTheme: () => 'dark',
}))

import { monacoLangFromPath } from '../file-kinds'
import type { PreviewFile } from '../preview-state'
import { isRichPreviewPath, opensAsPreview, richPreviewNode } from '../rich-preview'

const render = (contents: string, file: Partial<PreviewFile> = {}) =>
  renderToStaticMarkup(<>{richPreviewNode({ host: {} as Host, path: 'a/plot.ipynb', contents, state: {}, onShowSource: () => {}, ...file })}</>)
const notebook = (...cells: object[]) => JSON.stringify({ nbformat: 4, metadata: { language_info: { name: 'python' } }, cells })
const result = (data: object) => ({ cell_type: 'code', source: 'show()', execution_count: 3, outputs: [{ output_type: 'execute_result', data }] })

it('shows an SVG file that has no size of its own in that of its view box, like a saved drawing', () => {
  const contents = '<svg xmlns="http://www.w3.org/2000/svg" width="100%" viewBox="0 0 640 190"><rect width="9" height="9"/></svg>'
  const html = decodeURIComponent(render(contents, { path: 'stall.svg' }))
  expect(html).toContain('<svg width="640" height="190" xmlns=')
  expect(html).not.toContain('100%')
})

describe('a notebook in the editor', () => {
  it('opens as cells, and its source is JSON', () => {
    expect(isRichPreviewPath('x.ipynb') && opensAsPreview('X.IPYNB')).toBe(true)
    expect(monacoLangFromPath('x.ipynb')).toBe('json')
    const html = render(notebook({ cell_type: 'markdown', source: '# Hello' }, result({ 'text/plain': '42' })))
    expect(html).toContain('2 cells. Shown as saved')
    expect(html).toContain('<article data-pictures=""># Hello</article>')
    expect(html).toContain('<pre data-language="python">show()</pre>')
    expect(html).toContain('In [3]')
    expect(html).toContain('42')
  })

  it('puts saved HTML only into a frame that may do nothing', () => {
    const html = render(notebook(result({ 'text/html': '<b>bold</b><script>alert(1)</script>' })))
    expect(html).toMatch(/<iframe[^>]* sandbox=""/)
    expect(html).toContain('default-src &#x27;none&#x27;')
    expect(html.replace(/srcDoc="[^"]*"/i, '')).not.toContain('alert(1)')
  })

  it('says what is missing when an output needs its script', () => {
    expect(render(notebook(result({ 'text/html': '<div></div><script>x()</script>' })))).toContain('Scripts, sound, video')
  })

  it('hands Markdown to the renderer that does nothing by itself, with its own pictures', () => {
    const cell = { cell_type: 'markdown', source: 'see @kanban(id="x")', attachments: { 'a.png': { 'image/png': 'AAAA' } } }
    const html = render(notebook(cell, result({ 'text/markdown': '*x*' })))
    expect(html).toContain('<article data-pictures="a.png">see @kanban')
    expect(html).toContain('<article data-pictures="">*x*</article>')
  })

  it('shows long code without colours, and other cells beside it', () => {
    const html = render(notebook(...Array(30).fill({ cell_type: 'code', source: '_'.repeat(5_001) })))
    expect(html).not.toContain('data-language')
    expect(html).toContain('_'.repeat(5_001))
    expect(html).toContain('This code is long, so it has no colours.')
    expect(html).not.toContain('more of')
  })

  it('says that formulas are not drawn, and only where there are some', () => {
    const says = (source: string) => render(notebook({ cell_type: 'markdown', source })).includes('Formulas are not drawn here')
    for (const formula of ['$$\\{x\\} \\\\$$', 'so $x^2$ is', '\\begin{align}a\\end{align}', '$ w^{*} = x + b^{*} $', '$ S = \\{1, 2\\} $', '$\\alpha\n- \\beta$', '\\(x*y*z\\)']) expect(says(formula)).toBe(true)
    for (const text of ['costs $5', 'a $ b', '`x`', 'f(x)']) expect(says(text)).toBe(false)
  })

  it('says that formulas are not drawn in an output too', () => {
    expect(render(notebook(result({ 'text/markdown': 'so $x^2$ is' })))).toContain('Formulas are not drawn here')
  })

  it('formats a text with a pasted picture, and shows what follows it in any case', () => {
    const picture = `![image.png](data:image/png;base64,${'iVBORw0KGgo'.repeat(20_000)}=)`
    const source = `${picture}\n\nThe encoder has **6 layers**.`
    expect(render(notebook({ cell_type: 'markdown', source }))).toContain('6 layers**.</article>')
    expect(render(notebook(result({ 'text/markdown': source })))).toContain('6 layers**.</article>')
    const long = `${source}\n\n${'word '.repeat(2100)}end`
    for (const html of [render(notebook({ cell_type: 'markdown', source: long })), render(notebook(result({ 'text/markdown': long })))]) {
      expect(html).toContain('6 layers')
      expect(html).toContain('word end')
      expect(html).not.toContain('<article')
    }
  })

  it('formats no more at a time than a page can take', () => {
    const drawn = (html: string) => html.match(/<article/g)?.length ?? 0
    const cells = (source: string) => render(notebook(...Array(60).fill({ cell_type: 'markdown', source })))
    // Each is taken for as much as one text can come to, whatever is in it.
    const short = cells('Some *words*.')
    expect(drawn(short)).toBe(26)
    expect(short).toContain('Show 26 more of 34 cells')
    expect(drawn(cells('word '.repeat(1900)))).toBe(2)
    const outputs = Array(50).fill({ output_type: 'display_data', data: { 'text/markdown': 'x' } })
    const html = render(notebook({ cell_type: 'code', source: '', outputs }))
    expect(drawn(html)).toBe(26)
    expect(html).toContain('The last 24 outputs of this cell are only in the source.')
  })

  it('says when it leaves cells out, and lets the keyboard into long text', () => {
    const html = render(notebook(...Array(2001).fill({ cell_type: 'raw', source: 'x' })))
    expect(html).toContain('2,001 cells. Only the first 2,000 are shown')
    expect(render(notebook(result({ 'text/plain': 'x\n'.repeat(50) })))).toMatch(/<pre[^>]*tabindex="0"/)
    expect(render(notebook(result({ 'text/plain': 'x' })))).not.toMatch(/<pre[^>]*tabindex/)
  })

  it('draws a long notebook a part at a time', () => {
    const html = render(notebook(...Array(100).fill({ cell_type: 'raw', source: 'x' })))
    expect(html.match(/<section/g)).toHaveLength(40)
    expect(html).toContain('Show 40 more of 60 cells')
  })

  it('ends in a sentence and the way to the source when it cannot be shown', () => {
    const cases: [string, Partial<PreviewFile>, string][] = [
      ['', {}, 'This notebook is empty'],
      ['{"cells": [', {}, 'This notebook could not be read'],
      ['{"nbformat": 3}', {}, 'This notebook is in an old format'],
      ['{"cells": [', { firstLines: 5000 }, 'This notebook is too large to show'],
    ]
    for (const [contents, file, title] of cases) {
      const html = render(contents, file)
      expect(html).toContain(title)
      expect(html).toContain('Show source')
    }
  })
})
