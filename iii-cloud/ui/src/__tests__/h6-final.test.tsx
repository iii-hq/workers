// Round H, fix pass 4 (page): what the final review and the first-time users found.
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { base, pr, signedOut, TEAM } from '../fixtures/base'
import { agentRun, home, quiet } from '../fixtures/home-h2'
import { ACME, AS_OF, startStatus } from '../fixtures/start'
import { applyChange } from '../hub'
import { focusPlaceHeading } from '../parts'
import { placesOf } from '../Start'
import type { AgentRun, Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, homeGroup, homeOpen, mount, text, ui, usePage } from './util'

// This environment has no working storage: a stand-in the page reads and writes as the console's hook does.
// Vite stubs a stylesheet import in tests: read the file itself.
const node = (
  globalThis as unknown as {
    process: { cwd: () => string; getBuiltinModule: (n: string) => { readFileSync: (p: string, e: string) => string } }
  }
).process
const store = new Map<string, string>()
usePage()
beforeEach(() => {
  store.clear()
  // The fixtures read as of 14:40, whatever the clock says.
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(AS_OF)
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  })
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (s: Status | (() => Status), cloud: Record<string, unknown> = home.cloud, extra = {}) => {
  const h = await mount(s, ctx({ at: 'start' }), { ...cloudAnswers(cloud), ...extra })
  await settle()
  return h
}
const needs = () => el.querySelector('[role=region][aria-label="Needs you"]')
// A row's words as the person reads where it is first: "billing · dev · asked 3 h ago", the sentence, the action.
const items = () =>
  [...(needs()?.querySelectorAll('.cl-row') ?? [])].map(
    (x) =>
      `${x.querySelector('.cl-row-sub')?.textContent ?? ''}${x.querySelector('.cl-row-title')?.textContent ?? ''}${x.querySelector('.cl-row-act')?.textContent ?? ''}`,
  )
// The page head and the KPI strip say how many projects and environments, and how they are.
const bar = () =>
  `${el.querySelector('.cl-pagehead')?.textContent ?? ''}${el.querySelector('.cl-kpis')?.textContent ?? ''}`
const unreachable = { code: 'CLOUD_UNREACHABLE', message: 'iii cloud did not answer' }
const rcTest = `/teams/${TEAM.id}/environments/e-rc-test/deployments`
const rcProd = `/teams/${TEAM.id}/environments/e-rc-prod/deployments`
const prodBilling = `/teams/${ACME.id}/environments/e-billing-prod/deployments`
const empty = (path: string) => ({ [path]: { deployments: [] } })

describe('rr-final-01: Refresh says it when iii cloud cannot be reached', () => {
  it('"couldn\'t reach iii cloud · as of" with the error as its title, on a wide page and a phone', async () => {
    const s = quiet({ refresh_error: unreachable })
    await show(s)
    const said = () =>
      [...el.querySelectorAll('.iii-cloud-desc')].find((n) => n.textContent?.startsWith("couldn't reach"))
    expect(said()?.textContent).toBe("couldn't reach iii cloud · as of 14:40")
    expect(said()?.getAttribute('title')).toContain("Couldn't reach iii cloud")
    ui.narrow = true
    await show(s)
    // A phone keeps Refresh alone; the stale notice says the rest.
    expect(said()).toBeUndefined()
  })

  it('is not drawn when iii cloud answered', async () => {
    await show(quiet())
    expect(text()).not.toContain("couldn't reach iii cloud ·")
  })
})

describe('rr-final-04: a held refresh_error is asked again by the page', () => {
  it('reads with refresh again after the first backoff and recovers when iii cloud answers', async () => {
    let held = true
    const h = await show(() => (held ? quiet({ refresh_error: unreachable }) : quiet()))
    const fresh = () => h.calls.filter((c) => c.id === 'iii-cloud::status' && c.payload?.refresh === true).length
    const before = fresh()
    held = false
    await act(async () => void (await new Promise((r) => setTimeout(r, 2200))))
    await settle()
    expect(fresh()).toBeGreaterThan(before)
    expect(text()).not.toContain("couldn't reach iii cloud ·")
  })
})

