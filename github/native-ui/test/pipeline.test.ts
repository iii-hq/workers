/** The checks when a pull request opens, and why there are none. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, checksOf, drafts, itemOf, type Json, NOW, pressed, read, SECOND, shown, WIDE, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(repo: string, number: number, w: World = drafts(), options: Json = {}) {
  host = await app(w, options)
  await host.mount('item', { repo, number })
  await host.settle()
}
const lines = (tag: string) => {
  const [steps] = host.findAll({ type: 'Steps' }).filter((s) => host.findAll(tag).length && s)
  return (steps?.props?.items as Json[]).map((s) => [s.title, s.end, s.state])
}
const says = () => read(host, 'no-checks').slice(0, 2)

describe('the pipeline', () => {
  it('is over the description: how many passed, and a line for each workflow', async () => {
    await open('acme/shop', 491)
    expect(read(host, 'pipeline').slice(0, 2)).toEqual(['Pipeline', '16 of 18 passed, 2 running'])
    expect(lines('pipeline')).toEqual([
      ['End to end', '2 running, 4:10', 'active'],
      ['Unit', '8 passed', 'done'],
      ['Lint and types', '5 passed', 'done'],
    ])
    const all = read(host, 'pull')
    expect(all.indexOf('Pipeline')).toBeLessThan(all.length - 1)
    await host.select(host.findAll({ type: 'Steps' })[0].id, 0)
    await host.settle()
    expect(host.prop('tab-checks', 'selected')).toBe(true)
  })

  it('has the workflow that failed first', async () => {
    await open('acme/shop', 482)
    expect(read(host, 'pipeline')[1]).toBe('4 of 5 passed, 1 failed')
    expect(lines('pipeline')).toEqual([['CI', '1 of 5 failed', 'failed']])
  })
})

describe('no checks', () => {
  it('while it conflicts: that GitHub starts none, an agent for it, and the last ones as old', async () => {
    await open('acme/mailer', 99)
    expect(read(host, 'pipeline')[1]).toMatch(/^newest commit, [0-9a-f]{7}$/)
    expect(says()).toEqual([
      'No checks on this commit',
      'It conflicts with main, and GitHub starts no workflow of a pull request until that is solved.',
    ])
    expect(read(host, 'last-run')[0]).toBe('Last one that ran, 1 commit before')
    expect(lines('last-run')).toEqual([
      ['Unit', '6 passed', 'done'],
      ['Lint', '3 passed', 'done'],
    ])
    await pressed(host, 'conflicts-to-agent')
    const { text } = host.chats[0] as { text: string }
    expect(text).toMatch(/^Solve the conflicts of the pull request acme\/mailer#99 with the branch it goes into and \n/)
    expect(text).toContain('> Branch: ana/99, into main')
    await pressed(host, 'tab-checks')
    expect(says()[0]).toBe('No checks on this commit')
  })

  const without = (change: (item: Json) => void) => {
    const w = drafts()
    const item = itemOf(w, 214, 'acme/billing')
    item.pull.checks = []
    Object.assign(item.card.pr.checks, { total: 0, passed: 0 })
    item.card.created_at = new Date(NOW - 86_400 * SECOND).toISOString()
    item.read_at = new Date(NOW).toISOString()
    item.talk = []
    change(item)
    return w
  }
  const commit = (seconds: number) => ({
    kind: 'commits',
    at: new Date(NOW - seconds * SECOND).toISOString(),
    who: { login: 'ana', name: 'Ana', bot: false },
    commits: [{ sha: '9f2c1ab', headline: 'Net, not gross' }],
  })

  it('without conflicts it says no reason that is not known', async () => {
    await open(
      'acme/billing',
      214,
      without(() => {}),
    )
    expect(read(host, 'no-checks')).toEqual(['No checks', 'Nothing runs on this pull request.'])
    expect(shown(host, 'conflicts-to-agent')).toBe(false)
  })

  it('moments after a push nothing started yet', async () => {
    await open(
      'acme/billing',
      214,
      without((i) => i.talk.push(commit(50))),
    )
    expect(says()).toEqual(['No checks yet', 'The newest commit is from moments ago: nothing started yet.'])
    host.dispose()
    await open(
      'acme/billing',
      214,
      without((i) => i.talk.push(commit(500))),
    )
    expect(says()[0]).toBe('No checks')
  })

  it('where some ran before it does not say that nothing runs', async () => {
    const last = {
      commit: { sha: '4be0d17', headline: 'Net' },
      at: new Date(NOW - 3600 * SECOND).toISOString(),
      behind: 3,
      checks: checksOf([['CI', 'failed', 1]]),
    }
    await open(
      'acme/billing',
      214,
      without((i) => Object.assign(i.pull, { last_run: last })),
    )
    expect(says()).toEqual(['No checks on this commit', 'Nothing ran on it.'])
    expect(read(host, 'last-run')[0]).toBe('Last one that ran, 3 commits before')
  })

  it('what GitHub kept back may be some', async () => {
    await open(
      'acme/billing',
      214,
      without((i) => (i.problems = [{ code: 'saml', message: 'SSO.' }])),
    )
    expect(says()[1]).toBe('GitHub kept something of this pull request back, so there may be some.')
  })

  it('says the same beside the text of a wide page', async () => {
    host = await app(drafts(), WIDE)
    await host.mount('root')
    await host.settle()
    await host.itemPress('desk-list', 'acme/mailer#99')
    await host.settle()
    expect(read(host, 'side')).toEqual(
      expect.arrayContaining(['No checks on this commit', 'Give the conflicts to an agent']),
    )
  })
})
