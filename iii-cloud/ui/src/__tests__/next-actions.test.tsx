// Env7, Env8 and Env9 of the canvas: a deploy that failed (its three ways on, the commits not live yet), retrying it
// from the page, and opening the pull request that promotes dev; plus the two small changes beside them.
import { describe, expect, it } from 'vitest'
import { authorOf, between, compareUrl } from '../commits'
import { nextAction } from '../EnvOverview'
import { apiPath, ENV } from '../fixtures/base'
import { found } from '../fixtures/check'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { plain } from '../loglines'
import type { CloudCommit, CloudDeployment, Deploy, DeploymentList } from '../types'
import { board, btn, byText, click, cloudAnswers, ctx, el, flush, mount, type, usePage, where } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const card = () => el.querySelector('section[aria-label=Next]')?.textContent ?? ''
const path = where
const dialog = () => el.querySelector('[role=dialog]')
const inDialog = (t: string) => [...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === t)
const writes = (h: { calls: { id: string }[] }) => h.calls.filter((c) => c.id === 'iii-cloud::api::write')
const commitsOf = (id: 'env-failed' | 'env-promote') =>
  (boards[id].cloud?.[apiPath('/commits', DEV.id)] as { commits: CloudCommit[] }).commits

describe('commits', () => {
  const list = [{ sha: 'cccccccc' }, { sha: 'bbbbbbbb' }, { sha: 'aaaaaaaa' }] as CloudCommit[]
  it('between: from the top down to, not including, the bottom; null when the list does not reach one', () => {
    expect(between(list, 'cccccccc', 'aaaaaaaa')).toEqual(list.slice(0, 2))
    expect(between(list, 'cccccccc', 'cccccccc')).toEqual([])
    expect(between(list, 'cccccccc', 'ffffffff')).toBeNull()
    expect(between(list, 'ffffffff', 'aaaaaaaa')).toBeNull()
    expect(between(list, 'aaaaaaaa', 'cccccccc')).toBeNull()
  })
  it('the author is "You" for the person, a name as given, and never an address', () => {
    const s = boards['env-failed'].status
    const by = (author: string | null) => authorOf({ author } as CloudCommit, s)
    expect(by('Ada Example')).toBe('You')
    expect(by('ada example')).toBe('You')
    expect(by('Dana')).toBe('Dana')
    expect(by('dana@example.com')).toBe('a teammate')
    expect(by(null)).toBe('')
  })
  it('compares two commits in GitHub', () => {
    expect(compareUrl(boards['env-failed'].status, 'a'.repeat(40), 'b'.repeat(40))).toBe(
      'https://github.com/iii-hq/registry/compare/aaaaaaa...bbbbbbb',
    )
  })
})

