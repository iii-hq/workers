import { describe, expect, it } from 'vitest'
import { cloudHref, cloudPageContext, cloudView, inviteOf, lineOf, type Station } from './cloud-line'
import type { CloudEnvironment, CloudProject } from './types'

const environment = (o: Partial<CloudEnvironment> = {}): CloudEnvironment => ({
  id: 'e1',
  name: 'production',
  branch: 'main',
  url: 'https://app.example',
  status: 'active',
  health: 'healthy',
  needs: [],
  live: { number: 41, at: '2026-12-22T09:00:00Z' },
  latest: null,
  not_live: null,
  ...o,
})
const project = (o: Partial<CloudEnvironment> | null = {}): CloudProject => ({ id: 'p1', name: 'storefront', team_slug: 'team', slug: 'storefront', how: 'repository', environment: o && environment(o) })
const line = (o: Partial<CloudEnvironment> | null = {}) => lineOf(project(o))
/** Each place as the person reads it: the open one with its words, in brackets. */
const read = (stations: Station[]) => stations.map((s) => (s.loud ? `[${s.title} / ${s.detail}]` : s.title)).join(` `)

describe('the line of a project', () => {
  it('folds to what is live while nothing asks for the person', () => {
    const l = line()
    expect(read(l.stations)).toBe('#41 live')
    expect(l.stations[0]).toMatchObject({ at: 'live', tone: 'ok', loud: false })
    expect(l.say).toBe('#41 is live.')
    expect(l.since).toBe(Date.parse('2026-12-22T09:00:00Z'))
  })

  it.each<[string, Partial<CloudEnvironment> | null, string, string]>([
    ['commits only here', { not_live: { count: 3, on_github: 0 } }, '[3 commits not live / On this machine] #41', '3 commits on this machine are not live. #41 is live.'],
    ['one on GitHub', { not_live: { count: 1, on_github: 1 } }, '[1 commit not live / On GitHub, main] #41', '1 commit of main is not live. #41 is live.'],
    ['some here and some on GitHub', { not_live: { count: 5, on_github: 2 } }, '3 commits [2 commits not live / On GitHub, main] #41', '3 commits on this machine are not live. 2 commits of main are not live. #41 is live.'],
    ['deploying', { latest: { number: 42, status: 'in_progress', stage: 'build' } }, '[Deploying #42 / Build] #41', 'Deploying #42, at Build. #41 is live.'],
    ['queued', { latest: { number: 42, status: 'queued', stage: null } }, '[Deploying #42 / Queued] #41', 'Deploying #42, queued. #41 is live.'],
    ['failed', { latest: { number: 42, status: 'failed', stage: 'build' } }, '[#42 failed at Build / #41 keeps serving] #41', '#42 failed at Build. #41 keeps serving.'],
    ['a plan waits', { latest: { number: 42, status: 'needs_action', stage: null } }, '[#42 needs you / Nothing changes until you approve] #41', '#42 needs you. #41 is live.'],
    ['a crash loop', { needs: [{ kind: 'crash_loop', count: 1 }] }, '[A worker is in a crash loop / #41 is live]', 'A worker is in a crash loop. #41 is live.'],
    ['down', { health: 'down' }, '[#41 is down / In production]', '#41 is down in production.'],
    ['degraded', { health: 'degraded' }, '[#41 is degraded / In production]', '#41 is degraded in production.'],
    ["didn't start", { status: 'stopped', needs: [{ kind: 'start_failed', count: 1 }] }, "[production didn't start / #41 was live]", "production didn't start. #41 was live."],
    ['stopped', { status: 'stopped', health: 'stopped' }, '[Stopped / #41 starts again]', 'Stopped. #41 starts again.'],
    ['stopped by its use', { status: 'stopped', needs: [{ kind: 'included_use_spent', count: 1 }] }, '[Stopped / The included use is spent]', 'Stopped. The included use is spent.'],
    ['the first deployment failed', { live: null, latest: { number: 1, status: 'failed', stage: 'workers' } }, '[#1 failed at Workers / Nothing is live yet] Nothing live', '#1 failed at Workers. Nothing is live yet.'],
    ['no production', null, 'Nothing live', 'Nothing is live yet.'],
  ])('says %s', (_, o, words, say) => {
    const l = line(o)
    expect(read(l.stations)).toBe(words)
    expect(l.say).toBe(say)
  })

  it('opens one place at most, the worst: sick, failed, a plan, deploying, GitHub, then this machine', () => {
    const behind = { not_live: { count: 4, on_github: 0 } }
    const failed = { latest: { number: 42, status: 'failed', stage: 'build' } }
    const sick = line({ ...behind, ...failed, health: 'down' })
    expect(read(sick.stations)).toBe('4 commits #42 [#41 is down / In production]')
    expect(read(line({ ...behind, ...failed }).stations)).toBe('4 commits [#42 failed at Build / #41 keeps serving] #41')
    for (const l of [sick, line(), line(behind)]) expect(l.stations.filter((s) => s.loud).length).toBeLessThanOrEqual(1)
  })

  it('draws the six steps of a deployment by the one it is at', () => {
    const steps = (o: Partial<CloudEnvironment>) => line(o).stations[0]?.ring
    expect(steps({ latest: { number: 42, status: 'failed', stage: 'resources' } })).toEqual(['ok', 'ok', 'stuck', 'none', 'none', 'none'])
    expect(steps({ latest: { number: 42, status: 'in_progress', stage: 'validation' } })).toEqual(['run', 'none', 'none', 'none', 'none', 'none'])
    // A step this page doesn't know is said by its name, and the ring is whole.
    const other = line({ latest: { number: 42, status: 'in_progress', stage: 'warm_up' } }).stations[0]
    expect(other).toMatchObject({ detail: 'warm_up', ring: ['run'] })
  })

  it('says where it is live when that is not production (D-138)', () => {
    const test = (o: Partial<CloudEnvironment> = {}) => ({ ...project(null), elsewhere: environment({ id: 'e2', name: 'test', live: { number: 1, at: '2026-12-22T09:00:00Z' }, ...o }) })
    const l = lineOf(test())
    expect(read(l.stations)).toBe('#1 live in test')
    expect(l.say).toBe('#1 is live in test.')
    expect(l.since).toBe(Date.parse('2026-12-22T09:00:00Z'))
    expect(read(lineOf(test({ not_live: { count: 1, on_github: 0 } })).stations)).toBe('[1 commit not live / On this machine] #1 in test')
    // Its two links open the environment the line is of, not the start of the page.
    expect(cloudPageContext('docs', test(), l)).toMatchObject({ at: 'env', env: 'e2' })
    expect(cloudHref('https://cloud.example', test())).toBe('https://cloud.example/team/storefront/test')
  })

  it('says nothing of commits nobody could count', () => {
    expect(line({ not_live: null }).stations).toHaveLength(1)
  })
})

