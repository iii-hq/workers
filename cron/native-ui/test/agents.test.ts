/** A schedule that runs an agent runs as a profile or a model, which the worker wants for a chat of its own. */
import { readFileSync } from 'node:fs'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { AGENTS, app, called, cron, read } from './fake'

let host: TestHost
afterEach(() => host?.dispose())

async function page(params: object, agents: object = AGENTS) {
  host = await app(cron({ agents: agents as never }))
  await host.mount('new', params as never)
  await host.tick(250)
  return host
}

describe('waking an agent', () => {
  it('runs as what was used last, or as the one picked', async () => {
    await page({ line: 'weekdays at 9, summarise open PRs' }, { ...AGENTS, last: { model: 'm-1' } })
    expect(host.prop('does', 'selected') ?? 0).toBe(0)
    expect(host.prop('as:model:m-1', 'selected')).toBe(true)
    await host.press('as:profile:ops')
    await host.press('save')
    expect(called(host, 'cron::schedules::create')[0].target).toEqual({
      agent: { prompt: 'Summarise open PRs', profile: 'ops' },
    })
  })

  it('is not the first choice when no agent can run, and the page says why', async () => {
    for (const [agents, said] of [
      [
        { profiles: [], models: [], harness: true },
        'No agent profile here names a model, and no model can call functions: add one to run an agent',
      ],
      [{ ...AGENTS, harness: false }, 'This engine has no harness to run an agent with'],
    ] as const) {
      await page({}, agents)
      expect(host.prop('does', 'selected')).toBe(1)
      expect(read(host, 'no-agent')).toEqual([said])
      await host.select('does', 0)
      await host.type('prompt', 'Summarise open PRs')
      await host.tick(250)
      expect(read(host, 'missing')).toEqual([said])
      expect(host.prop('save', 'enabled')).toBe(false)
      host.dispose()
    }
  })
})

describe('a schedule whose agent runs in another harness', () => {
  it('leaves the check input with the worker even when the app sends a new target', async () => {
    for (const field of ['name', 'prompt']) {
      const only_if = JSON.parse('{"function_id":"acme::pending","input":{"id":9007199254740993}}')
      const target = { agent: { harness: 'claude-code', only_if } }
      host = await app(cron({ over: { digest: { target } } }))
      await host.mount('new', { id: 'digest' } as never)
      await host.tick(250)
      await host.type(field, 'New')
      await host.press('save')
      const [update] = called(host, 'cron::schedules::update')
      if (field === 'name') {
        expect(update.name).toBe('New')
        expect(update).not.toHaveProperty('target')
      } else {
        expect(update.target).toEqual({ agent: { prompt: 'New', harness: 'claude-code' } })
      }
      host.dispose()
    }
  })

  it('stays there when the app changes what it should do', async () => {
    for (const as of [
      { harness: 'claude-code' },
      { harness: 'claude-code', model: 'm-9' },
      { harness: 'claude-code', each_run: 'new_chat', quiet: true },
      { harness: 'claude-code', each_run: 'fresh_session' },
    ]) {
      const target = { agent: { ...as, session_id: null } }
      host = await app(cron({ over: { digest: { target } } }))
      await host.mount('new', { id: 'digest' } as never)
      await host.tick(250)
      expect(host.findAll('runs-as')).toEqual([])
      expect(host.prop('prompt', 'hint')).toBe(
        as.each_run === 'fresh_session'
          ? 'In the same chat, with a fresh session each run.'
          : as.each_run === 'new_chat'
            ? 'In a new chat for each run.'
            : 'In a chat of its own, that each run goes on with.',
      )
      await host.type('prompt', 'Summarise open and stale PRs')
      await host.press('save')
      expect(called(host, 'cron::schedules::update')[0].target).toEqual({
        agent: { prompt: 'Summarise open and stale PRs', ...as },
      })
      host.dispose()
    }
  })
})

/**
 * What the app sends is what the worker takes: these requests are checked
 * here against the app, and by cron's tests/app_requests.rs against the
 * worker's own parser and checks.
 */
describe('the requests of the app', () => {
  const golden = JSON.parse(readFileSync(new URL('../../tests/fixtures/app-requests.json', import.meta.url), 'utf8'))
  const strip = (r: Record<string, unknown>) => {
    const { id: _, viewer_timezone: __, ...rest } = r
    return rest
  }

  it('are the ones the worker is checked with', async () => {
    const sent: Record<string, unknown> = {}
    await page({ line: 'weekdays at 9, summarise open PRs' })
    await host.press('save')
    sent.create_agent = strip(called(host, 'cron::schedules::create')[0])
    host.dispose()
    await page({ line: 'every 20 minutes, billing::run' })
    await host.press('save')
    sent.create_function = strip(called(host, 'cron::schedules::create')[0])
    host.dispose()
    await page({ id: 'digest' })
    await host.type('prompt', 'Summarise open and stale PRs')
    await host.press('save')
    sent.update_agent = strip(called(host, 'cron::schedules::update')[0])
    expect(sent).toEqual(golden)
  })
})
