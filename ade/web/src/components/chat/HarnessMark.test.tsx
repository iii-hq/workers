import { renderToStaticMarkup } from 'react-dom/server'
import { expect, test } from 'vitest'
import { HarnessMark } from './HarnessMark'

test.each([
  'acp-antigravity',
  'acp-claude',
  'acp-codex',
  'acp-grok',
  'acp-opencode',
])('%s shows a brand mark, not an initial', (harnessId) => {
  const html = renderToStaticMarkup(
    <HarnessMark harnessId={harnessId} name="X" />,
  )
  // The harness's own logo (lib/harness-marks): a colour one is an <img>,
  // a mono one the provider mark; never the initial-letter tile.
  expect(html).toMatch(/data-harness-mark="|data-provider-icon="mark"/)
  expect(html).not.toContain('data-provider-icon="initial"')
})

test('an unknown harness keeps the initial-letter tile', () => {
  const html = renderToStaticMarkup(
    <HarnessMark harnessId="acp-mine" name="Mine" />,
  )
  expect(html).toContain('data-provider-icon="initial"')
})