describe('the two links', () => {
  it('goes to the page of the environment, or of the project without one', () => {
    expect(cloudHref('https://cloud.example/', project())).toBe('https://cloud.example/team/storefront/production')
    expect(cloudHref('https://cloud.example', project(null))).toBe('https://cloud.example/team/storefront')
    expect(cloudHref(null, project())).toBeNull()
    expect(cloudHref('https://cloud.example', { ...project(), slug: '' })).toBeNull()
  })

  it("opens the worker's page on the project, at the deployment the line talks about", () => {
    const at = (over: Partial<CloudEnvironment>) => {
      const p = project(over)
      return cloudPageContext('pa', p, lineOf(p))
    }
    const here = { at: 'env', env: 'e1', cloud_project: 'p1', project: 'pa' }
    expect(at({ latest: { number: 42, status: 'failed', stage: 'workers' } })).toEqual({ ...here, deployment: 42 })
    expect(at({ latest: { number: 42, status: 'needs_action', stage: null } })).toEqual({ ...here, deployment: 42 })
    expect(at({ latest: { number: 42, status: 'in_progress', stage: 'build' } })).toEqual({ ...here, deployment: 42 })
    // What is live is in trouble: that is the one, not a newer one that failed.
    expect(at({ health: 'down', latest: { number: 42, status: 'failed', stage: 'workers' } })).toEqual({ ...here, deployment: 41 })
    expect(at({})).toEqual({ ...here, deployment: null })
    expect(at({ not_live: { count: 3, on_github: 1 } })).toEqual({ ...here, deployment: null })
    const none = { ...project(), environment: null }
    expect(cloudPageContext('pa', none, lineOf(none))).toEqual({ at: 'start' })
  })
})

describe('a project with no link', () => {
  it('says why, and what to do about it', () => {
    expect(inviteOf('not_in_iii_cloud')).toMatchObject({ title: 'Not in iii cloud yet', action: { label: 'Put it online' }, choose: true })
    expect(inviteOf('no_github')).toMatchObject({ reason: 'No GitHub remote yet', action: null, choose: true })
    expect(inviteOf('signed_out')).toMatchObject({ action: { label: 'Sign in' }, choose: false })
    expect(inviteOf('unreachable')).toMatchObject({ title: "iii cloud didn't answer", action: null, choose: false })
    expect(inviteOf('error')).toMatchObject({ title: 'iii cloud answered with an error', action: null, choose: false })
    expect(inviteOf(null)).toMatchObject({ title: 'Not linked to iii cloud', reason: '' })
  })

  it('invites only inside the project', () => {
    expect(cloudView({ cloud: null, cloud_why: 'no_git' }, false)).toBeNull()
    expect(cloudView({ cloud: null, cloud_why: 'no_git' }, true)).toMatchObject({ kind: 'invite' })
    // "Put it online" takes the folder of the project it is on: nobody is asked which one it is (D-137).
    expect(cloudView({ cloud: null, cloud_why: 'not_in_iii_cloud', cloud_folder: '/p/docs' }, true)).toMatchObject({
      invite: { action: { label: 'Put it online', context: { at: 'setup', adding: true, path: '/p/docs' } } },
    })
  })
})

describe('what a project shows', () => {
  it('is nothing without the iii-cloud worker', () => {
    expect(cloudView({}, true)).toBeNull()
    expect(cloudView(null, true)).toBeNull()
  })

  it('is a line per linked project, with when it is from while iii cloud does not answer', () => {
    const read_at = '2026-12-22T10:00:00Z'
    const cloud = { account: 'connected', read_at, projects: [project(), { ...project(), id: 'p2' }] }
    expect(cloudView({ cloud }, false)).toMatchObject({ kind: 'lines', asOf: null, projects: [{ line: { id: 'p1' } }, { line: { id: 'p2' } }] })
    expect(cloudView({ cloud: { ...cloud, account: 'unreachable' } }, false)).toMatchObject({ asOf: Date.parse(read_at) })
  })
})