describe('rr-final-02: a finished hand-off pressed once is not a need again', () => {
  const done = () =>
    quiet({
      agents: [agentRun('done', { last_activity_at: new Date(AS_OF).toISOString(), pr_open: false })],
    })
  const finished = () => items().find((i) => i.includes('Your agent finished'))

  it('is written when the need is pressed, and survives a reload', async () => {
    await show(done())
    expect(finished()).toBeTruthy()
    await click([...needs()!.querySelectorAll('button')].find((b) => /finished/.test(b.textContent ?? '')))
    await settle()
    expect(Object.keys(JSON.parse(store.get('iii-cloud:seen-done') ?? '{}'))).toEqual(['ho-b'])
    await show(done())
    expect(finished()).toBeUndefined()
  })

  it('an id seen over 24 h ago is a need again, and the set stays at 50', async () => {
    store.set('iii-cloud:seen-done', JSON.stringify({ 'ho-b': Date.now() - 25 * 3_600_000 }))
    await show(done())
    expect(finished()).toBeTruthy()
    store.set(
      'iii-cloud:seen-done',
      JSON.stringify(Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`ho-${i}`, Date.now() - i]))),
    )
    await show(done())
    await click([...needs()!.querySelectorAll('button')].find((b) => /finished/.test(b.textContent ?? '')))
    await settle()
    const seen = JSON.parse(store.get('iii-cloud:seen-done') ?? '{}')
    expect(Object.keys(seen)).toHaveLength(50)
    expect(seen['ho-b']).toBeDefined()
  })
})

describe('rr-final-03: applyChange lists hand-offs as the status does', () => {
  const run = (over: Partial<AgentRun>) => agentRun('working', { ...over })
  const status = () => quiet({ agents: [run({ handoff_id: 'ho-old', environment_id: 'e-billing-dev' })] })

  it("a hand-off of an environment replaces the environment's older one", () => {
    const next = applyChange(status(), {
      kind: 'agent',
      id: 'ho-new',
      record: run({ handoff_id: 'ho-new', environment_id: 'e-billing-dev' }),
    } as never)
    expect(next.agents?.map((a) => a.handoff_id)).toEqual(['ho-new'])
  })

  it('a done hand-off of the selected environment is not listed unless its pull request is open', () => {
    const s = quiet({ agents: [] })
    const env = s.project!.environment!.id
    const ev = (over: Partial<AgentRun>) =>
      ({
        kind: 'agent',
        id: 'ho-x',
        record: run({ handoff_id: 'ho-x', environment_id: env, state: 'done', ...over }),
      }) as never
    expect(applyChange(s, ev({ pr_open: false })).agents).toEqual([])
    expect(applyChange(s, ev({ pr_open: true })).agents?.map((a) => a.handoff_id)).toEqual(['ho-x'])
    // The worker's word goes before the pull request read last: it went up, and its pull request is still open (D-180).
    const branch = 'iii-cloud/fix-production'
    const open = {
      ...s,
      pr: { ...pr, head: branch },
      check: { ...base.check!, commit: pr.head_sha },
      handoff_brief: { commit: 'f00', worktree: { path: '/tmp/fix', branch } } as never,
    }
    expect(applyChange(open, ev({})).agents?.map((a) => a.handoff_id)).toEqual(['ho-x'])
    expect(applyChange(open, ev({ pr_open: false })).agents).toEqual([])
  })
})

describe('rr-final-05: a folder that is gone and whose project is gone too is not a failed read', () => {
  it('says the folder, and no "Couldn\'t read"', async () => {
    const recent = home.status.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-billing' ? { ...r, missing: true } : r,
    )
    const { [`/teams/${ACME.id}/projects/p-billing/environments`]: _a, ...cloud } = home.cloud
    await show(quiet({ recent_projects: recent }), cloud)
    expect(homeGroup('billing')?.textContent).toContain('Folder not found')
    expect(text()).not.toContain("Couldn't read")
    expect(bar()).toMatch(/of \d+ live/)
  })
})

