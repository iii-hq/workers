import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

const html = readFileSync(new URL('../../index.html', import.meta.url), 'utf8')

it('the modules every worker script imports download with the page, after the import map', () => {
  const map = html.indexOf('<script type="importmap">')
  const preloads = [
    ...html.matchAll(/<link rel="modulepreload" href="([^"]+)"/g),
  ]
  expect(preloads.map((link) => link[1])).toEqual([
    './vendor/react.js',
    './vendor/react-dom.js',
    './vendor/jsx-runtime.js',
    './vendor/console-ui.js',
    './vendor/icons.js',
  ])
  for (const link of preloads) {
    expect(html).toContain(`": "${link[1]}"`)
    // A map parsed after a module started loading is refused.
    expect(link.index).toBeGreaterThan(map)
  }
})
