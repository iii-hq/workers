/** A version that waits for values: each is given here, stays nowhere, and then the version is sent again. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, paths, provided, read, tagged, type Worker, worker } from './fake'
import { giveInside } from './inside'
import { deployment, type Json, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(w: Worker = worker(world()), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('root')
  await host.tick(200)
  return w
}
const VALUE = 'whsec_0f9d-made-up'
const NAME = 'CHAT_WEBHOOK_SECRET'
const field = `value:${NAME}`
const plans = () => paths(host).filter((p) => p.endsWith('/plan')).length
const said = () => host.toasts.map((t) => t.text)
const there = (tag: string) => tagged(host, tag).length > 0
async function give(value = VALUE) {
  await host.type(field, value)
  await host.press(`give:${NAME}`)
  await host.tick(200)
}
/** The value left in one call; every other thing the app said to the host. */
function elsewhere(value = VALUE): string[] {
  const out: string[] = []
  for (const r of host.requests) {
    if (r.method === 'call' && r.args.fn === 'iii-cloud::secret::provide') continue
    if (JSON.stringify(r).includes(value)) out.push(`request ${r.method}`)
  }
  for (const [what, all] of Object.entries({
    toasts: host.toasts,
    logs: host.logs,
    errors: host.errors,
    menus: host.menus,
    dialogs: host.dialogs,
    clipboard: host.clipboard,
    chats: host.chats,
    storage: [...host.storage.values()],
    screen: host.tree(),
    pages: host.deck,
  }))
    if (JSON.stringify(all).includes(value)) out.push(what)
  return out
}

/** Waits for two values. */
function two(w: Worker): Worker {
  const [held] = w.cloud.deployments['supp-prod']
  const [issue] = held.plan_issues as Json[]
  held.plan_issues = [
    issue,
    issue,
    { ...issue, location: { file: 'worker-compose.yaml', path: 'containers.inbox.environment.CHAT_TOKEN' } },
  ]
  return w
}