describe('rr-final-06: an abandoned open that ends late keeps the newest refusal', () => {
  it("Stop waiting, then another project refused: the first one's late end does not erase or replace it", async () => {
    const later = async () => act(async () => void (await vi.advanceTimersByTimeAsync(50)))
    let late: (e: Error) => void = () => undefined
    let n = 0
    await mount(quiet(), ctx({ at: 'start' }), {
      ...cloudAnswers(home.cloud),
      'iii-cloud::project::use': () =>
        ++n === 1
          ? new Promise((_, no) => {
              late = no
            })
          : Promise.reject(Object.assign(new Error('The newest refusal.'), { code: 'INVALID_REQUEST' })),
    })
    await settle()
    // The page's own 20 s wait is the one faked (the mount above needs the real timers).
    vi.useFakeTimers({ toFake: ['Date', 'setTimeout', 'clearTimeout'] })
    vi.setSystemTime(AS_OF)
    await click(homeOpen('registry-2', 'dev'))
    await act(async () => void (await vi.advanceTimersByTimeAsync(21_000)))
    await click(btn('Stop waiting'))
    await click(homeOpen('billing', 'dev'))
    await later()
    expect(text()).toContain('The newest refusal.')
    await act(async () => late(Object.assign(new Error('The old one.'), { code: 'INVALID_REQUEST' })))
    await later()
    expect(text()).toContain('The newest refusal.')
    expect(text()).not.toContain('The old one.')
  })
})

describe('rr-final-07: a need and a recent deployment stay focusable while a project opens', () => {
  it('are aria-disabled and a press does nothing', async () => {
    let uses = 0
    await show(
      quiet({ agents: [agentRun('waiting_for_you', { question: 'Q?', question_source: 'agent' })] }),
      home.cloud,
      {
        'iii-cloud::project::use': () => {
          uses += 1
          return new Promise(() => undefined)
        },
      },
    )
    await click(homeOpen('registry-2', 'dev'))
    const side = [...(needs()?.querySelectorAll('button.cl-row') ?? [])] as HTMLButtonElement[]
    expect(side.every((b) => !b.disabled && b.getAttribute('aria-disabled') === 'true')).toBe(true)
    await click(side[0])
    expect(uses).toBe(1)
  })
})

describe('rr-final-08: a stale passed check of a never-deployed project', () => {
  it('asks to check again before the first deploy', async () => {
    const passed = { ...home.status.check!, problems: [], ready: true, deployable: true }
    const cloud = { ...home.cloud, ...empty(rcTest), ...empty(rcProd) }
    await show(quiet({ check: passed, check_stale: true }), cloud)
    const item = items().find((i) => i.startsWith('release-control · test')) ?? ''
    expect(item).toContain('Check release-control again before its first deploy')
    expect(item).toContain('Open the check')
  })
})

describe('rr-final-09: a refused browser sign-in is not drawn once connected', () => {
  it('goes when an API key connects', async () => {
    let s: Status = {
      ...startStatus,
      connection: { ...startStatus.connection, status: 'signed_out', user: null } as never,
    }
    await show(() => s, home.cloud, {
      'iii-cloud::connect': () => {
        throw Object.assign(new Error('x'), { code: 'BROWSER_SIGN_IN_UNAVAILABLE' })
      },
    })
    await click(btn('Sign in with your browser'))
    await settle()
    expect(text()).toContain("Browser sign-in isn't available")
    s = startStatus
    await click(btn('Refresh'))
    await settle()
    expect(text()).not.toContain("Browser sign-in isn't available")
    // Connected: the Account tab says who.
  })
})

describe('rr-final-10: the mini chat mark is written when the open succeeded', () => {
  it('a refused open leaves no mark', async () => {
    await show(
      quiet({ agents: [agentRun('waiting_for_you', { question: 'Q?', question_source: 'agent' })] }),
      home.cloud,
      {
        'iii-cloud::project::use': () => {
          throw Object.assign(new Error('No.'), { code: 'INVALID_REQUEST' })
        },
      },
    )
    await click([...needs()!.querySelectorAll('button')].find((b) => /Answer/.test(b.textContent ?? '')))
    await settle()
    expect(text()).toContain("Couldn't open")
    expect(store.get('iii-cloud:mini:open')).toBeUndefined()
  })
})

describe('rr-final-13: an aria-disabled button looks disabled', () => {
  it('has the rule, scoped to the page', async () => {
    const css = node.getBuiltinModule('node:fs').readFileSync(`${node.cwd()}/src/css/shell.css`, 'utf8')
    expect(css).toMatch(/\[data-iii-ui='iii-cloud'\] button\[aria-disabled='true'\]\s*\{[^}]*opacity:\s*0?\.5/)
  })
})

