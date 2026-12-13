import { renderToStaticMarkup } from 'react-dom/server'
import { expect, test } from 'vitest'
import { HarnessMark } from './HarnessMark'

test.each([
  'acp-antigravity',
  // No longer a built-in agent, but old conversations still carry the id.
  'acp-claude',
  'acp-codex',
  'acp-grok',
  'acp-opencode',
])('%s shows a brand mark, not an initial', (harnessId) => {
  const html = renderToStaticMarkup(
    <HarnessMark harnessId={harnessId} name="X" />,
  )
  expect(html).toContain('data-provider-icon="mark"')
})

test('an unknown harness keeps the initial-letter tile', () => {
  const html = renderToStaticMarkup(
    <HarnessMark harnessId="acp-mine" name="Mine" />,
  )
  expect(html).toContain('data-provider-icon="initial"')
})
