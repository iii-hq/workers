/** The page of a version that waits: what is missing in it stands where it goes, and one hold says yes to what was said. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, read, tagged, type Worker, worker } from './fake'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { type Json, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs]).replaceAll('"$item"', '')
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
  expect(all).not.toMatch(/[$€£]|\b(plan|bill\w*|paid|tier|price|upgrade)\b/i)
})
const NAME = 'CHAT_WEBHOOK_SECRET'
const SEND = 'send:dep-supp-prod-88'
interface Opening {
  of?: Inside
  w?: Worker
  env?: Json
  /** Changes iii cloud's review of it. */
  plan?: (plan: Json) => void
}
async function open({ of = inside(), w = worker(world()), env = {}, plan }: Opening = {}) {
  giveInside(w, of)
  const before = w.more['iii-cloud::api']
  w.more['iii-cloud::api'] = (p, h) => {
    const out = structuredClone(before(p, h)) as Json
    if (plan && String(p.path).endsWith('/plan')) plan((out.body as Json).plan as Json)
    return out
  }
  host = await app(w, { env })
  await host.mount('deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
  await host.tick(500)
  return w
}
const has = (of: Inside) => {
  of.values['supp-prod'][NAME] = { type: 'secret', value: SECRET, at: 1, by: 'Ana' }
  return of
}
/** It waited for the value, somebody gave it, and it still waits: iii cloud never takes one up by itself. */
const waitsOnly = (w: Worker) => {
  w.cloud.deployments['supp-prod'][0].plan_issues = []
  return w
}
const plain = (p: Json) => {
  ;(p.changes as Json).resources = { added: [], removed: [] }
}
const there = (tag: string) => host.findAll(tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const title = () => read(host, 'version-title')[0]

describe('after the yes', () => {
  const page = () => host.deck.map((c) => [c.name, (c.params as Json)?.id])
  it('the page is the version that comes of it, on its way, and says that the person approved it', async () => {
    await open({ of: has(inside()), w: waitsOnly(worker(world())) })
    await hold(host, SEND)
    await host.tick(500)
    expect(said()).toEqual(['You approved it. It goes up as #89'])
    // In its place: the one before it is gone, and back leads to where the person came from.
    expect(page()).toEqual([['deploy', 'dep-supp-prod-89']])
    expect(read(host, 'going')[0]).toBe('#89 is going live')
    expect(tagged(host, 'step:').length).toBeGreaterThan(3)
  })
  it('it is that one too where iii cloud doesn’t say which one it made', async () => {
    const w = waitsOnly(worker(world()))
    w.cloud.mute = true
    await open({ of: has(inside()), w })
    await hold(host, SEND)
    await host.tick(500)
    expect(said()).toEqual(['You approved it. It goes up as a new version'])
    expect(page()).toEqual([['deploy', 'dep-supp-prod-89']])
  })
  it('with a value given on it, the page goes on to that one as well', async () => {
    await open({ plan: plain })
    await hold(host, `copy:${NAME}`)
    await host.tick(400)
    await hold(host, SEND)
    await host.tick(500)
    expect(said().at(-1)).toBe('It has what it waited for. It goes up as #89')
    expect(page()).toEqual([['deploy', 'dep-supp-prod-89']])
  })
  it('the page stays where nothing was sent', async () => {
    const w = waitsOnly(worker(world()))
    await open({ of: has(inside()), w })
    w.cloud.refused['/supp-prod/deployments'] = { status: 409, code: 'CONFLICT', message: 'The plan changed.' }
    await hold(host, SEND)
    await host.tick(500)
    expect(page()).toEqual([['deploy', 'dep-supp-prod-88']])
  })

  /** #88 as it is once #89 took its place. */
  const later = async (more: Json, next: Json = {}) => {
    const w = worker(world())
    const [d] = w.cloud.deployments['supp-prod']
    Object.assign(d, { status: 'replaced', replaced_by: 'dep-supp-prod-89', ...more })
    w.cloud.deployments['supp-prod'].unshift({
      ...structuredClone(d),
      id: 'dep-supp-prod-89',
      number: 89,
      status: 'in_progress',
      replaced_by: null,
      plan_issues: [],
      ...next,
    })
    await open({ w })
  }
  it('who opens it later reads what came of it, one press away', async () => {
    await later({})
    expect([title(), read(host, 'never-live')]).toEqual([
      '#88 goes up as #89',
      ['It got what it waited for and goes up as #89'],
    ])
    await host.press('see-next')
    expect(page().at(-1)).toEqual(['deploy', 'dep-supp-prod-89'])
    host.dispose()
    await later({ replaced_by: null }, { status: 'ready', current: true })
    expect(read(host, 'never-live')).toEqual(['It was sent again and went up as #89'])
    host.dispose()
    // Another commit in its place is no yes to this one.
    await later({}, { commit: { sha: 'aaaaaaa', branch: 'main', message: 'Another' } })
    expect([title(), read(host, 'never-live')]).toEqual([
      '#88 never went live',
      ['#89 took its place before it went live'],
    ])
    await host.press('see-next')
    expect(page().at(-1)).toEqual(['deploy', 'dep-supp-prod-89'])
  })
})

describe('a version that waits', () => {
  it('says what it needs, and each part of it from the address down to the code', async () => {
    await open()
    expect(title()).toBe('#88 needs one secret')
    expect(tagged(host, 'brick:')).toEqual(['address', NAME, 'makes', 'code', 'does', 'does'])
    expect(read(host, 'brick:address')).toEqual([
      'support-production.acme.example',
      '#87 serves until then, and is kept',
    ])
    expect(read(host, `brick:${NAME}`).join(' ')).toContain('Read by api. None in production, one in staging.')
    expect(read(host, 'brick:makes')[0]).toBe('It makes the bucket voice')
    expect(read(host, 'brick:code')).toEqual(['Add voice notes to the inbox', 'The code, d07b9e4'])
    expect([host.prop('first', 'enabled'), read(host, 'go-says')]).toEqual([false, ['#87 serves until then.']])
  })

  it('takes the value another environment has, by a hold, unseen; then it waits for a yes', async () => {
    const w = await open()
    await host.press(`copy:${NAME}`)
    expect(called(host, 'iii-cloud::values::save')).toEqual([])
    await hold(host, `copy:${NAME}`)
    await host.tick(500)
    expect(called(host, 'iii-cloud::values::save')).toEqual([
      { environment_id: 'supp-prod', items: [{ from: 'copy', name: NAME, environment_id: 'supp-stg' }] },
    ])
    expect([there(`lack:${NAME}`), there(`has:${NAME}`), title()]).toEqual([false, true, '#88 waits for your yes'])
    expect(w.cloud.writes).toEqual([])
  })

  it('says yes to what is on the screen and to nothing else', async () => {
    const w = await open({ of: has(inside()), w: waitsOnly(worker(world())) })
    expect(read(host, 'go-says')).toEqual(['You say yes to this: it makes the bucket voice.'])
    await host.press(SEND)
    expect(w.cloud.writes).toEqual([])
    await hold(host, SEND)
    await host.tick(200)
    const [sent] = called(host, 'iii-cloud::api::write')
    expect(sent.body).toEqual({ commit: 'd07b9e4', confirm_resources: true })
    expect(String(sent.if_match)).toMatch(/./)
  })

  it('sends nothing when what it does changed since', async () => {
    const w = await open({ of: has(inside()), w: waitsOnly(worker(world())) })
    w.more['iii-cloud::api::write'] = () => {
      throw new HostError('CONFLICT', 'The plan changed since it was reviewed.')
    }
    await hold(host, SEND)
    await host.tick(200)
    expect(said()).toEqual(['What it does in production changed meanwhile. Nothing was sent.'])
  })

  it('goes on without a yes where it asks for none', async () => {
    await open({ plan: plain })
    // Whoever sends the webhook gives its secret: none is made here.
    expect(tagged(host, `make:${NAME}`)).toEqual([])
    await hold(host, `copy:${NAME}`)
    await host.tick(500)
    expect([title(), read(host, 'go-says')]).toEqual(['#88 can go on', ['#87 serves until it is ready.']])
    await hold(host, SEND)
    await host.tick(200)
    expect(called(host, 'iii-cloud::api::write').map((p) => p.body)).toEqual([{ commit: 'd07b9e4' }])
  })

  it('says what its file changes that somebody set by hand', async () => {
    await open({
      of: has(inside()),
      w: waitsOnly(worker(world())),
      plan: (p) => {
        plain(p)
        p.overrides = [{ setting: 'web', console: { access: 'team' }, file: { access: 'public' } }]
      },
    })
    expect(read(host, 'brick:replaces')).toEqual([
      'its address is open to team → public',
      'The file sets who can open it, and somebody set it by hand here. The file wins.',
    ])
    await hold(host, SEND)
    await host.tick(200)
    expect(called(host, 'iii-cloud::api::write')[0].body).toEqual({ commit: 'd07b9e4', confirm_overrides: true })
  })

  it('has no button for what is put right in the code, nor for who can’t say yes', async () => {
    const issue = {
      code: 'NO_LOCK',
      severity: 'block',
      kind: 'fix_in_repo',
      location: {},
      message: 'There is no lock file.',
    }
    await open({ of: has(inside()), w: waitsOnly(worker(world())), plan: (p) => void (p.issues = [issue]) })
    expect([title(), there(SEND)]).toEqual(['#88 can’t go on as it is', false])
    expect(read(host, 'brick:block')).toEqual(['There is no lock file', 'It is put right in the code.'])
    host.dispose()
    const w = worker(world(), {
      status: status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role: 'developer' }] } }),
    })
    await open({ of: has(inside()), w: waitsOnly(w) })
    expect([there(SEND), read(host, 'go-says')]).toEqual([
      false,
      ['Only an owner or an admin says yes to it. Ask an owner of the team.'],
    ])
  })

  it('says it when the same code serves in staging already', async () => {
    const w = worker(world())
    const now = w.cloud.deployments['supp-stg'].find((d) => d.current) as { commit: Json }
    now.commit = { ...now.commit, sha: 'd07b9e4' }
    await open({ w })
    expect(read(host, 'brick:tried')[0]).toBe('In staging since')
    expect(read(host, 'brick:tried').join(' ')).toContain('there in the last 24 h.')
  })

  it('goes on when its review can’t be read, but never says yes blindly', async () => {
    const w = worker(world())
    w.cloud.refused['/plan'] = { status: 503, code: 'DOWN', message: 'x' }
    await open({ w })
    expect(there('unread')).toBe(true)
    await hold(host, `copy:${NAME}`)
    await host.tick(500)
    expect(there(SEND)).toBe(true)
    host.dispose()
    await open({ of: has(inside()), w: waitsOnly(w) })
    expect([there(SEND), read(host, 'go-says')]).toEqual([
      false,
      ['What it asks couldn’t be read, so nobody can say yes to it.'],
    ])
  })

  it('has its own field where the worker is older, and everything on a fold and a desk', async () => {
    const w = worker(world())
    w.without.add('iii-cloud::values::save')
    await open({ w })
    expect([there(`value:${NAME}`), there(`lack:${NAME}`)]).toEqual([true, false])
    host.dispose()
    for (const env of [FOLD, DESK]) {
      await open({ env })
      expect([there('approve'), there('first'), there('foot')]).toEqual([true, true, true])
      if (env === FOLD) host.dispose()
    }
  })
})