describe('rr-final-14', () => {
  it('focusPlaceHeading starts from the place the focus is in', async () => {
    const a = document.createElement('div')
    a.className = 'iii-cloud-main'
    a.innerHTML = '<h2 tabindex="-1">First</h2>'
    const b = document.createElement('div')
    b.className = 'iii-cloud-main'
    b.innerHTML = '<h2 tabindex="-1">Second</h2><button type="button">x</button>'
    document.body.append(a, b)
    b.querySelector('button')?.focus()
    expect(focusPlaceHeading()).toBe(true)
    expect(document.activeElement?.textContent).toBe('Second')
    a.remove()
    b.remove()
  })

  it('the cloud projects of an in-use folder that is gone are missing too', () => {
    const places = placesOf(quiet({ project_missing: true }))
    expect(places.length).toBeGreaterThan(1)
    expect(places.filter((p) => p.path === home.status.project!.path).every((p) => p.missing)).toBe(true)
  })
})

describe('lead-05: the project in use, in a team this account is not in', () => {
  it('says the not-in-team sentence with its way out, not "isn\'t known yet" and a failed read', async () => {
    const s = quiet({
      connection: { ...home.status.connection, teams: [{ ...ACME, role: 'owner' }] } as never,
    })
    const { [rcTest]: _a, [rcProd]: _b, ...cloud } = home.cloud
    await show(s, cloud)
    const card = homeGroup('release-control')?.textContent ?? ''
    expect(card).toContain('Not in team')
    expect(card).toContain('Switch account')
    expect(card).not.toContain("isn't known yet")
    expect(text()).not.toContain("Couldn't read")
  })
})

describe('trouble-13: the rows-only Try again shows busy', () => {
  it('is aria-busy after the press', async () => {
    const { [prodBilling]: _gone, ...cloud } = home.cloud
    await show(quiet(), cloud)
    await click(btn('Try again'))
    expect(btn('Try again')?.getAttribute('aria-busy')).toBe('true')
  })
})

describe('the account is named name first, in Home, the header and the dialog', () => {
  it('Home says the name', async () => {
    const s = quiet({
      connection: {
        ...home.status.connection,
        user: { id: 'u1', email: 'ana@example.com', name: 'Ana Souza' },
      } as never,
    })
    await mount(s, ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
    expect(text()).toContain('Signed in as Ana Souza')
    expect(text()).not.toContain('Signed in as ana@example.com')
  })
})

describe('the Projects head says how the environments are', () => {
  it('all live, on a phone too', async () => {
    const cloud = { ...home.cloud, [rcTest]: home.cloud[rcProd] }
    // The project in use alone: its two environments, both serving.
    await show(quiet({ recent_projects: [] }), cloud)
    expect(bar()).toContain('2of 2 live0 failed')
    ui.narrow = true
    await show(quiet({ recent_projects: [] }), cloud)
    expect(bar()).toContain('2of 2 live0 failed')
  })

  it('some held or failed: x of n, with the rest', async () => {
    await show(quiet())
    expect(bar()).toMatch(/\d+of \d+ live\d+ failed · \d+ not deployed/)
  })

  it('is left out while a project is still read', async () => {
    const never = new Promise(() => undefined)
    await mount(quiet(), ctx({ at: 'start' }), {
      'iii-cloud::api': (q: Record<string, unknown>) =>
        String(q.path).includes('p-billing/environments') ? never : cloudAnswers(home.cloud)['iii-cloud::api'](q),
    })
    await settle()
    expect(bar()).not.toMatch(/of \d+ live/)
    expect(text()).toContain('Reading 1 more project')
  })
})

describe('first-time users', () => {
  it('u1: the API key form folds back to its link while a code waits', async () => {
    const waiting = {
      ...signedOut,
      status: 'waiting' as const,
      device: {
        user_code: 'WXYZ-1234',
        verification_uri: 'https://cloud.iii.dev/device',
        expires_at: new Date(Date.now() + 9e5).toISOString(),
      },
    }
    let s = { ...base, connection: signedOut, project: null } as Status
    await mount(
      () => s,
      {},
      {
        'iii-cloud::connect': () => {
          s = { ...s, connection: waiting }
          return {}
        },
      },
    )
    await click(btn("Can't use a browser here? Use an API key"))
    expect(el.querySelector('input[aria-label="API key"]')).not.toBeNull()
    await click(btn('Sign in with your browser'))
    await settle()
    expect(text()).toContain('WXYZ-1234')
    expect(el.querySelector('input[aria-label="API key"]')).toBeNull()
    // It can still be opened again.
    await click(btn("Can't use a browser here? Use an API key"))
    expect(el.querySelector('input[aria-label="API key"]')).not.toBeNull()
  })
})
