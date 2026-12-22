// @vitest-environment jsdom

import { expect, it } from 'vitest'
import { mermaidFrame } from './mermaid-frame'

// jsdom runs no script in a frame, so this is the script that never loads;
// e2e/remote-pictures.spec.ts draws in the real one.
it('leaves nothing behind when Mermaid does not load, and tries again', async () => {
  const first = mermaidFrame()
  await expect(first).rejects.toThrow('did not load')
  expect(document.querySelector('iframe')).toBeNull()
  const second = mermaidFrame()
  expect(second).not.toBe(first)
  await expect(second).rejects.toThrow('did not load')
})
