// @vitest-environment jsdom

import { expect, it } from 'vitest'
import { mermaidFrame } from './mermaid-frame'

it('lets nothing but its own script and `data:` through', async () => {
  const opened = mermaidFrame()
  const page = new DOMParser().parseFromString(
    document.querySelector('iframe')?.srcdoc ?? '',
    'text/html',
  )
  const nonce = page.querySelector('script')?.getAttribute('nonce')
  expect(nonce).toMatch(/^[0-9a-f]{32}$/)
  expect(page.querySelector('meta')?.content).toBe(
    `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data:; font-src data:`,
  )
  await expect(opened).rejects.toThrow('did not load')
})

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
