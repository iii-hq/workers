// Run: node --test packages/console-ui/result-brief.test.mjs
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { describe, it } from 'node:test'
import { briefOf } from './result-brief.mjs'

const cases = new URL('../../session-manager/tests/golden/result-briefs.json', import.meta.url)

/** session-manager's own test reads the same file. */
describe('briefOf', () => {
  for (const { name, content, details, brief } of JSON.parse(readFileSync(cases, 'utf8'))) {
    it(name, () => assert.deepEqual(briefOf({ content, details }), brief))
  }
})
