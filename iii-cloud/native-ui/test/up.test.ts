/** The way up: what waits, where a person stops, what is missing there, and what the one press does. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  app,
  called,
  DESK,
  FOLD,
  greedy,
  hold,
  PHONE,
  paths,
  read,
  tagged,
  throughEvery,
  type Worker,
  worker,
} from './fake'
import { type Inside, inside, SECRET } from './inside'
import { giveUp, MARK, rising, WAIT } from './up'
import { type Json, status, TEAM } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs]).replaceAll('"$item"', '')
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
  expect(all).not.toMatch(/[$€£]|\b(plan|bill\w*|paid|tier|price|upgrade)\b/i)
})
const NAME = 'GIFT_CARD_SIGNING_KEY'
const WITH = (of: Inside) => {
  of.values['shop-prod'][NAME] = { type: 'secret', value: SECRET, at: 1, by: 'Ana' }
  return of
}
interface Opening {
  of?: Inside
  w?: Worker
  env?: Json
  from?: string
  to?: string
  edit?: (w: Worker) => void
  plan?: (env: string, sha: string) => Json
}
async function open({
  of = inside(),
  w = worker(rising()),
  env = {},
  from = 'shop-stg',
  to = 'shop-prod',
  edit,
  plan,
}: Opening = {}) {
  edit?.(w)
  giveUp(w, of, plan)
  host = await app(w, { env })
  await host.mount('up', { project: 'shop', from, to })
  await host.tick(600)
  // Its foot is under it, and not beside it.
  expect(greedy(host)).toEqual([])
  return w
}
const there = (tag: string) => host.findAll(tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const plans = () =>
  called(host, 'iii-cloud::api')
    .filter((p) => String(p.path).endsWith('/plan'))
    .map((p) => (p.query as Json).commit)
/** Both on one branch: no pull request between them. */
const oneLine = (w: Worker) => {
  w.cloud.projects[2].envs[1].branch = 'main'
}

describe('what waits', () => {
  it('is every commit staging runs and production’s branch lacks, the newest first', async () => {
    await open()
    expect(read(host, 'up-title')).toEqual(['5 commits wait in staging'])
    expect(tagged(host, 'up:')).toEqual(['e90b3f7', '41b0e9d', ...WAIT.map(([s]) => s)])
    expect(read(host, 'rest')).toEqual(expect.arrayContaining(['The rest is the same', 'but 1 only in production']))
    expect(read(host, 'only-there')).toContain('Retry warehouse-api with backoff. It didn’t pass through staging.')
  })

  it('says in each line what it brought, and asks for few of them to know', async () => {
    await open()
    expect(read(host, 'up:77ac215')).toEqual(expect.arrayContaining(['Gift cards, first cut', `needs ${NAME}`]))
    expect(read(host, 'up:d41c08a')).toContain('a new worker, gift-cards')
    expect(read(host, 'up:6b12ef9')).toContain('the file sets its health check')
    expect(read(host, 'up:2c90d1f')).toContain('Leo,')
    expect(new Set(plans()).size).toBe(plans().length)
    expect(plans().length).toBeLessThanOrEqual(5)
  })

  it('stops where a person presses, and what is above it stays', async () => {
    const w = await open()
    await host.press('stop:d41c08a')
    await host.tick(200)
    expect(read(host, 'up-title')).toEqual(['2 of 5 commits to production'])
    expect(read(host, 'stem:shop-prod')).toContain('+2')
    // The secret is only needed further up.
    expect([read(host, 'need-title'), there(`lack:${NAME}`)]).toEqual([['Production has what it needs'], false])
    await host.press('open-pull')
    await host.tick(200)
    expect(called(host, 'iii-cloud::promote')).toEqual([
      { from_environment_id: 'shop-stg', to_environment_id: 'shop-prod', commit: 'd41c08a' },
    ])
    expect(w.cloud.writes).toEqual([])
  })

  it('shows what is only in dev without letting it through, and has a way of its own for it', async () => {
    await open()
    expect(read(host, 'up:e90b3f7')).toContain('only in dev')
    await host.press('stop:e90b3f7').catch(() => undefined)
    expect(read(host, 'up-title')).toEqual(['5 commits wait in staging'])
    await host.press('to-before')
    await host.tick(400)
    expect(read(host, 'up-title')).toEqual(['2 commits wait in dev'])
    expect(there('only-before')).toBe(false)
  })

  it('has ten at first and the rest when asked for', async () => {
    await open({
      edit: (w) => {
        const more = Array.from({ length: 14 }, (_, i): [string, string, string] => [
          `abc${1000 + i}`,
          `Change ${i}`,
          'Leo',
        ])
        const list = w.cloud.commits['shop-stg']
        w.cloud.commits['shop-stg'] = [...list.slice(0, 5), ...more, ...list.slice(5)]
      },
    })
    expect(read(host, 'up-title')).toEqual(['19 commits wait in staging'])
    expect(tagged(host, 'up:').length).toBe(12)
    await host.press('all-up')
    await host.tick(100)
    expect(tagged(host, 'up:').length).toBe(21)
    expect(there('all-up')).toBe(false)
  })
})

