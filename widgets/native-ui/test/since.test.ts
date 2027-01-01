// What a widget asks of the app, when the SDK is of a later catalogue than the widgets are.
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { LEAST, laterOf } from '../src/since.mjs'

const NEWER = {
  version: 12,
  SINCE: { Ring: 8, 'Chart.curve': 4, 'Chart.glow': 11, Orbit: 12, 'Image.file': 11, Sheet: 11 },
  components: {
    Ring: { props: { size: [] } },
    Chart: { props: { curve: [], glow: [] } },
    Orbit: { props: { turns: [] } },
    // Without its `file`, which no widget has.
    Image: { props: { src: [] } },
  },
}

test('only what a widget may use, and only what is later, counts', () => {
  expect(laterOf({ ...NEWER, others: ['createList', 'parseUrl'] })).toEqual({ 'Chart.glow': 11, Orbit: 12 })
})

test('what nobody wrote down since when counts as the newest', () => {
  expect(laterOf({ ...NEWER, others: ['pickFiles'] })).toMatchObject({ pickFiles: 12 })
})

test('the table that the worker embeds says it', () => {
  const { since } = JSON.parse(readFileSync(new URL('../dist/sdk.json', import.meta.url), 'utf8'))
  expect(since.least).toBe(LEAST)
  for (const later of Object.values(since.later)) expect(later).toBeGreaterThan(LEAST)
})
