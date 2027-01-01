// What a widget asks of the app, when something of a later catalogue than the widgets' was taken in.
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { LEAST, laterOf } from '../src/since.mjs'

test('only what a widget may use, and only what is later, counts', () => {
  const SINCE = { Ring: 8, 'Chart.curve': 4, 'Chart.glow': 11, Orbit: 12, 'Image.file': 11, Sheet: 11 }
  const components = {
    Ring: { props: { size: [] } },
    Chart: { props: { curve: [], glow: [] } },
    Orbit: { props: { turns: [] } },
    // Without its `file`, which no widget has.
    Image: { props: { src: [] } },
  }
  expect(laterOf({ SINCE, components })).toEqual({ 'Chart.glow': 11, Orbit: 12 })
})

test('the table that the worker embeds says it', () => {
  const { since } = JSON.parse(readFileSync(new URL('../dist/sdk.json', import.meta.url), 'utf8'))
  expect(since.least).toBe(LEAST)
  for (const later of Object.values(since.later)) expect(later).toBeGreaterThan(LEAST)
})