describe('what is missing there', () => {
  it('is still in its field whatever the page is turned into, and so is where it stops', async () => {
    const of = inside()
    await open({ of, env: PHONE })
    await host.press('stop:6b12ef9')
    await host.press(`type:${NAME}`)
    await host.type(`field:${NAME}`, 'made-up-0f9d')
    await throughEvery(host, () => [read(host, 'up-title'), host.prop(`field:${NAME}`, 'value'), there(`set:${NAME}`)])
    // It is for that environment alone.
    await host.press(`back:${NAME}`)
    expect(JSON.stringify(host.tree())).not.toContain('made-up-0f9d')
  })
  it('comes first: made at random, held, and then the way is open', async () => {
    const of = inside()
    await open({ of })
    expect(read(host, 'need-title')).toEqual(['It lacks one secret'])
    expect(read(host, `lack:${NAME}`)).toContain('Read by api and gift-cards. None in production, one in staging.')
    expect([host.prop('first', 'enabled'), host.prop('first', 'text')]).toEqual([false, 'Give the secret first'])
    await host.press(`make:${NAME}`)
    expect(called(host, 'iii-cloud::secret::generate')).toEqual([])
    await hold(host, `make:${NAME}`)
    await host.tick(600)
    expect(called(host, 'iii-cloud::secret::generate')).toEqual([{ environment_id: 'shop-prod', name: NAME }])
    expect([there('first'), there(`lack:${NAME}`)]).toEqual([false, false])
    expect(host.prop('open-pull', 'text')).toBe('Open a pull request')
    expect(read(host, 'send-says')).toEqual([
      'It takes 5 commits. Nothing changes in production until it is merged, on GitHub.',
    ])
    // With room for it, the button says it.
    await host.env(FOLD)
    expect(host.prop('open-pull', 'text')).toBe('Open a pull request with 5 commits')
    expect(read(host, 'send-says')).toEqual(['Nothing changes in production until it is merged, on GitHub.'])
  })

  it('is copied from where the code comes from, without being shown', async () => {
    const of = inside()
    await open({ of })
    await hold(host, `copy:${NAME}`)
    await host.tick(600)
    expect(called(host, 'iii-cloud::values::save')).toEqual([
      {
        environment_id: 'shop-prod',
        items: [expect.objectContaining({ name: NAME, from: 'copy', environment_id: 'shop-stg' })],
      },
    ])
    expect(there('first')).toBe(false)
  })

  it('is typed too, and what is typed is nowhere else', async () => {
    await open()
    await host.press(`type:${NAME}`)
    await host.type(`field:${NAME}`, 'made-up-and-typed')
    expect(host.prop(`field:${NAME}`, 'keyboard')).toBe('password')
    await hold(host, `set:${NAME}`)
    await host.tick(600)
    expect(there('first')).toBe(false)
    expect(JSON.stringify([host.tree(), host.toasts, host.logs])).not.toContain('made-up-and-typed')
  })

  it('doesn’t stop who can’t give it: the pull request waits for nobody', async () => {
    const of = inside()
    of.save = 'role'
    const w = worker(rising(), {
      status: status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role: 'developer' }] } }),
    })
    await open({ of, w })
    expect(read(host, `cant-give:${NAME}`)).toEqual([
      'Only an owner or an admin gives production a value. Ask an owner of the team.',
    ])
    expect([there('first'), there('open-pull')]).toEqual([false, true])
  })

  it('says what the file changes there, and that it wins', async () => {
    await open({ of: WITH(inside()) })
    expect(read(host, 'need-title')).toEqual(['It waits there for a yes'])
    expect(read(host, 'replaces:its health check')).toEqual([
      'health check waits 5 s → 10 s',
      'The file sets its health check, and somebody set it by hand in production. The file wins.',
    ])
  })

  it('says that it couldn’t be read, and still opens the pull request', async () => {
    await open({ edit: (w) => void (w.cloud.refused['/plan'] = { status: 503, code: 'DOWN', message: 'x' }) })
    expect(read(host, 'need-title')).toEqual(['What production lacks isn’t known'])
    expect(there('open-pull')).toBe(true)
  })
})

