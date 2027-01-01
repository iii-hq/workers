import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

// A console from before InertMarkdown: its Markdown would look up the mention.
vi.mock('@iii-dev/console-ui', () => ({
  AnsiText: () => null,
  Button: () => null,
  CodeHighlight: () => null,
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  InertMarkdown: undefined,
  Markdown: () => <article>called</article>,
  useTheme: () => 'dark',
}))

import { NotebookPreview } from '../NotebookPreview'

it('shows a Markdown cell as it is written in an older console', () => {
  const contents = JSON.stringify({ nbformat: 4, cells: [{ cell_type: 'markdown', source: '# Hi @kanban(id="x")' }] })
  const html = renderToStaticMarkup(<NotebookPreview host={{} as Host} path="a.ipynb" contents={contents} state={{}} onShowSource={() => {}} />)
  expect(html).toMatch(/<pre[^>]*># Hi @kanban\(id=&quot;x&quot;\)<\/pre>/)
  expect(html).not.toContain('called')
})