describe('Env7: #20 failed at Build while dev still serves #17', () => {
  it('names the failure, the cause, and offers the agent first, Retry and the logs after it', async () => {
    await board('env-failed')
    await settle()
    expect(card()).toContain('#20 failed at Build; dev still serves #17')
    expect(card()).toContain('iii cloud stopped it after 10 min: pulling the base image rust:1.91 timed out.')
    expect(card()).toContain('took 1 to 3 min in all.')
    const buttons = [...el.querySelectorAll('.iii-cloud-next-actions button')].map((b) => b.textContent)
    expect(buttons).toEqual(['Fix with your agent', "Read #20's logs", 'Retry #20'])
    expect(btn('Fix with your agent')?.getAttribute('data-variant')).toBe('primary')
    expect(btn('Retry #20')?.getAttribute('data-variant')).toBe('ghost')
    // The list is not Retry's: no row of Deployments offers it.
    expect([...el.querySelectorAll('li.iii-cloud-dep button')].map((b) => b.textContent).join()).not.toContain('Retry')
  })

  it('a check of another commit after the failure adds "Open the check", which goes to it', async () => {
    const b = boards['env-failed'].status
    const failed = b.deploys.find((d) => d.id === 'dep-20')!
    const after = new Date(Date.parse(failed.created_at) + 60_000).toISOString()
    const st = {
      ...b,
      check: { ...found, environment_id: failed.environment_id, commit: 'f'.repeat(40), checked_at: after },
    }
    await mount(st, ctx({ at: 'env', env: failed.environment_id }), cloudAnswers(boards['env-failed'].cloud ?? {}))
    await settle()
    expect(btn('Open the check')).not.toBeNull()
    await click(btn('Open the check'))
    expect(path()).toContain('Check')
  })

  it('lists the commits not live yet: five lines, how many more since when, and the comparison', async () => {
    await board('env-failed')
    await settle()
    const box = el.querySelector('[aria-label=Commits]')?.textContent ?? ''
    expect(box).toContain('In #20, not live on dev yet: 7 commits since #17')
    expect(el.querySelectorAll('.iii-cloud-commit')).toHaveLength(5)
    expect(box).toContain('2be71d0Pin storage to the rust SDK 0.1.14You · 28 Nov')
    expect(box).toContain('2 more, since 27 Nov')
    expect(el.querySelector('.iii-cloud-commits a')?.getAttribute('href')).toBe(
      'https://github.com/iii-hq/registry/compare/98a3223...2be71d0',
    )
    expect(box).not.toMatch(/@/)
  })

  it('a list that does not reach the served commit: no count, no lines, the comparison only', async () => {
    const b = boards['env-failed']
    await board(
      'env-failed',
      {},
      cloudAnswers({ ...b.cloud, [apiPath('/commits', DEV.id)]: { commits: commitsOf('env-failed').slice(0, 7) } }),
    )
    await settle()
    expect(el.querySelector('[aria-label=Commits]')?.textContent).toBe(
      'In #20, not live on dev yet' + 'Compare in GitHub (opens in a new tab)',
    )
    expect(el.querySelectorAll('.iii-cloud-commit')).toHaveLength(0)
  })

  it('Ask your agent hands the failure over, then goes to the Deploy place', async () => {
    const h = await board('env-failed')
    await settle()
    await click(btn('Fix with your agent'))
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-20',
    })
    expect(path()).toContain('#20')
  })

  it('Read #20’s logs opens Logs, filtered by the deployment', async () => {
    const h = await board('env-failed')
    await settle()
    await click(btn("Read #20's logs"))
    await settle()
    expect(path()).toContain('Logs')
    expect(
      h.calls.some((c) => (c.payload?.query as { deployment_id?: string } | undefined)?.deployment_id === 'dep-20'),
    ).toBe(true)
  })

  it('the Workers panel sends a new size or a restart to the console: a link, never a button', async () => {
    await board('env-failed')
    await settle()
    const link = byText('a', 'Adjust size in iii cloud')
    expect(link?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/dev')
    expect(btn('Restart')).toBeNull()
  })
})

