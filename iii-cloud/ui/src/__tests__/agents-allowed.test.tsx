// "Agents can deploy here", in an environment's Settings: what it says, what it sends, and where it isn't.
import { describe, expect, it } from 'vitest'
import { base, ENV } from '../fixtures/base'
import { cloudData } from '../fixtures/cloud-data'
import { deployOrigin } from '../model'
import type { Deploy, Status } from '../types'
import { click, cloudAnswers, ctx, el, flush, mount, usePage } from './util'

usePage()

const dev = { ...ENV, name: 'dev', production: false }
const status = (agents_deploy: boolean, env: typeof ENV = dev): Status => ({
  ...base,
  agents_deploy,
  project: base.project && {
    ...base.project,
    environment: base.project.environment && { ...base.project.environment, ...env },
    environments: base.project.environments.map((e) => (e.id === env.id ? { ...e, ...env } : e)),
  },
})
const open = async (s: Status | (() => Status), allow: (p: unknown) => unknown = () => ({})) => {
  const h = await mount(s, ctx({ at: 'settings', env: ENV.id }), {
    ...cloudAnswers(cloudData()),
    'iii-cloud::agents::allow': allow,
  })
  for (let i = 0; i < 4; i++) await flush()
  return h
}
const panel = () => el.querySelector('[aria-label="Agents"]') as HTMLElement
const box = () => panel().querySelector('input') as HTMLInputElement
const sent = (h: Awaited<ReturnType<typeof open>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::agents::allow').map((c) => c.payload)

describe('Agents can deploy here', () => {
  it('is off until the person says so, and names the environment and what a deploy can create', async () => {
    let on = false
    const h = await open(
      () => status(on),
      () => {
        on = true
        return { environment_id: ENV.id, deploy: true }
      },
    )
    expect(box().checked).toBe(false)
    expect(panel().querySelector('label')?.htmlFor).toBe(box().id)
    expect(panel().textContent).toContain('Any agent on this machine can deploy a commit to dev')
    expect(panel().textContent).toContain('such as a database')
    await click(box())
    await flush()
    expect(sent(h)).toEqual([{ environment_id: ENV.id, deploy: true }])
    expect(box().checked).toBe(true)
  })

  it('is taken back the same way', async () => {
    const h = await open(status(true), () => ({ environment_id: ENV.id, deploy: false }))
    expect(box().checked).toBe(true)
    await click(box())
    await flush()
    expect(sent(h)).toEqual([{ environment_id: ENV.id, deploy: false }])
    expect(box().checked).toBe(false)
  })

  it('stays as it was when it is refused, and says why', async () => {
    await open(status(false), () => {
      throw Object.assign(new Error("iii cloud's environment can't be read now. Try again."), {
        code: 'CLOUD_UNREADABLE',
      })
    })
    await click(box())
    await flush()
    expect(box().checked).toBe(false)
    expect(box().disabled).toBe(false)
    expect(panel().textContent).toContain("can't be read now")
  })

  it('is not there in production', async () => {
    await open(status(false, ENV))
    expect(el.querySelector('[aria-label="Domains"]')).toBeTruthy()
    expect(panel()).toBeNull()
  })
})

describe('who deployed', () => {
  it('says an agent, whoever the credentials are of', () => {
    const d = { id: 'd1', type: 'push', check_id: 'c1', checked_ready: true } as Deploy
    const line = (by?: Deploy['by']) => deployOrigin({ ...base, deploys: [{ ...d, by }] }, { id: 'd1' }).line
    expect(line()).toBe('you, from this machine · checked')
    expect(line({ agent: null })).toBe('an agent, from this machine · checked')
    expect(line({ agent: 'h1' })).toBe('an agent, from this machine · checked')
  })
})
