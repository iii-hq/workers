import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  Markdown: ({ children }: { children: string }) => <pre>{children}</pre>,
}))

import { isRichPreviewPath, opensAsPreview, richPreviewNode } from '../rich-preview'

function render(contents: string, path = 'docs/flow.mmd', firstLines?: number): string {
  return renderToStaticMarkup(<>{richPreviewNode({ host: {} as Host, path, contents, state: {}, firstLines, onShowSource: () => {} })}</>)
}

/** The Markdown the console gets for a file. */
function markdown(contents: string, path?: string): string {
  const html = render(contents, path)
  return /<pre>([\s\S]*)<\/pre>/.exec(html)?.[1] ?? ''
}

describe('a Mermaid file in the editor', () => {
  it('opens as its diagram', () => {
    for (const path of ['docs/flow.mmd', 'FLOW.MERMAID']) {
      expect(isRichPreviewPath(path)).toBe(true)
      expect(opensAsPreview(path)).toBe(true)
      expect(markdown('graph TD\n  a --- b', path)).toBe('```mermaid\ngraph TD\n  a --- b\n```')
    }
    expect(isRichPreviewPath('mmd')).toBe(false)
  })

  it('says why there is nothing to see, with the way to the text', () => {
    for (const [html, title] of [
      [render(' \n'), 'This diagram is empty'],
      [render(`graph TD\n${'a --- b\n'.repeat(7_000)}`), 'too large to draw'],
      [render('graph TD', undefined, 1), 'too large to draw'],
    ]) {
      expect(html).toContain(title)
      expect(html).toContain('Show source')
      expect(html).not.toContain('<pre>')
    }
  })

  it('stays one block, whatever the file holds', () => {
    const contents = 'graph TD\n```\n# Not a heading\n````\n'
    expect(markdown(contents)).toBe(`\`\`\`\`\`mermaid\n${contents}\n\`\`\`\`\``)
  })
})
