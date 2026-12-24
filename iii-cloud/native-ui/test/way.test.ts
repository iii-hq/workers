/** The way back to the version before says how that one was, and is the brightest button only where it is the likeliest thing to do. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { wayOf, wayText } from '../src/model/deploys'
import { app, DESK, FOLD, hold, PHONE, read, type Worker, worker } from './fake'
import { mended } from './hands'
import { giveInside, inside } from './inside'
import { world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const BACK = 'back:cour-prod'
const open = async (w: Worker, env: object = PHONE, page = 'env') => {
  host = await app(giveInside(w, inside()), { env } as never)
  await host.mount(page, { id: 'cour-prod' })
  await host.tick(600)
  return w
}
/** The line under the buttons. */
const line = () => read(host, 'steps').filter((t) => /served for|answer/.test(t))
const quiet = (w: Worker) => {
  w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q) => ({ ...q, errors: 0 }))
  return w
}

describe.each([
  ['a phone', PHONE],
  ['a fold', FOLD],
  ['a desk', DESK],
])('the way back on %s', (_, env) => {
  it('to a version that failed too is said to be that, leads to where the others are, and is no bright button', async () => {
    const w = await open(worker(mended()), env)
    expect(host.prop(BACK, 'kind')).toBe('outline')
    expect(host.prop(BACK, 'text')).toBe('Go back to a version')
    expect(line()).toEqual([
      expect.stringMatching(/^#58 served for 14 minutes before it, and \d+ of \d+ requests failed\.$/),
    ])
    await host.press(BACK)
    await host.tick(300)
    expect(host.deck.at(-1)).toMatchObject({ name: 'back', params: { env: 'cour-prod' } })
    expect(w.cloud.writes).toEqual([])
  })
  it('is bright while it fails and the version before was well', async () => {
    await open(worker(world()), env)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #56', 'primary'])
    expect(line()).toEqual([
      expect.stringMatching(
        /^Press and hold\. #56 served for \d+ hours? .*before it, and (none|\d) of [\d,]+ requests failed\.$/,
      ),
    ])
  })
})

describe('the brightest button', () => {
  it('is none that goes back while all is well, though that version was well too', async () => {
    const w = quiet(worker(mended()))
    await open(w)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #58', 'outline'])
    expect(line()).toEqual([expect.stringMatching(/ before it, and none of \d+ requests failed\.$/)])
    await hold(host, BACK)
    await host.tick(300)
    expect(w.cloud.writes).toHaveLength(1)
  })
  it('is none that goes back where nobody knows how that version was', async () => {
    const w = worker(world())
    // It served two days ago: its requests aren't in the day that is counted.
    for (const d of w.cloud.deployments['cour-prod']) {
      const back = 3 * 86_400_000
      if (d.number === 57) d.finished_at = new Date(Date.parse(String(d.finished_at)) - back).toISOString()
      if (d.number === 56) d.finished_at = new Date(Date.parse(String(d.finished_at)) - back - 60_000).toISOString()
    }
    await open(w)
    expect(host.prop(BACK, 'kind')).toBe('outline')
    expect(line()).toEqual([expect.stringMatching(/^Press and hold\. #56 served for [^,]* before it\.$/)])
  })
})

describe('what is said of the version before', () => {
  it('is nothing where there is none, or where something is in the way', () => {
    expect(wayOf([], null)).toBeNull()
  })
  it('counts one request as one', () => {
    const b = { target: { number: 8 }, served: 60_000, bad: false } as never as Parameters<typeof wayText>[0]
    expect(wayText({ ...b, count: { requests: 1, errors: 0 } })).toBe(
      '#8 served for 1 minute before it, and none of 1 request failed.',
    )
    expect(wayText({ ...b, count: null })).toBe('#8 served for 1 minute before it.')
    expect(wayText({ ...b, served: null, count: null })).toBe('')
  })
})