describe('giving a value', () => {
  it('goes to this environment by its id, once, and hides what is typed', async () => {
    const w = await open()
    expect(host.prop(field, 'keyboard')).toBe('password')
    expect(host.prop(`give:${NAME}`, 'enabled')).toBe(false)
    await give()
    expect(called(host, 'iii-cloud::secret::provide')).toEqual([
      { environment_id: 'supp-prod', name: NAME, value: VALUE },
    ])
    expect(said()).toEqual([`support production has ${NAME} now`])
    expect(there(field)).toBe(false)
    expect(read(host, `has:${NAME}`)).toEqual([`${NAME} has its value`])
    // Nothing is sent to production by giving a value.
    expect(w.cloud.writes).toEqual([])
  })

  it('keeps the value nowhere: not on the screen while it is sent, nor in what is said after', async () => {
    const w = worker(world())
    let answer: (v: unknown) => void = () => undefined
    w.more['iii-cloud::secret::provide'] = () => new Promise((done) => (answer = done))
    await open(w)
    await host.type(field, VALUE)
    await host.press(`give:${NAME}`)
    await host.tick(20)
    expect(host.prop(field, 'value') ?? '').toBe('')
    expect(host.prop(field, 'enabled')).toBe(false)
    expect(elsewhere()).toEqual([])
    answer(provided())
    await host.tick(200)
    expect(elsewhere()).toEqual([])
  })

  it('never repeats it, also when a refusal does', async () => {
    const w = await open()
    for (const refuse of [
      () => {
        throw new HostError('INVALID_REQUEST', `The value ${VALUE} has a space`)
      },
      () => provided({ state: 'failed', cloud: 'failed', error: { code: 'INVALID_REQUEST', message: `Not ${VALUE}` } }),
    ]) {
      w.more['iii-cloud::secret::provide'] = refuse
      await give()
      expect(said().pop()).toBe(`${NAME} didn’t get its value: iii cloud didn’t take it`)
      expect(elsewhere()).toEqual([])
    }
    // It can be given again: the field is there, and empty.
    expect(host.prop(field, 'value') ?? '').toBe('')
    expect(host.prop(field, 'enabled')).not.toBe(false)
  })

  it('says why it wasn’t taken, and that nobody answered', async () => {
    const w = await open()
    w.more['iii-cloud::secret::provide'] = () => {
      throw new HostError('FORBIDDEN', 'x')
    }
    await give()
    w.more['iii-cloud::secret::provide'] = () => {
      throw new HostError('timeout', 'x')
    }
    await give()
    expect(said()).toEqual([
      `${NAME} didn’t get its value: Your role in the team doesn’t allow it`,
      `No answer about ${NAME}’s value. It may have gone through.`,
    ])
  })

  it('has its field on the environment’s own page too, in every room', async () => {
    for (const env of [{}, FOLD, DESK]) {
      host = await app(worker(world()), { env })
      await host.mount('env', { id: 'supp-prod' })
      await host.tick(200)
      expect(read(host, 'waits')[0]).toBe(`#88 needs a value for ${NAME}. #87 serves until then.`)
      await give()
      expect(called(host, 'iii-cloud::secret::provide')).toHaveLength(1)
      expect(there('send:dep-supp-prod-88')).toBe(true)
      if (env !== DESK) host.dispose()
    }
  })

  it('says when only iii cloud has it', async () => {
    const w = await open()
    w.more['iii-cloud::secret::provide'] = () => provided({ local: 'no_folder', local_skipped: null })
    await give()
    expect(said()[0]).toContain('Only iii cloud: the project has no folder here')
  })

  it('has no field where the worker can’t take it, and says so', async () => {
    const w = worker(world(), { without: new Set(['iii-cloud::secret::provide']) })
    for (const env of [{}, FOLD, DESK]) {
      await open(w, { env })
      if (env === FOLD) await host.press('env:supp-prod')
      expect([there('value:'), there('give:')]).toEqual([false, false])
      expect(read(host).join(' ')).toContain('Its value can’t be given from here')
      if (env !== DESK) host.dispose()
    }
  })

  it('takes values only: a yes to anything else is given where all of it is said', async () => {
    const w = worker(world())
    const [held] = w.cloud.deployments['supp-prod']
    held.plan_issues = []
    await open(w)
    expect([there('value:'), there('send:')]).toEqual([false, false])
    await host.press('review:dep-supp-prod-88')
    expect(host.deck[host.deck.length - 1]).toMatchObject({
      name: 'deploy',
      params: { env: 'supp-prod', id: 'dep-supp-prod-88' },
    })
  })

  it('asks for its review once it has its values, and leads to it when that asks for a yes', async () => {
    const w = await open(giveInside(worker(world())))
    expect(plans()).toBe(0)
    await give()
    await host.tick(300)
    expect(plans()).toBeGreaterThan(0)
    expect([there('send:'), there('review:')]).toEqual([false, true])
    expect(w.cloud.writes).toEqual([])
  })
})

describe('sending it again', () => {
  const send = 'send:dep-supp-prod-88'
  it('comes once every value is there, and is held in production', async () => {
    const w = await open(two(worker(world())))
    expect(tagged(host, 'value:')).toEqual([NAME, 'CHAT_TOKEN'])
    await give()
    expect(there('send:')).toBe(false)
    await host.type('value:CHAT_TOKEN', 'another')
    await host.press('give:CHAT_TOKEN')
    await host.tick(200)
    await host.press(send)
    expect(said().pop()).toBe('Press and hold: this changes production')
    expect(w.cloud.writes).toEqual([])
    await hold(host, send)
    expect(w.cloud.writes).toMatchObject([
      { method: 'POST', path: '/teams/team-acme/environments/supp-prod/deployments', body: { commit: 'd07b9e4' } },
    ])
    await host.tick(500)
    expect(there('held:')).toBe(false)
    expect(read(host, 'going:dep-supp-prod-89')[0]).toBe('#89 is going live on support')
  })

  it('sends nothing when another version came meanwhile', async () => {
    const w = await open()
    await give()
    w.cloud.deployments['supp-prod'].unshift(
      deployment({ n: 90, env: 'supp-prod', asked: NOW, by: 'Leo', sha: 'fff', message: 'x', status: 'in_progress' }),
    )
    await hold(host, send)
    expect(w.cloud.writes).toEqual([])
    expect(said().pop()).toBe('#90 is newer than #88. Nothing was sent.')
  })

  it('sends nothing when it waits no more', async () => {
    const w = await open()
    await give()
    w.cloud.deployments['supp-prod'][0].status = 'canceled'
    await hold(host, send)
    expect(w.cloud.writes).toEqual([])
    expect(said().pop()).toBe('#88 doesn’t wait any more. Nothing was sent.')
  })
})
