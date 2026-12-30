import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'

const read = (file: string) =>
  readFileSync(join(import.meta.dirname, file), 'utf8').replace(
    /\/\*[\s\S]*?\*\//g,
    '',
  )

// These run for as long as a chat works or Traces is live. The browser fades
// and moves an element by itself; anything else in their keyframes makes it
// repaint the page for every frame.
it.each([
  ['a chat’s dots', 'dot-matrix.css', 'dot-matrix-run'],
  ['the ring of a pulsing dot', '../../index.css', 'pulse-ring'],
  ['the ring of a live dot', '../../index.css', 'live-ring'],
])('%s only fade and move', (_what, file, name) => {
  const [, body] =
    read(file).match(new RegExp(`@keyframes ${name} \\{([\\s\\S]*?)\\n\\}`)) ??
    []
  const changed = [...(body ?? '').matchAll(/([\w-]+):/g)].map(([, it]) => it)
  expect(changed.length).toBeGreaterThan(0)
  for (const what of changed) expect(['opacity', 'transform']).toContain(what)
})
