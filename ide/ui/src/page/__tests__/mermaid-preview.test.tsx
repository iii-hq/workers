import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  Markdown: ({ children }: { children: string }) => <pre>{children}</pre>,
}))

import { isRichPreviewPath, opensAsPreview, richPreviewNode } from '../rich-preview'

/** The Markdown the console gets for a file. */
function markdown(contents: string, path = 'docs/flow.mmd'): string {
  const html = renderToStaticMarkup(<>{richPreviewNode({ path, contents, state: {}, onShowSource: () => {} })}</>)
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

  it('stays one block, whatever the file holds', () => {
    const contents = 'graph TD\n```\n# Not a heading\n````\n'
    expect(markdown(contents)).toBe(`\`\`\`\`\`mermaid\n${contents}\n\`\`\`\`\``)
  })
})