describe('Env8: retry #20', () => {
  const open = async (answers = {}) => {
    const h = await board('env-failed', {}, answers)
    await settle()
    await click(btn('Retry #20'))
    await settle()
    return h
  }

  it('says what runs again and what is not in it, and writes nothing by looking', async () => {
    const h = await open()
    expect(boards['env-retry'].dialog).toBe(true)
    const d = dialog()?.textContent ?? ''
    expect(d).toContain('Retry #20 on dev?')
    expect(d).toContain(
      'iii cloud deploys the same commit again as a new deployment. dev keeps serving #17 until it is live.',
    )
    expect(d).toContain('Failed#202be71d0Pin storage to the rust SDK 0.1.14stopped at Build after 10 min')
    expect(d).toContain('Runs again asa new deployment2be71d0')
    expect(d).toContain('builds from the start')
    expect(d).toContain('10 min 4 s')
    expect(d).toContain('1–3 min')
    for (const t of [
      'The same as #20',
      'Commit 2be71d0',
      'Compose file api/worker-compose.yaml',
      'Config version 6',
      'Secrets & variables, as they are now',
    ])
      expect(d).toContain(t)
    for (const t of ['Not in it', 'Commits pushed after 2be71d0', 'The 4 uncommitted changes in your folder'])
      expect(d).toContain(t)
    expect(d).toContain(
      'A retry runs the code again as it is. If #20 failed because of the code, it fails the same way: fix it with your agent instead.',
    )
    expect(d).toContain("Only you can confirm this. Your agent can't.")
    expect(writes(h)).toEqual([])
    await click(inDialog('Cancel'))
    expect(dialog()).toBeNull()
    expect(writes(h)).toEqual([])
  })

  it('confirming writes the retry as the person, then follows the deployment it answers with', async () => {
    const h = await open({ 'iii-cloud::api::write': () => ({ status: 201, body: { id: 'dep-21', number: 21 } }) })
    await click(inDialog('Retry as a new deployment'))
    await settle()
    const w = writes(h)
    expect(w).toHaveLength(1)
    expect(w[0]).toMatchObject({ payload: { method: 'POST', path: apiPath('/deployments/dep-20/retry', DEV.id) } })
    expect(h.calls.find((c) => c.id === 'iii-cloud::watch')?.payload).toEqual({ deployment_id: 'dep-21' })
    expect(dialog()).toBeNull()
    expect(path()).toContain('Check')
  })

  it('a refusal stays in the dialog and goes nowhere', async () => {
    await open({
      'iii-cloud::api::write': () => ({
        status: 403,
        body: { code: 'FORBIDDEN', message: 'Your role cannot deploy.' },
      }),
    })
    await click(inDialog('Retry as a new deployment'))
    await settle()
    expect(dialog()?.textContent).toContain('Your role cannot deploy.')
    expect(path()).not.toContain('Deploy')
  })
})

describe('Env8: a retry written twice is one write, and production types its name', () => {
  const key = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
    h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload?.idempotency_key)

  it('clicking Retry again after a timeout sends the same idempotency key', async () => {
    let n = 0
    const h = await board(
      'env-failed',
      {},
      {
        'iii-cloud::api::write': () => {
          if (++n === 1) throw Object.assign(new Error('timed out'), { code: 'TIMEOUT' })
          return { status: 201, body: { id: 'dep-21', number: 21 } }
        },
      },
    )
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    const keys = key(h)
    expect(keys).toHaveLength(2)
    expect(keys[0]).toBeTruthy()
    expect(keys[1]).toBe(keys[0])
  })

  it('closing the dialog after a timeout and opening it again keeps the idempotency key', async () => {
    let n = 0
    const h = await board(
      'env-failed',
      {},
      {
        'iii-cloud::api::write': () => {
          if (++n === 1) throw Object.assign(new Error('timed out'), { code: 'TIMEOUT' })
          return { status: 201, body: { id: 'dep-21', number: 21 } }
        },
      },
    )
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    await click(inDialog('Cancel'))
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    const keys = key(h)
    expect(keys).toHaveLength(2)
    expect(keys[1]).toBe(keys[0])
  })

  it('a 500 or 504 keeps the key: the write may have happened', async () => {
    let n = 0
    const h = await board(
      'env-failed',
      {},
      {
        'iii-cloud::api::write': () =>
          ++n === 1 ? { status: 504, body: {} } : { status: 201, body: { id: 'dep-21', number: 21 } },
      },
    )
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    await click(inDialog('Cancel'))
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    const keys = key(h)
    expect(keys).toHaveLength(2)
    expect(keys[1]).toBe(keys[0])
  })

  it('after a 4xx refusal a second click in the same dialog is a new write', async () => {
    const h = await board(
      'env-failed',
      {},
      {
        'iii-cloud::api::write': () => ({
          status: 403,
          body: { code: 'FORBIDDEN', message: 'Your role cannot deploy.' },
        }),
      },
    )
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    await settle()
    const keys = key(h)
    expect(keys).toHaveLength(2)
    expect(keys[1]).not.toBe(keys[0])
  })

  it('on production a retry asks for the environment name first', async () => {
    const b = boards['env-failed']
    const p = b.status.project as NonNullable<typeof b.status.project>
    const status = {
      ...b.status,
      project: { ...p, environments: p.environments.map((e) => (e.id === DEV.id ? { ...e, production: true } : e)) },
    }
    const h = await mount(status, ctx(b.context), {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::api::write': () => ({ status: 201, body: { id: 'dep-21', number: 21 } }),
    })
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inDialog('Retry as a new deployment'))
    expect(writes(h)).toEqual([])
    const ask = [...el.querySelectorAll('[role=dialog]')].at(-1)
    await type(ask?.querySelector('input') ?? null, 'dev')
    await click([...(ask?.querySelectorAll('button') ?? [])].find((x) => x.textContent === 'Retry as a new deployment'))
    await settle()
    expect(writes(h)).toHaveLength(1)
  })
})