describe('the press', () => {
  it('opens the pull request with what was on the screen, and changes nothing in production', async () => {
    const w = await open({ of: WITH(inside()) })
    await host.press('open-pull')
    await host.tick(200)
    expect(called(host, 'iii-cloud::promote')).toEqual([
      { from_environment_id: 'shop-stg', to_environment_id: 'shop-prod', commit: 'b27e0d4' },
    ])
    expect([w.cloud.writes, host.prop('pull', 'text')]).toEqual([[], 'Pull request #31'])
    expect(read(host, 'send-says')).toEqual(['It is open. production changes when somebody merges it, on GitHub.'])
    await host.press('pull')
    expect(host.opened).toEqual(['https://github.com/acme/shop/pull/31'])
  })

  it('takes no more than its button says, also when somebody pushed meanwhile', async () => {
    const w = await open({ of: WITH(inside()), env: { windowClass: 'wide', width: 851, height: 900 } })
    expect(host.prop('open-pull', 'text')).toBe('Open a pull request with 5 commits')
    w.cloud.commits['shop-stg']?.unshift(['fffffff', 'Half of something', 'Mira'])
    await host.press('open-pull')
    expect(called(host, 'iii-cloud::promote')).toMatchObject([{ commit: 'b27e0d4' }])
  })

  it('is one pull request everywhere: once open, every button leads to it', async () => {
    await open({ of: WITH(inside()) })
    await host.press('open-pull')
    await host.tick(200)
    await host.mount('versions', { project: 'shop' })
    await host.tick(400)
    expect(host.prop('take:shop', 'text')).toBe('Pull request #31')
    await host.press('take:shop')
    expect(host.opened).toEqual(['https://github.com/acme/shop/pull/31'])
    expect(called(host, 'iii-cloud::promote').length).toBe(1)
  })

  it('leaves out what came to the branch after what its environment runs', async () => {
    await open({
      of: WITH(inside()),
      edit: (w) => void w.cloud.commits['shop-stg'].unshift(['99e01ab', 'Not in staging yet', 'Mira']),
    })
    expect([read(host, 'up-title'), there('up:99e01ab')]).toEqual([['5 commits wait in staging'], false])
    await host.press('open-pull')
    expect(called(host, 'iii-cloud::promote')).toMatchObject([{ commit: 'b27e0d4' }])
  })

  it('is GitHub’s own page where the worker can’t open one', async () => {
    const w = worker(rising())
    w.without.add('iii-cloud::promote')
    await open({ of: WITH(inside()), w })
    await host.press('on-github')
    expect(host.opened).toEqual(['https://github.com/acme/shop/compare/main...staging'])
  })

  it('says why it couldn’t, and leaves GitHub’s own page', async () => {
    await open({
      of: WITH(inside()),
      edit: (w) => {
        w.more['iii-cloud::promote'] = () => {
          throw new HostError('GH_FAILED', 'gh is not signed in.')
        }
      },
    })
    await host.press('open-pull')
    await host.tick(200)
    expect(read(host, 'send-failed')).toEqual([
      'No clear answer about the pull request: gh is not signed in. It may have gone through: look at the pull requests on GitHub before you try again.',
    ])
    await host.press('on-github')
    expect(host.opened).toEqual(['https://github.com/acme/shop/compare/main...staging'])
  })

  it('is a hold where both follow one branch, and sends only what was reviewed', async () => {
    const w = await open({ of: WITH(inside()), edit: oneLine })
    expect([there('open-pull'), host.prop('send-up', 'text')]).toEqual([false, 'Hold to send to prod'])
    expect(read(host, 'send-says')).toEqual([
      'It takes 5 commits. You say yes to this: the file changes its health check.',
    ])
    await host.press('send-up')
    expect(w.cloud.writes).toEqual([])
    await hold(host, 'send-up')
    await host.tick(300)
    expect(called(host, 'iii-cloud::api::write').map((p) => [p.path, p.body, p.if_match])).toEqual([
      ['/teams/team-acme/environments/shop-prod/deployments', { commit: 'b27e0d4', confirm_overrides: true }, MARK],
    ])
  })

  it('sends nothing when something else went there meanwhile', async () => {
    const w = await open({ of: WITH(inside()), edit: oneLine })
    const [now] = w.cloud.deployments['shop-prod']
    w.cloud.deployments['shop-prod'].unshift({ ...now, id: 'dep-new', number: 215, current: false, status: 'queued' })
    await hold(host, 'send-up')
    await host.tick(300)
    expect([w.cloud.writes, said().pop()]).toEqual([[], 'shop production got #215 meanwhile. Nothing was sent.'])
  })

  it('sends nothing when what it does changed since it was read', async () => {
    const w = await open({ of: WITH(inside()), edit: oneLine })
    w.cloud.refused['shop-prod/deployments'] = {
      status: 409,
      code: 'CONFLICT',
      message: 'The plan changed since it was reviewed.',
    }
    // Only the writing is refused.
    w.more['iii-cloud::api'] = ((before) => (p: Json, h: TestHost) => {
      const kept = w.cloud.refused
      if (!String(p.path).endsWith('/deployments')) return before(p, h)
      w.cloud.refused = {}
      const out = before(p, h)
      w.cloud.refused = kept
      return out
    })(w.more['iii-cloud::api'])
    await hold(host, 'send-up')
    await host.tick(300)
    expect(said().pop()).toBe('What it does in production changed meanwhile. Nothing was sent.')
  })
})

