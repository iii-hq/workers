/** What the workers are told, before it is drawn. */
import { describe, expect, it } from 'vitest'
import {
  changedOf,
  draftMark,
  dropOf,
  idOf,
  isHidden,
  pastOf,
  readChanges,
  readConfig,
  readVersions,
  restartsOf,
  rulerOf,
  said,
} from '../src/model/config'
import { answerConfig, configured } from './config'
import type { Json } from './world'

const get = (c = configured(), what = '', query: Json = {}) => answerConfig(c, 'GET', what, query, {}).body
const config = (c = configured()) => readConfig(get(c)) as NonNullable<ReturnType<typeof readConfig>>

describe('the fields', () => {
  it('say where each comes from, who restarts for it, and whether it is changed', () => {
    const c = configured()
    c.draft = [['notify', 'near_km', 1]]
    const all = config(c)
    expect(all.version).toBe(9)
    expect(all.workers.map((w) => [w.name, w.ours])).toEqual([
      ['http', false],
      ['api', true],
      ['notify', true],
    ])
    expect(changedOf(all)).toMatchObject([
      { worker: 'notify', key: 'near_km', value: 2, draft: 1, groups: ['app'], source: 'ui' },
    ])
    expect(restartsOf(changedOf(all))).toEqual(['app'])
  })
  it('are nothing where the answer is something else', () => {
    expect(readConfig({ workers: [] })).toBe(null)
    expect(readVersions({})).toBe(null)
    expect(readChanges(null)).toBe(null)
  })
  it('undo a draft: a value somebody had set is set again, the others go back to where they came from', () => {
    const c = configured()
    c.draft = [
      ['notify', 'near_km', 1],
      ['notify', 'quiet', true],
    ]
    expect(dropOf(changedOf(config(c)))).toEqual({ notify: { near_km: 2, quiet: null } })
  })
  it('know a draft that somebody else added to', () => {
    const c = configured()
    c.draft = [['notify', 'near_km', 1]]
    const mine = draftMark(config(c))
    c.draft.push(['http', 'timeout_ms', 1])
    expect(draftMark(config(c))).not.toBe(mine)
  })
})

describe('a secret in a worker’s configuration', () => {
  it('is known by its name and by what is inside, and a name that stands for one isn’t it', () => {
    expect(isHidden('push.api_key', 'abc')).toBe(true)
    expect(isHidden('url', 'postgres://ana:pw@db.acme.example/x')).toBe(true)
    expect(isHidden('adapter', { config: { password: 'pw' } })).toBe(true)
    expect(isHidden('keys', ['sk_live_0f9d0f9d0f9d'])).toBe(true)
    expect(isHidden('push.api_key', ['$', '{PUSH_KEY}'].join(''))).toBe(false)
    expect(isHidden('url', 'https://acme.example')).toBe(false)
    expect(isHidden('max_tokens', 200)).toBe(false)
  })
  it('is never said, changed or sent', () => {
    const c = configured()
    c.workers[2].fields[3].source = 'default'
    c.draft = [['notify', 'push.api_key', 'another']]
    const f = config(c).workers[2].fields[3]
    expect(f).toMatchObject({ hidden: true, editable: false, changed: true })
    expect(said(f.key, f.value)).toBe('not shown')
    expect(dropOf([f])).toEqual({})
  })
})

describe('a value in words', () => {
  it.each([
    ['timeout_ms', 8000, '8000 ms'],
    ['cors.max_age_s', 3600, '3600 s'],
    ['near_km', 0.1 + 0.2, '0.3 km'],
    ['page_size', 100, '100'],
    ['quiet', true, 'on'],
    ['name', '', 'empty'],
    ['name', 'a\u202Eb\nc', 'ab c'],
    ['origins', ['a', 'b'], 'a, b'],
    ['origins', [], 'none'],
    ['adapter', { a: 1 }, '{"a":1}'],
    ['adapter', null, 'nothing'],
  ])('%s %j', (key, value, words) => {
    expect(said(key, value as never)).toBe(words)
  })
})

describe('what a field was before', () => {
  it('is each value once, without the versions that failed', () => {
    const c = configured()
    const versions = readVersions(get(c, '/versions')) ?? []
    const changes = new Map(versions.map((v) => [v.number, readChanges(get(c, `/versions/${v.number}/diff`)) ?? []]))
    expect(versions[0].number).toBe(1)
    expect(pastOf('notify near_km', versions, changes)).toEqual([
      { value: 5, version: 0 },
      { value: 3, version: 2 },
      { value: 4, version: 7 },
      { value: 2, version: 8 },
    ])
    expect(pastOf('api page_size', versions, changes).map((p) => p.value)).toEqual([50, 100])
    expect(pastOf(idOf({ worker: 'notify', key: 'quiet' }), versions, changes)).toEqual([])
  })
  it('is how far its ruler goes', () => {
    expect(rulerOf([5, 3, 2])).toEqual({ min: 0, max: 10, step: 1 })
    expect(rulerOf([5000, 8000])).toEqual({ min: 0, max: 20000, step: 200 })
    expect(rulerOf([0.25])).toEqual({ min: 0, max: 0.5, step: 0.005 })
    expect(rulerOf([-4, 2])).toEqual({ min: -10, max: 10, step: 1 })
    expect(rulerOf([0])).toEqual({ min: 0, max: 10, step: 1 })
    expect(rulerOf([])).toBe(null)
  })
})
