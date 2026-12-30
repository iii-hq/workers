import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'

// Up to 25 dots a row move for as long as a chat works. The browser fades and
// moves them by itself; anything else in the keyframes costs work every frame.
it('changes only what the browser moves without painting', () => {
  const css = readFileSync(
    join(import.meta.dirname, 'dot-matrix.css'),
    'utf8',
  ).replace(/\/\*[\s\S]*?\*\//g, '')
  const films = [...css.matchAll(/@keyframes (\S+) \{([\s\S]*?)\n\}/g)]
  expect(films.map(([, name]) => name)).toEqual([
    'dm-comet',
    'dm-breathe',
    'dm-flicker',
    'dm-draw',
  ])
  for (const [, name, body] of films) {
    const changed = [...body.matchAll(/([\w-]+):/g)].map(([, what]) => what)
    expect(changed.length, name).toBeGreaterThan(0)
    for (const what of changed)
      expect(['opacity', 'transform'], name).toContain(what)
  }
})
