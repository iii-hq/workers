// One Console on two screens, a person on each in a project of their own, and an agent that takes up a third: each
// screen stays on the project that was opened there (D-226). The machine has one project in use, the last one taken up.
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { CloudPage } from '../CloudPage'
import { ACME, startStatus } from '../fixtures/start'
import { clearHubStore, hubOf } from '../hub'
import { EVENTS_FN } from '../model'
import { onScreen } from '../onScreen'
import type { Route } from '../route'
import type { LinkedHere, Project, RecentProject, Status } from '../types'
import { fakeHost } from './host'
import { ctx } from './util'

const names = ['shop', 'loja', 'site'] as const
type Name = (typeof names)[number]
const envOf = (name: Name) => `e-${name}`
const project = (name: Name): Project => {
  const p = startStatus.project as Project
  const env = { ...p.environments[0], id: envOf(name), name: 'production', production: true, manifest: null, url: null }
  return {
    ...p,
    path: `/home/you/work/${name}`,
    repository: `ada/${name}`,
    team: { id: ACME.id, name: ACME.name, slug: ACME.slug },
    environment: env,
    environments: [env],
    cloud_project: { id: `p-${name}`, name, slug: name },
    cloud_projects: [],
  }
}
const recent = (name: Name): RecentProject => ({
  path: `/home/you/work/${name}`,
  repository: `ada/${name}`,
  cloud_project_id: `p-${name}`,
  cloud_project_name: name,
  team_id: ACME.id,
  team_name: ACME.name,
  environment_id: envOf(name),
  environment_name: 'production',
  mode: 'worktree',
  used_at: new Date().toISOString(),
})

/** The worker, as `iii-cloud/src/in_use.rs` has it: one project in use, and what each screen stays on beside it. */
function machine() {
  const uses: { by: string; env: string }[] = []
  const screens = new Map<string, ReturnType<typeof fakeHost>>()
  const kept = new Set<string>()
  let inUse: Name | null = null
  const take = (by: string, env: string) => {
    uses.push({ by, env })
    if (inUse) kept.add(envOf(inUse))
    inUse = names.find((n) => envOf(n) === env) as Name
    kept.add(env)
    const record = project(inUse)
    setTimeout(() => {
      for (const h of screens.values())
        act(() => h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind: 'project', id: 'current', record }))
    }, 0)
    return record
  }
  const status = (p: Record<string, unknown>): Status => {
    const asked = p._screen as string | undefined
    const name = asked === undefined ? inUse : kept.has(asked) ? names.find((n) => envOf(n) === asked) : null
    return {
      ...startStatus,
      project: name ? project(name) : null,
      recent_projects: names.filter((n) => n !== name).map(recent),
      linked_projects: names.map(
        (n): LinkedHere => ({ ...recent(n), cloud_project_slug: n, team_id: ACME.id, team_name: ACME.name }),
      ),
    }
  }
  const screen = (by: string) => {
    const h = fakeHost(status, {
      'iii-cloud::project::use': (p: Record<string, unknown>) => take(by, String(p.environment_id)),
      'iii-cloud::api': (p: { path?: string }) =>
        p.path?.endsWith('/deployments')
          ? { status: 200, body: { deployments: [] } }
          : { status: 404, body: { code: 'NOT_FOUND', message: '' } },
    })
    screens.set(by, h)
    return h
  }
  return {
    uses,
    screen,
    agent: (name: Name) => take('agent', envOf(name)),
    drop: (name: Name) => kept.delete(envOf(name)),
  }
}

const roots: Root[] = []
beforeEach(() => {
  clearHubStore()
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
})
afterEach(() => {
  for (const r of roots.splice(0)) act(() => r.unmount())
  document.body.replaceChildren()
})
const pass = (ms: number) => act(async () => void (await new Promise((r) => setTimeout(r, ms))))

/** A browser of its own opens the project's Details, or where `at` says: its page, and what it reads there. */
async function open(m: ReturnType<typeof machine>, by: string, name: Name, at?: Route) {
  // Each browser has its own storage: what the one before kept is not here.
  sessionStorage.clear()
  const h = m.screen(by)
  const el = document.body.appendChild(document.createElement('div'))
  const root = createRoot(el)
  roots.push(root)
  const context = { at: 'env', env: envOf(name), cloud_project: `p-${name}`, project: name, deployment: null }
  const host = onScreen(h.host)
  await act(async () =>
    root.render(
      <CloudPage host={host} panelSide="right" tabId="t" onRequestClose={() => {}} {...ctx(at ?? context)} />,
    ),
  )
  await pass(50)
  return {
    el,
    h: { ...h, host },
    text: () => el.textContent ?? '',
    on: () => el.querySelector('nav [aria-label^="Project:"] .iii-cloud-topname')?.textContent,
  }
}

describe('two screens in two projects', () => {
  it('each stays where its person opened it, and nobody opens a project again', async () => {
    const m = machine()
    const pc = await open(m, 'pc', 'shop')
    const phone = await open(m, 'phone', 'loja')
    for (let i = 0; i < 10; i++) await pass(50)
    expect(m.uses).toEqual([
      { by: 'pc', env: 'e-shop' },
      { by: 'phone', env: 'e-loja' },
    ])
    expect([pc.on(), phone.on()]).toEqual(['shop', 'loja'])
  })

  it('an agent that takes up a third project moves neither', async () => {
    const m = machine()
    const pc = await open(m, 'pc', 'shop')
    const phone = await open(m, 'phone', 'loja')
    m.agent('site')
    await pass(200)
    expect(m.uses.filter((u) => u.by !== 'agent')).toHaveLength(2)
    expect([pc.on(), phone.on()]).toEqual(['shop', 'loja'])
  })

  it('a Check that was open stays the Check of its own project (D-230)', async () => {
    const m = machine()
    m.agent('shop')
    const pc = await open(m, 'pc', 'shop', { at: 'deploy', env: envOf('shop') })
    expect(pc.on()).toBe('shop')
    await open(m, 'phone', 'loja')
    await pass(100)
    expect(pc.on()).toBe('shop')
    expect(pc.text()).not.toMatch(/deleted|removed|Not an environment/)
  })

  const places: [string, Route | undefined][] = [
    ['its Details', undefined],
    ['the Check', { at: 'deploy', env: envOf('shop') }],
    ['the secrets', { at: 'secrets', env: envOf('shop') }],
  ]
  it.each(
    places,
  )('one whose project the machine has nothing of any more, on %s, says so with one press back, and takes nothing up by itself', async (_, at) => {
    const m = machine()
    m.agent('shop')
    const pc = await open(m, 'pc', 'shop', at)
    await open(m, 'phone', 'loja')
    const before = m.uses.length
    m.drop('shop')
    await act(async () => void (await hubOf(pc.h.host).refresh(true)))
    await pass(100)
    expect(m.uses).toHaveLength(before)
    expect(pc.text()).not.toMatch(/deleted|Not an environment/)
    const back = [...pc.el.querySelectorAll('button')].find((b) => b.textContent === 'Open shop')
    expect(back).toBeTruthy()
    await act(async () => back?.click())
    await pass(100)
    expect(m.uses.slice(before)).toEqual([{ by: 'pc', env: 'e-shop' }])
    expect(pc.on()).toBe('shop')
  })
})
