// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { liveDraftText, onDraftReplaced, replaceLiveDraft } from './live-drafts'

function Composer() {
  const [generation, setGeneration] = useState(0)
  useEffect(() => onDraftReplaced('a', () => setGeneration((g) => g + 1)), [])
  return <p key={generation}>{liveDraftText('a') ?? 'old'}</p>
}

it('shows a replaced draft before the next key can be pressed', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  await act(async () => root.render(<Composer />))
  // As in the browser, where nothing draws for us before the next event.
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
  replaceLiveDraft('a', 'from another tab')
  expect(host.textContent).toBe('from another tab')
  root.unmount()
  vi.unstubAllGlobals()
})
