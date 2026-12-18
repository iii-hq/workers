// A read that failed or hasn't answered is never shown as "nothing there": "Reading…" and "couldn't be read · Try
// again" are their own states (SC-05, SC-07, SC-12, Manage `fresh`), the hub's backoff and shared fresh read
// (SC-06, GP-12), the Guard's Try again, and Home's team the account isn't in (GP-08).
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { clock } from '../asked'
import { base } from '../fixtures/base'
import { DEV, home, homeCloud } from '../fixtures/manage'
import { billing, startCloud, startStatus } from '../fixtures/start'
import { hubOf } from '../hub'
import { Guard } from '../parts'
import type { RecentProject, Status } from '../types'
import { btn, cloudAnswers, ctx, envItem, flush, homeGroup, mount, text, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
/** Every cloud read answers as the board does, except the paths `fails` names: those answer 503. */
const failing = (fails: RegExp) => {
  const ok = cloudAnswers(homeCloud)['iii-cloud::api']
  const api = (p: Record<string, unknown>) =>
    fails.test(String(p.path)) ? { status: 503, body: { message: 'Down.' } } : ok(p)
  return { 'iii-cloud::api': api, 'iii-cloud::api::write': api }
}

describe('a failed read is not an empty fact', () => {
  it("the environment's deployment list failing is not 'Not deployed yet' or 'Nothing new to deploy'", async () => {
    await mount(home as Status, ctx({ at: 'env', env: DEV.id }), failing(/\/environments\/[^/]+\/deployments$/))
    await settle()
    expect(text()).not.toContain('Not deployed yet')
    expect(text()).not.toContain('Nothing new to deploy')
    expect(text()).not.toContain('Nothing is live')
    expect(text()).toMatch(/couldn't be read/)
    expect(btn('Try again')).toBeTruthy()
  })

  it('the sidebar line says it could not read, never "Not deployed yet"', async () => {
    await mount(home as Status, ctx({ at: 'env', env: DEV.id }), failing(/\/deployments$/))
    await settle()
    expect(envItem('dev')?.textContent).toBe("devCouldn't read · try again")
    expect(envItem('production')?.textContent).not.toContain('Not deployed yet')
  })

  it('the workers and the data say they could not be read, instead of vanishing', async () => {
    await mount(home as Status, ctx({ at: 'env', env: DEV.id }), failing(/\/health$|\/resources$/))
    await settle()
    expect(text()).toContain("The workers couldn't be read")
    expect(text()).toContain("The data iii cloud made couldn't be read")
  })

  it('an answer that is empty still says what it is', async () => {
    const cloud = { ...homeCloud }
    await mount(home as Status, ctx({ at: 'env', env: DEV.id }), cloudAnswers(cloud))
    await settle()
    expect(text()).not.toContain('deployment list')
    expect(text()).not.toContain('what is deployed couldn')
  })
})

describe('Guard', () => {
  it('Try again mounts the panel again', async () => {
    let boom = true
    const Child = () => {
      if (boom) throw new Error('x')
      return <p>fine now</p>
    }
    const spy = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const { createRoot } = await import('react-dom/client')
    const box = document.createElement('div')
    document.body.append(box)
    const root = createRoot(box)
    await act(async () =>
      root.render(
        <Guard what="Activity">
          <Child />
        </Guard>,
      ),
    )
    expect(box.textContent).toContain("Activity can't be shown")
    boom = false
    const retry = [...box.querySelectorAll('button')].find((b) => b.textContent === 'Try again')
    await act(async () => retry?.click())
    expect(box.textContent).toContain('fine now')
    await act(async () => root.unmount())
    box.remove()
    spy.mockRestore()
  })
})

describe('Guard and the route', () => {
  it('a panel that broke is tried again when the route changes; one that works keeps its state', async () => {
    let boom = true
    const Child = () => {
      if (boom) throw new Error('x')
      return <p>fine now</p>
    }
    const spy = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const { createRoot } = await import('react-dom/client')
    const box = document.createElement('div')
    document.body.append(box)
    const root = createRoot(box)
    const at = (route: string) =>
      root.render(
        <Guard what="This part of the page" resetOn={route}>
          <Child />
        </Guard>,
      )
    await act(async () => at('home'))
    expect(box.textContent).toContain("This part of the page can't be shown")
    boom = false
    await act(async () => at('home'))
    expect(box.textContent).toContain("can't be shown")
    await act(async () => at('env'))
    expect(box.textContent).toContain('fine now')
    await act(async () => root.unmount())
    box.remove()
    spy.mockRestore()
  })
})

describe('the hub', () => {
  it('a refresh(true) while one is going shares it', async () => {
    const h = await mount(base, ctx({ at: 'home' }))
    const hub = hubOf(h.host)
    const before = h.calls.filter((c) => c.id === 'iii-cloud::status').length
    await act(async () => {
      await Promise.all([hub.refresh(true, true), hub.refresh(true, true), hub.refresh(true, true)])
    })
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status').length - before).toBe(1)
  })

  it('a refresh(true) asked after a write is a read of its own, not swallowed by the one going', async () => {
    const h = await mount(base, ctx({ at: 'home' }))
    const hub = hubOf(h.host)
    const before = h.calls.filter((c) => c.id === 'iii-cloud::status').length
    await act(async () => {
      await Promise.all([hub.refresh(true, true), hub.refresh(true)])
    })
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status').length - before).toBe(2)
  })

  it('a worker that does not answer is asked again by itself, then the page is current again', async () => {
    let down = false
    const status = () => {
      if (down) throw new Error('worker gone')
      return base
    }
    const h = await mount(status as unknown as Status, ctx({ at: 'home' }))
    const hub = hubOf(h.host)
    down = true
    await act(async () => void (await hub.refresh(true)))
    expect(hub.get().error).not.toBeNull()
    down = false
    // The first retry comes after 2 s.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 2300))
    })
    await settle()
    expect(hub.get().error).toBeNull()
  }, 10_000)

  it('a time that is not today carries its date', () => {
    expect(clock('2020-01-02T10:30:00Z')).toMatch(/^2 Jan \d\d:\d\d$/)
  })
})

describe("Home: a project in a team this account isn't in", () => {
  it('says so once iii cloud answers 404 for it, and does not say Deleted', async () => {
    const other: RecentProject = { ...billing, team_id: 't-other', team_name: 'Other' }
    const status = { ...startStatus, recent_projects: [other] } as Status
    const calls: string[] = []
    const api = cloudAnswers(startCloud)['iii-cloud::api']
    const h = await mount(status, ctx({ at: 'start' }), {
      'iii-cloud::api': (p: Record<string, unknown>) => {
        calls.push(String(p.path))
        return api(p)
      },
    })
    await settle()
    void h
    const row = homeGroup('billing')
    expect(row?.textContent).toContain('Not in team Other with this account')
    expect(row?.textContent).not.toContain('Deleted')
    expect(row?.textContent).toContain('Switch account')
    // The teams were read at sign-in and may be old: the project is read anyway; the teams only word a 404.
    expect(calls.filter((c) => c.includes('t-other'))).not.toEqual([])
  })
})
