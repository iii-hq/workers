import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { FullModeConfirmContent } from './FullModeConfirmDialog'

it('marks the yes to full mode, and only it, for whoever acts for a person', () => {
  const html = renderToStaticMarkup(
    <FullModeConfirmContent onCancel={() => {}} onConfirm={() => {}} />,
  )
  const marked = html.match(
    /<button[^>]*data-agent-confirm="[^"]*"[^>]*>[^<]*/g,
  )
  expect(marked).toHaveLength(1)
  expect(marked?.[0]).toContain(
    'Every function runs in this conversation without asking',
  )
  expect(marked?.[0]).toMatch(/Enable full$/)
})
