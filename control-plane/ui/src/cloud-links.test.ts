import { describe, expect, it } from 'vitest'
import { fetchCloudChoices } from './api'
import { type CloudChoice, choiceGroups, linkRows } from './cloud-links'
import type { CloudProject, ProjectCloud } from './types'

const linked = (id: string, how: string): CloudProject => ({ id, name: `name-${id}`, team_slug: 'team', slug: id, how, environment: null })
const cloud: ProjectCloud = { account: 'connected', read_at: null, projects: [linked('a', 'chosen'), linked('b', 'repository')] }
const choice = (id: string, repository: string | null = 'team/repo', team = 't1'): CloudChoice => ({ id, name: `name-${id}`, team: { id: team, name: `Team ${team}`, slug: team }, repository })

describe('what is linked', () => {
  it('says how each one came to be', () => {
    expect(linkRows(cloud, [], new Set())).toEqual([
      { id: 'a', name: 'name-a', how: 'Chosen by you' },
      { id: 'b', name: 'name-b', how: 'Same repository' },
    ])
  })

  it('shows a change before iii cloud is read again, and each one once after', () => {
    expect(linkRows(cloud, [choice('c')], new Set(['b'])).map((r) => r.id)).toEqual(['c', 'a'])
    expect(linkRows(cloud, [choice('a')], new Set()).map((r) => r.id)).toEqual(['a', 'b'])
    expect(linkRows(null, [], new Set())).toEqual([])
  })
})

describe('what can be linked', () => {
  it('is what is not linked yet, by team, one from a CI too', () => {
    const groups = choiceGroups([choice('a'), choice('c'), choice('d', null, 't2')], linkRows(cloud, [], new Set()))
    expect(groups).toEqual([
      { label: 'Team t1', options: [{ value: 'c', label: 'name-c', description: 'team/repo', keywords: ['name-c', 'team/repo', 'Team t1'] }] },
      { label: 'Team t2', options: [{ value: 'd', label: 'name-d', description: 'Sent by your CI', keywords: ['name-d', '', 'Team t2'] }] },
    ])
  })

  it('is read as the person, in every team they are in now, without what is being deleted', async () => {
    const asked: unknown[] = []
    const answers: Record<string, unknown> = {
      // Joined after this machine signed in: `connection.teams` doesn't have it.
      '/me': { teams: [{ id: 't1', name: 'Team', slug: 'team', role: 'owner' }, { id: 't2', name: 'Data', slug: 'data', role: 'member' }] },
      '/teams/t1/projects': { projects: [{ id: 'a', name: 'app', repository: { full_name: 'team/app' }, delete_after: null }, { id: 'b', name: 'old', repository: null, delete_after: '2026-12-30T00:00:00Z' }] },
      '/teams/t2/projects': { projects: [{ id: 'c', name: 'stock', repository: null, delete_after: null }] },
    }
    const iii = {
      call: async (id: string, p: { path: string }) => {
        if (id === 'iii-cloud::status') return { connection: { status: 'connected', teams: [{ id: 't1', name: 'Team', slug: 'team' }] } }
        asked.push([id, p])
        return { status: 200, body: answers[p.path] }
      },
    }
    await expect(fetchCloudChoices(iii as never)).resolves.toEqual([
      { id: 'a', name: 'app', team: { id: 't1', name: 'Team', slug: 'team' }, repository: 'team/app' },
      { id: 'c', name: 'stock', team: { id: 't2', name: 'Data', slug: 'data' }, repository: null },
    ])
    expect(asked[1]).toEqual(['iii-cloud::api', { method: 'GET', path: '/teams/t1/projects' }])
  })

  it('fails in words when iii cloud refuses, or nobody is signed in', async () => {
    const answers = (status: string, code: number) => ({ call: async (id: string) => (id === 'iii-cloud::status' ? { connection: { status, teams: [{ id: 't1', name: 'T', slug: 't' }] } } : { status: code, body: {} }) }) as never
    await expect(fetchCloudChoices(answers('signed_out', 200))).rejects.toThrow('Sign in to iii cloud')
    await expect(fetchCloudChoices(answers('connected', 503))).rejects.toThrow("iii cloud didn't answer")
  })
})