describe('Env9: production takes what dev has run', () => {
  it('names the commits and the button cites dev’s deploy', async () => {
    await board('env-promote')
    await settle()
    expect(card()).toContain("dev has 7 commits production doesn't")
    expect(card()).toContain(
      'dev serves #21 (2be71d0) and has run it for 16 h: no restarts, no errors. production serves #22 (e3d145b, main).',
    )
    expect(btn("Open a pull request with dev's #21")).toBeTruthy()
    expect(card()).toContain('From iii-cloud/ready-production into main, with your GitHub CLI login.')
    expect(card()).toContain('Merging it and the deploy stay yours.')
    expect(el.querySelector('[aria-label=Commits]')?.textContent).toContain('On dev, not on production: 7 commits')
    expect(el.querySelectorAll('.iii-cloud-commit')).toHaveLength(5)
    expect(el.querySelector('.iii-cloud-commits a')?.getAttribute('href')).toBe(
      'https://github.com/iii-hq/registry/compare/e3d145b...2be71d0',
    )
  })

  it("leaves out the person's commits that dev's branch lacks, not all that main lacks (D-213)", async () => {
    const b = boards['env-promote']
    const [first, second, third] = commitsOf('env-promote').map((c) => ({ sha: c.sha, message: 'It goes' }))
    const mine = { sha: 'e'.repeat(40), message: 'Explain the swaps' }
    const at = async (unsent: (typeof mine)[]) => {
      const checkout = { ...b.status.project!.checkout, unsent }
      const status = { ...b.status, project: { ...b.status.project!, checkout } }
      await mount(status, ctx(b.context), cloudAnswers({ ...b.cloud }))
      await settle()
    }
    await at([mine, first, second, third])
    expect(card()).toContain('Leaves out your commit Explain the swaps, not on GitHub yet.')
    expect(card()).not.toContain('It goes')
    // What stays behind is never cut: its names are at the end of the sentence.
    expect(el.querySelector('.iii-cloud-next-text p')?.className).not.toContain('clamp')
    await at([first, second, third])
    expect(card()).toContain("dev has 7 commits production doesn't")
    expect(card()).not.toContain('Leaves out')
  })

  it('opens the pull request through the worker’s promote, and offers the link to it', async () => {
    const url = 'https://github.com/iii-hq/registry/pull/42'
    const h = await board(
      'env-promote',
      {},
      { 'iii-cloud::promote': { number: 42, url, title: 'T', head: 'h', base: 'main', created: true } },
    )
    await settle()
    await click(btn("Open a pull request with dev's #21"))
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::promote')?.payload).toEqual({
      from_environment_id: DEV.id,
      to_environment_id: ENV.id,
    })
    expect(byText('a', 'Open pull request #42')?.getAttribute('href')).toBe(url)
    expect(card()).toContain('Opened from iii-cloud/ready-production into main.')
    expect(writes(h)).toEqual([])
  })

  it('says so when one was already open', async () => {
    await board(
      'env-promote',
      {},
      {
        'iii-cloud::promote': {
          number: 7,
          url: 'https://github.com/iii-hq/registry/pull/7',
          title: 'T',
          head: 'h',
          base: 'main',
          created: false,
        },
      },
    )
    await settle()
    await click(btn("Open a pull request with dev's #21"))
    await settle()
    expect(card()).toContain('Already open, from iii-cloud/ready-production into main.')
  })

  it('a refusal of gh shows on the card', async () => {
    await board('env-promote', {}, { 'iii-cloud::promote': new Error('gh pr create: not logged in') })
    await settle()
    await click(btn("Open a pull request with dev's #21"))
    await settle()
    expect(btn("Open a pull request with dev's #21")).toBeTruthy()
    expect(el.textContent).toMatch(/gh|GitHub|went wrong|failed/i)
  })

  it('is the production card’s state only', () => {
    const b = boards['env-promote']
    const promote = {
      from: { id: DEV.id, name: 'dev', branch: 'x' },
      to: { id: ENV.id, name: 'production', branch: 'main' },
      serving: { number: 21, sha: 'a'.repeat(40), since: new Date().toISOString() },
      target: { number: 22, sha: 'b'.repeat(40) },
      commits: commitsOf('env-promote').slice(0, 2),
      leaves: [],
      restarts: null,
      errors: null,
    }
    const live = { id: 'dep-p22', sha: 'b'.repeat(40) }
    expect(nextAction(b.status, ENV.id, { live, promote }).state).toBe('promote')
    expect(nextAction(b.status, ENV.id, { live, promote }).detail).not.toContain('no restarts')
    expect(nextAction(b.status, ENV.id, { live, promote }).detail).not.toContain('Leaves out')
    expect(nextAction(b.status, ENV.id, { live, promote: null }).state).not.toBe('promote')
    expect(nextAction(boards['env-failed'].status, DEV.id, { promote }).state).not.toBe('promote')
  })

  it('production with nothing live yet: what dev has over the head of its branch', async () => {
    const b = boards['env-promote']
    const cloud = {
      ...b.cloud,
      [apiPath('/deployments', ENV.id)]: { deployments: [], next_cursor: null },
      [apiPath('/commits', ENV.id)]: { commits: commitsOf('env-promote').slice(7) },
    }
    await mount({ ...b.status, deploys: [] }, ctx(b.context), cloudAnswers(cloud))
    await settle()
    expect(card()).toContain("dev has 7 commits production doesn't")
    expect(card()).toContain('Nothing is live on production; main is at e3d145b.')
    expect(btn("Open a pull request with dev's #21")).toBeTruthy()
  })

  it('while its merge deploys, the card says which pull request it is and what it takes, not an unchecked push (D-225)', async () => {
    const b = boards['env-promote']
    const during = async (message: string) => {
      const running: Deploy = {
        ...(b.status.deploys.find((d) => d.id === 'dep-p22') as Deploy),
        ...{ id: 'dep-p23', number: 23, type: 'push', status: 'in_progress', outcome: 'running', finished_at: null },
        ...{ pr: null, check_id: null, approved_by_worker: false, checked_ready: false },
        commit: { sha: 'f'.repeat(40), message },
      }
      const list = b.cloud?.[apiPath('/deployments', ENV.id)] as DeploymentList
      const going = {
        ...list.deployments[0],
        id: 'dep-p23',
        number: 23,
        type: 'push',
        current: false,
        finished_at: null,
      }
      const feed = { ...list, deployments: [going, ...list.deployments] }
      const status = { ...b.status, deploys: [running, ...b.status.deploys] }
      await mount(status, ctx(b.context), cloudAnswers({ ...b.cloud, [apiPath('/deployments', ENV.id)]: feed }))
      await settle()
      return card()
    }
    const says = 'You merged pull request #42, which takes dev to production'
    expect(await during('Promote dev to production: 7 commits (#42)')).toContain(says)
    expect(card()).toContain("as deployment #23. production serves #22 until it's live.")
    expect(card()).not.toContain('without a check')
    expect(await during('Merge pull request #42 from ada/fix\n\nPromote dev to production up to 2be71d0')).toContain(
      says,
    )
    // Opened by hand, with a title of its own: its branch says it.
    expect(await during('Merge pull request #42 from ada/iii-cloud/ready-production\n\nEverything')).toContain(says)
    const push = "You pushed to production's branch, and it's deploying without a check"
    expect(await during('Merge pull request #42 from ada/fix\n\nFix the total')).toContain(push)
    expect(await during('Promote dev to production')).toContain(push)
    expect(await during('Promote dev to production-eu: 7 commits (#42)')).toContain(push)
  })

  it('once it is live nothing offers it again, also before iii cloud’s list is read again (D-225)', async () => {
    const b = boards['env-promote']
    const live: Deploy = {
      ...(b.status.deploys.find((d) => d.id === 'dep-p22') as Deploy),
      ...{ id: 'dep-p23', number: 23, type: 'push', status: 'ready', outcome: 'ready' },
      commit: { sha: 'f'.repeat(40), message: 'Promote dev to production: 7 commits (#42)' },
    }
    const status = { ...b.status, deploys: [live, ...b.status.deploys] }
    const list = b.cloud?.[apiPath('/deployments', ENV.id)] as DeploymentList
    const shown = async (row: Partial<CloudDeployment> | null) => {
      const rows = row ? [{ ...list.deployments[0], id: 'dep-p23', number: 23, current: false, ...row }] : []
      const feed = { ...list, deployments: [...rows, ...list.deployments] }
      await mount(status, ctx(b.context), cloudAnswers({ ...b.cloud, [apiPath('/deployments', ENV.id)]: feed }))
      await settle()
      return card()
    }
    // The list as it was before the merge, and as it was while it deployed.
    for (const row of [null, { status: 'in_progress', finished_at: null } as const]) {
      expect(await shown(row)).toContain('Nothing new to deploy to production')
      expect(card()).toContain('production serves fffffff')
      expect(btn("Open a pull request with dev's #21")).toBeNull()
    }
    // The list has its end, and says that another one serves: a rollback. It wins.
    expect(await shown({ status: 'ready' })).toContain("dev has 7 commits production doesn't")
  })

  it('without the commits between them, there is no promote card', async () => {
    const b = boards['env-promote']
    await board(
      'env-promote',
      {},
      cloudAnswers({ ...b.cloud, [apiPath('/commits', DEV.id)]: { commits: commitsOf('env-promote').slice(7) } }),
    )
    await settle()
    expect(card()).not.toContain("doesn't")
    expect(btn("Open a pull request with dev's #21")).toBeNull()
  })

  it('only production is offered a promotion: dev’s page has none', async () => {
    await board('env-promote', ctx({ at: 'env', env: DEV.id }))
    await settle()
    expect(el.querySelector('section[aria-label=Next] [data-state=promote]')).toBeNull()
    expect(btn("Open a pull request with dev's #21")).toBeNull()
  })
})

describe('Logs and the deploy that follows', () => {
  it('a row from the http worker shows only the message', () => {
    expect(plain('[07:56:43.513 PM] [INFO] iii_http::handler [CALLED] Endpoint GET /health 200 (2ms)')).toBe(
      '[CALLED] Endpoint GET /health 200 (2ms)',
    )
  })
  it('the screen that follows a deploy reads the logs', async () => {
    await board('deploy-follow-running')
    await settle()
    await click(btn('Open in Logs'))
    expect(path()).toContain('Logs')
  })
})