describe('where it is', () => {
  it('is reached from what needs the person, and from what is where', async () => {
    const w = giveUp(worker(rising()), WITH(inside()))
    host = await app(w)
    await host.mount('root')
    await host.tick(400)
    const [key] = tagged(host, 'up:ready:')
    await host.press(`up:ready:${key}`)
    expect(host.deck.map((p) => [p.name, p.params]).pop()).toEqual([
      'up',
      { project: 'shop', from: 'shop-stg', to: 'shop-prod' },
    ])
  })

  it('has everything on a fold and a desk too', async () => {
    for (const env of [FOLD, DESK]) {
      await open({ env })
      for (const tag of ['up-title', 'stems', 'needs', 'first', 'only-there'])
        expect([env.width, tag, there(tag)]).toEqual([env.width, tag, true])
      host.dispose()
    }
    await open()
  })

  it('says that nothing waits, and that there is no way up', async () => {
    await open({ edit: (w) => void (w.cloud.commits['shop-prod'] = [...w.cloud.commits['shop-stg']]) })
    expect(read(host, 'up-title')).toEqual(['Production has all of staging'])
    expect(there('send')).toBe(false)
    host.dispose()
    await open({ edit: (w) => void (w.cloud.projects[2].repository = null) })
    expect(read(host, 'no-way')).toContain('Nothing to bring from here')
  })

  it('asks for the commits of three branches at most, and not for a list again and again', async () => {
    await open()
    await host.tick(20_000)
    expect(paths(host).filter((p) => p.endsWith('/commits')).length).toBe(3)
  })
})
