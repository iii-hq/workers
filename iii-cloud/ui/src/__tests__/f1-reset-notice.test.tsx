// The "records were set aside" notice shows wherever the page opens, once: first-run sign-in (everything set
// aside), setup and a project's places through CloudPage's shared notes, Home through its own list.
import { describe, expect, it } from 'vitest'
import { base, ENV, signedOut } from '../fixtures/base'
import type { Status } from '../types'
import { btn, click, ctx, el, mount, text, usePage } from './util'

usePage()

const HEADLINE = 'Some local records were set aside'
const reset = { at: '2026-12-08T10:00:00Z', sections: ['everything'], file: '/data/state.json.bad-20261208T100000Z' }
const count = () => text().split(HEADLINE).length - 1

describe('the reset notice', () => {
  it('shows on first-run sign-in, where nothing is left to show it on Home', async () => {
    await mount({ ...base, connection: signedOut, project: null, reset } as Status)
    expect(count()).toBe(1)
    expect(text()).toContain(reset.file)
  })

  it('shows on setup', async () => {
    await mount({ ...base, reset }, ctx({ at: 'setup' }))
    expect(count()).toBe(1)
  })

  it("shows on a project's place", async () => {
    await mount({ ...base, reset }, ctx({ at: 'env', env: ENV.id }))
    expect(count()).toBe(1)
  })

  it('shows once on Home, and Dismiss calls the worker', async () => {
    const h = await mount({ ...base, reset }, ctx({ at: 'start' }))
    expect(count()).toBe(1)
    await click(btn('Dismiss'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::state::reset::dismiss')).toBe(true)
  })

  it('says so when the file could not be set aside', async () => {
    await mount({ ...base, connection: signedOut, project: null, reset: { ...reset, file: '' } } as Status)
    expect(text()).toContain("couldn't set them aside")
    expect(el.textContent).not.toContain('set aside in ')
  })

  it('is absent without a reset', async () => {
    await mount({ ...base, connection: signedOut, project: null } as Status)
    expect(count()).toBe(0)
  })
})
