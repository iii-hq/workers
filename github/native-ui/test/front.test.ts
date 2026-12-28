/**
 * What is approved or merged is what the person had in front of them: the
 * pull request and its commit, from when the page, the card or the sheet was
 * shown. What comes in while they look is said, and waits.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  app,
  called,
  files,
  itemOf,
  type Json,
  leave,
  MINUTE,
  NOW,
  only,
  pressed,
  push,
  read,
  SECOND,
  shown,
  WIDE,
  type World,
  world,
} from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const SHOP = 'acme/shop'
const BILL = 'acme/billing'
const open = async (page: string, params: Json, w: World, options: Json = {}) => {
  host = await app(w, options)
  await host.mount(page, params)
  await host.settle()
  await host.tick(400)
}
const press = (tag: string) => pressed(host, tag)
const later = async (ms = 3 * MINUTE) => {
  await host.tick(ms)
  await host.settle()
}
const reviews = () => called(host, 'github::pr::review').map((p) => [p.number, p.event, p.commit_sha])
const merges = () => called(host, 'github::pr::merge').map((p) => [p.number, p.head_sha])
const headOf = (w: World, number: number, repo = SHOP): string => itemOf(w, number, repo).card.pr.head_sha
const on = (tag: string) => host.prop(tag, 'enabled') !== false && host.prop(tag, 'loading') !== true

describe('a push while the page is open', () => {
  it('is shown, and the answers wait until it was seen', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 477 }, w)
    const newest = push(w, 477, ['Take the check out', 'Send every address to example.com'])
    await later()
    expect(read(host, 'moved')).toEqual(
      expect.arrayContaining([
        '2 new commits since you looked',
        'Take the check out',
        'Send every address to example.com',
      ]),
    )
    await host.tick(500)
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(false)
    expect(reviews()).toEqual([])
    await press('seen-it')
    expect(shown(host, 'moved')).toBe(false)
    await press('approve')
    expect(reviews()).toEqual([[477, 'approve', newest]])
  })

  it('that the page has not heard of refuses the approval, which is asked for again', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 477 }, w)
    const was = headOf(w, 477)
    push(w, 477, ['Take the check out'])
    await press('approve')
    expect(reviews()).toEqual([[477, 'approve', was]])
    expect(itemOf(w, 477).pull.my_review).toBe(null)
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t approve #477: Somebody pushed since you looked. Nothing was sent.')
    expect(read(host, 'moved')).toContain('1 new commit since you looked')
    await host.tick(500)
    expect(on('approve')).toBe(false)
  })

  it('with the merge sheet open merges nothing until it was seen, also after GitHub said no', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    await open('item', { repo: SHOP, number: 477 }, w)
    const was = headOf(w, 477)
    await press('merge')
    push(w, 477, ['Take the check out'])
    // Not heard of yet: GitHub refuses it, and the same button sends nothing more.
    await press('merge-go')
    expect(merges()).toEqual([[477, was]])
    expect(itemOf(w, 477).card.state).toBe('OPEN')
    expect(host.prop('merge-sheet', 'open')).toBe(true)
    expect(read(host, 'merge-sheet')).toContain('1 new commit since you looked')
    await host.tick(500)
    expect(on('merge-go')).toBe(false)
    const newest = push(w, 477, ['And another'])
    await later()
    expect(read(host, 'merge-sheet')).toContain('2 new commits since you looked')
    await host.press(host.findAll('seen-it').at(-1)?.id as number)
    await host.settle()
    await press('merge-go')
    expect(merges()).toEqual([
      [477, was],
      [477, newest],
    ])
  })

  it('counts from the commit that was read when all of the branch was written anew', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 477 }, w)
    push(w, 477, ['Everything again'])
    itemOf(w, 477).talk = itemOf(w, 477).talk.slice(-1)
    await later()
    expect(read(host, 'moved')).toEqual(
      expect.arrayContaining(['Somebody pushed since you looked', 'Everything again']),
    )
    await host.tick(500)
    expect(on('approve')).toBe(false)
  })

  it('on the page of its files the review waits too, and goes to the commit that was read', async () => {
    const w = world()
    await open('file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, w, WIDE)
    const was = headOf(w, 482)
    await press('review-yes')
    expect(reviews()).toEqual([[482, 'approve', was]])
    push(w, 482, ['Never wait'])
    await later()
    expect(read(host, 'moved')).toContain('1 new commit since you looked')
    await host.tick(500)
    expect(on('review-yes')).toBe(false)
    await host.shortcut('a')
    await host.settle()
    expect(host.dialogs).toEqual([])
  })

  it('on the page of its artifacts leads to what is new', async () => {
    const w = world()
    await open('artifact', { repo: SHOP, number: 482, artifact: 1 }, w, WIDE)
    push(w, 482, ['Never wait'])
    await later()
    expect(shown(host, 'approve')).toBe(false)
    await press('see-new')
    expect(host.deck.at(-1)?.name).toBe('item')
    expect(read(host, 'moved')).toContain('1 new commit since you looked')
  })

  it('files of another commit than the page’s are read again', async () => {
    const w = world()
    w.day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}'].refresh_ms = 60 * MINUTE
    await open('item', { repo: SHOP, number: 482, tab: 'files' }, w)
    await later()
    expect(called(host, 'github::pr::files')).toHaveLength(1)
    push(w, 482, ['Never wait'])
    await later()
    expect(called(host, 'github::pr::files')).toHaveLength(2)
  })
})

/** Another one waits from now on, before all of them. */
const first = (w: World, number: number) => {
  const p = w.day['github::pending {}']
  const from = world().day['github::pending {}'].repos.flatMap((r: Json) => r.items)
  const card = from.find((c: Json) => c.number === number)
  p.repos.find((r: Json) => r.repo === card.repo).items.unshift(card)
  p.order.unshift({ repo: card.repo, number })
}

describe('the one in front', () => {
  it('stays when another is ranked before it, and the yes is for it', async () => {
    const w = only(212, 95)
    await open('next', {}, w)
    expect(shown(host, 'now-212')).toBe(true)
    first(w, 477)
    await later()
    expect(shown(host, 'then-477')).toBe(true)
    await press('now-approve')
    expect(reviews()).toEqual([[212, 'approve', headOf(w, 212, BILL)]])
    // And then the first of those that wait.
    expect(shown(host, 'now-477')).toBe(true)
  })

  it('stays when somebody else ended it, says who, and the person goes on', async () => {
    const w = only(212, 95)
    await open('next', {}, w)
    leave(w, 212, BILL)
    Object.assign(itemOf(w, 212, BILL).card, { state: 'MERGED' })
    itemOf(w, 212, BILL).pull.merged_by = { login: 'mira', name: 'Mira', bot: false }
    await later()
    expect(shown(host, 'now-212')).toBe(true)
    expect(read(host, 'gone')[0]).toBe('This one is done, by Mira')
    expect(shown(host, 'now-approve')).toBe(false)
    await press('gone-next')
    expect(shown(host, 'now-95')).toBe(true)
  })

  it('is read again when the list has it no more, however rarely that is due', async () => {
    const w = only(212, 95)
    itemOf(w, 212, BILL).refresh_ms = 15 * MINUTE
    await open('next', {}, w)
    // Mira doesn't ask for it any more.
    leave(w, 212, BILL)
    await later()
    expect(read(host, 'gone')[0]).toBe('This one no longer waits for you')
  })

  it('is done as soon as its own page says so, also before the list does', async () => {
    const w = only(482, 95)
    await open('next', {}, w)
    expect(shown(host, 'now-again')).toBe(true)
    expect(read(host).slice(0, 2)).toEqual(['One at a time', '2 wait for you'])
    Object.assign(itemOf(w, 482).card, { state: 'MERGED' })
    itemOf(w, 482).pull.merged_by = { login: 'mira', name: 'Mira', bot: false }
    // Its checks are read once a minute, the list every two.
    await host.tick(MINUTE)
    await host.settle()
    expect(read(host, 'gone')[0]).toBe('This one is done, by Mira')
    for (const tag of ['now-again', 'now-merge', 'later', 'failed']) expect(shown(host, tag), tag).toBe(false)
    expect(read(host).slice(0, 2)).toEqual(['One at a time', '1 waits for you'])
    leave(w, 482)
    await later()
    expect(read(host, 'gone')[0]).toBe('This one is done, by Mira')
    expect(read(host).slice(0, 2)).toEqual(['One at a time', '1 waits for you'])
    expect(shown(host, 'now-again')).toBe(false)
    await press('gone-next')
    expect(shown(host, 'now-95')).toBe(true)
  })

  it('is of no older commit because the worker lent an older list', async () => {
    const w = only(482, 95)
    await open('next', {}, w)
    const p = w.day['github::pending {}']
    const listed = p.repos.flatMap((r: Json) => r.items).find((c: Json) => c.number === 482)
    const before = listed.pr.head_sha
    push(w, 482, ['Take the check out'])
    // GitHub is asked for the pull request, and the list is from before.
    listed.pr.head_sha = before
    Object.assign(itemOf(w, 482), { read_at: new Date(NOW + 60_000).toISOString(), refresh_ms: 60 * MINUTE })
    p.read_at = new Date(NOW).toISOString()
    await host.tick(MINUTE)
    expect(shown(host, 'moved')).toBe(true)
    await press('seen-it')
    p.late = { code: 'rate_limited', message: 'x' }
    await later(2 * MINUTE)
    expect(called(host, 'github::pending').length).toBeGreaterThan(1)
    expect(shown(host, 'moved')).toBe(false)
  })

  it('stays while its repository can’t be read, and nobody says that it is done', async () => {
    const w = only(212, 95)
    await open('next', {}, w)
    const p = w.day['github::pending {}']
    const bill = p.repos.find((r: Json) => r.repo === BILL)
    Object.assign(bill, { items: [], problem: { code: 'not_found', message: 'x' } })
    p.order = p.order.filter((r: Json) => r.repo !== BILL)
    await later()
    expect(shown(host, 'now-212')).toBe(true)
    expect(shown(host, 'gone')).toBe(false)
  })

  it('keeps what is being written, when others come, when it waits for later and when the page is left', async () => {
    const w = only(95, 212)
    await open('next', {}, w)
    await host.type('now-answer', 'Yes, but not at')
    first(w, 477)
    await later()
    expect(host.prop('now-answer', 'value')).toBe('Yes, but not at')
    await press('later')
    expect(shown(host, 'now-477')).toBe(true)
    await press('then-95')
    expect(host.prop('now-answer', 'value')).toBe('Yes, but not at')
    await host.mount('next', { key: 'acme/mailer#95' })
    await host.settle()
    expect(host.findAll('now-answer').map((n) => n.props?.value)).toContain('Yes, but not at')
  })

  it('a push to it is said, and the yes waits', async () => {
    const w = only(212, 95)
    await open('next', {}, w)
    const newest = push(w, 212, ['Another footer'], BILL)
    await later()
    expect(read(host, 'moved')).toEqual(expect.arrayContaining(['1 new commit since you looked', 'Another footer']))
    expect(on('now-approve')).toBe(false)
    await press('seen-it')
    await press('now-approve')
    expect(reviews()).toEqual([[212, 'approve', newest]])
  })

  it('takes no tap that was for the one before it', async () => {
    const w = only(212, 477)
    await open('next', {}, w)
    await press('now-approve')
    expect(shown(host, 'now-477')).toBe(true)
    expect(on('now-approve')).toBe(false)
    // One that was on its way already.
    await host.emit('now-approve', 'press')
    await host.tick(499)
    expect(on('now-approve')).toBe(false)
    await host.tick(1)
    expect(on('now-approve')).toBe(true)
    expect(reviews()).toHaveLength(1)
  })

  it('in a sheet over the list is the one that was touched', async () => {
    const w = only(212, 95)
    await open('root', {}, w)
    await host.itemPress('repos', 'acme/billing#212')
    await host.settle()
    push(w, 212, ['Another footer'], BILL)
    await later()
    expect(read(host, 'moved')).toContain('1 new commit since you looked')
    expect(on('peek-do')).toBe(false)
    leave(w, 212, BILL)
    Object.assign(itemOf(w, 212, BILL).card, { state: 'CLOSED' })
    itemOf(w, 212, BILL).talk.push({ kind: 'closed', at: null, who: { login: 'leo', name: 'Leo' } })
    await later()
    expect(host.prop('peek', 'open')).toBe(true)
    expect(read(host, 'gone')[0]).toBe('This one is done, by Leo')
    expect(shown(host, 'peek-do')).toBe(false)
  })

  it('beside the list of a wide page stays, with its sheet, and says when it is done', async () => {
    const w = only(477, 95)
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    await open('root', {}, w, WIDE)
    await host.itemPress('desk-list', 'acme/shop#477')
    await host.settle()
    expect(read(host, 'title')).toEqual([itemOf(w, 477).card.title])
    await press('merge')
    first(w, 482)
    await later()
    expect(read(host, 'title')).toEqual([itemOf(w, 477).card.title])
    expect(host.prop('merge-sheet', 'open')).toBe(true)
    leave(w, 477)
    Object.assign(itemOf(w, 477).card, { state: 'MERGED' })
    itemOf(w, 477).pull.merged_by = { login: 'mira', name: 'Mira', bot: false }
    await later()
    expect(read(host, 'title')).toEqual([itemOf(w, 477).card.title])
    expect(read(host, 'gone')[0]).toBe('This one is done, by Mira')
    await press('gone-next')
    expect(read(host, 'title')).toEqual([itemOf(w, 482).card.title])
  })
})

describe('two taps', () => {
  /** GitHub takes 300 ms for each answer about it. */
  const slow = (w: World): Json => ({
    'github::item': (p: Json) =>
      new Promise((ok) => setTimeout(() => ok(JSON.parse(JSON.stringify(itemOf(w, p.number, p.repo)))), 60)),
  })
  const wait = async () => {
    await new Promise((ok) => setTimeout(ok, 80))
    await host.settle()
  }
  it('approve once: the button is busy until the page has it', async () => {
    const w = world()
    host = await app(w, { calls: slow(w) })
    await host.mount('item', { repo: SHOP, number: 477 })
    await wait()
    await host.tick(500)
    await host.press('approve')
    // GitHub took it, and what the page has is still from before.
    await host.tick(10)
    expect(reviews()).toHaveLength(1)
    expect(on('approve')).toBe(false)
    await host.emit('approve', 'press')
    await wait()
    await wait()
    expect(reviews()).toHaveLength(1)
    expect(read(host, 'approve')).toEqual(['Approved'])
  })

  it('merge once', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    host = await app(w, { calls: slow(w) })
    await host.mount('item', { repo: SHOP, number: 477 })
    await wait()
    await host.tick(500)
    await host.press('merge')
    await host.tick(500)
    await host.press('merge-go')
    await host.emit('merge-go', 'press')
    await wait()
    await wait()
    expect(merges()).toHaveLength(1)
  })

  it('answer once', async () => {
    const w = only(212, 95)
    host = await app(w, { calls: slow(w) })
    await host.mount('next')
    await host.settle()
    await host.tick(500)
    await host.press('now-approve')
    await host.emit('now-approve', 'press')
    await host.tick(10)
    expect(on('now-approve')).toBe(false)
    await wait()
    await wait()
    expect(reviews()).toHaveLength(1)
  })
})

describe('a button that takes the place of another', () => {
  /** A second tap, right behind the first and already on its way. */
  const again = async (tag: string) => {
    expect(on(tag), tag).toBe(false)
    await host.emit(host.findAll(tag).at(-1)?.id as number, 'press')
    await host.settle()
  }
  /** Until a reading changes the page. */
  const until = async (come: () => boolean) => {
    for (let i = 0; i < 6000 && !come(); i++) await host.tick(50)
    expect(come()).toBe(true)
  }
  it('in the sheet that a tap opened hears nothing of it', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('merge')
    await again('merge-go')
    expect(merges()).toEqual([])
    // Half a second later it is meant.
    await press('merge-go')
    expect(merges()).toHaveLength(1)
  })

  it('takes back no approval that was just given', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('approve')
    expect(read(host, 'approve')).toEqual(['Approved'])
    await again('approve')
    expect(host.dialogs).toEqual([])
    expect(called(host, 'github::pr::dismiss-review')).toEqual([])
  })

  it('after a merge that waits does not stop it', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 482 }, w)
    await press('merge')
    await press('merge-go')
    await again('stop-auto')
    expect(called(host, 'github::pr::merge').map((p) => p.disable_auto ?? false)).toEqual([false])
  })

  it('sends nothing for a tap that was on its way when somebody pushed', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('merge')
    await host.tick(500)
    push(w, 477, ['Take the check out'])
    await until(() => shown(host, 'moved'))
    await again('merge-go')
    await again('approve')
    expect([...merges(), ...reviews()]).toEqual([])
  })

  it('answers for no commit that came under the finger', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 477 }, w)
    push(w, 477, ['One'])
    await later()
    await host.tick(500)
    push(w, 477, ['Two'])
    await until(() => read(host, 'moved').includes('2 new commits since you looked'))
    await again('seen-it')
    expect(shown(host, 'moved')).toBe(true)
  })

  it('after Next is for the one that came', async () => {
    const w = only(212, 477)
    await open('next', {}, w)
    leave(w, 212, BILL)
    Object.assign(itemOf(w, 212, BILL).card, { state: 'CLOSED' })
    await later()
    await press('gone-next')
    expect(shown(host, 'now-477')).toBe(true)
    await again('now-approve')
    expect(reviews()).toEqual([])
  })

  it('in a sheet over the list hears nothing of the tap that opened it', async () => {
    await open('root', {}, only(212, 95))
    await host.itemPress('repos', 'acme/billing#212')
    await again('peek-do')
    expect(reviews()).toEqual([])
  })

  it('on Home runs again what it named, not what a reading put there', async () => {
    const w = world()
    host = await app(w)
    await host.mountWidget('stopped', {}, { size: 'M', w: 358, h: 170 })
    await host.settle()
    await host.tick(500)
    expect(on('widget-again')).toBe(true)
    const mine = w.day['github::pending {}'].repos.flatMap((r: Json) => r.items).find((c: Json) => c.number === 482)
    mine.pr.checks.broken = [{ name: 'Lint', run_id: 482009 }]
    await until(() => read(host, 'stopped-what')[0] === 'Lint failed')
    await again('widget-again')
    expect(called(host, 'github::run::rerun')).toEqual([])
  })
})

describe('the reading', () => {
  it('that was asked for first and comes last changes nothing', async () => {
    const w = world()
    const answers: (() => void)[] = []
    const item = () => new Promise((ok) => answers.push(() => ok(JSON.parse(JSON.stringify(itemOf(w, 477))))))
    host = await app(w, { calls: { 'github::item': item } })
    const turn = async (n: number) => {
      answers[n]()
      await new Promise((ok) => setTimeout(ok, 5))
      await host.settle()
    }
    await host.mount('item', { repo: SHOP, number: 477 })
    await turn(0)
    const old = JSON.parse(JSON.stringify(itemOf(w, 477)))
    await host.tick(61 * SECOND)
    expect(answers).toHaveLength(2)
    // While that one is on its way, somebody writes: it is asked for again.
    await host.emitObserved('github::on-called', {
      function_id: 'github::issue::comment',
      repo: SHOP,
      ok: true,
      wrote: true,
    })
    await host.tick(11 * SECOND)
    expect(answers).toHaveLength(3)
    itemOf(w, 477).card.title = 'The new title'
    await turn(2)
    expect(read(host, 'title')).toEqual(['The new title'])
    w.day['github::item {"number":477,"repo":"acme/shop"}'] = old
    await turn(1)
    expect(read(host, 'title')).toEqual(['The new title'])
  })

  it('after somebody else signed in starts from nothing', async () => {
    const w = world()
    const mine = itemOf(w, 477).card.title
    await open('root', {}, w)
    await host.mount('item', { repo: SHOP, number: 477 })
    await host.settle()
    expect(read(host, 'title')).toEqual([mine])
    // Bea may not see the shop, and has one thing that waits.
    const p = w.day['github::pending {}']
    p.viewer = { login: 'bea', name: 'Bea', bot: false }
    for (const r of p.repos) if (r.repo !== 'acme/mailer') Object.assign(r, { items: [] })
    p.order = p.order.filter((r: Json) => r.repo === 'acme/mailer')
    for (const key of Object.keys(w.day)) if (key.startsWith('github::item') && key.includes(SHOP)) delete w.day[key]
    await later()
    expect(read(host).join(' ')).not.toContain(mine)
    expect(read(host, 'error')[0]).toBe('It is not there')
  })

  it('that fails for whoever is signed in now does not show what another one had', async () => {
    for (const code of ['offline', 'rate_limited', 'github_error', 'not_signed_in', 'bad_token']) {
      const w = world()
      await open('root', {}, w)
      expect(host.items('repos').length).toBeGreaterThan(5)
      const { HostError } = await import('@iii-dev/native-ui/testing')
      for (const fn of ['github::pending', 'github::item']) w.broken[fn] = new HostError(code, 'no')
      await later()
      expect(shown(host, 'error'), code).toBe(true)
      expect(host.findAll('repos'), code).toHaveLength(0)
      if (code !== 'bad_token') host.dispose()
    }
  })
})

describe('a merge that waits', () => {
  /** Two runs failed, and a check that ran elsewhere. */
  const three = (w: World): Json => {
    const item = itemOf(w, 482)
    const [one] = item.pull.checks
    item.pull.checks.push(
      { ...one, name: 'iPad', outcome: 'failed', run_id: 482002 },
      { ...one, name: 'iPad mini', outcome: 'cancelled', run_id: 482002 },
      { ...one, name: 'Desktop', outcome: 'failed', run_id: 482003 },
    )
    const broken = [
      { name: 'e2e phone', run_id: 482001 },
      { name: 'iPad', run_id: 482002 },
      { name: 'iPad mini', run_id: 482002 },
      { name: 'Desktop', run_id: 482003 },
    ]
    Object.assign(item.card.pr.checks, { failed: 3, cancelled: 1, broken, total: 8 })
    return item
  }
  it('runs again every run that failed, each once', async () => {
    const w = world()
    three(w)
    await open('item', { repo: SHOP, number: 482 }, w)
    await press('merge')
    expect(host.prop('merge-say', 'text')).toMatch(/^Not yet: e2e phone, iPad and 2 others failed\./)
    await press('merge-go')
    expect(called(host, 'github::run::rerun').map((p) => p.run_id)).toEqual([482001, 482002, 482003])
    expect(read(host, 'standing')[0]).toContain('e2e phone, iPad and Desktop run again.')
  })

  it('is over when all of them are, not when the first is', async () => {
    const w = world()
    const item = three(w)
    await open('item', { repo: SHOP, number: 482 }, w)
    await press('merge')
    await press('merge-go')
    item.read_at = new Date(NOW + 60 * SECOND).toISOString()
    item.pull.checks = item.pull.checks.map((c: Json) => (c.run_id === 482001 ? { ...c, outcome: 'passed' } : c))
    item.card.pr.checks.broken = item.card.pr.checks.broken.filter((b: Json) => b.run_id !== 482001)
    await later(61 * SECOND)
    expect(read(host, 'standing')[0]).toContain('run again.')
  })

  it('offers no branch of a fork for deletion', async () => {
    const w = world()
    Object.assign(itemOf(w, 477).pull, { merge_state: 'CLEAN', fork: true })
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('merge')
    expect(shown(host, 'drop-branch')).toBe(false)
    await press('merge-go')
    expect(called(host, 'github::pr::merge')[0]).not.toHaveProperty('delete_branch')
  })
})

describe('who has it', () => {
  it('keeps whom somebody else gave it to meanwhile, and Undo takes back only what was done', async () => {
    const w = world()
    const undo = { ui: { toast: (t: unknown) => (t as Json).action === 'Undo' } }
    await open('item', { repo: SHOP, number: 478 }, w, undo)
    await press('who')
    itemOf(w, 478).card.assignees.push({ login: 'theo', name: 'Theo', bot: false })
    await later(61 * SECOND)
    await host.toggle('who-leo')
    await press('picked')
    expect(called(host, 'github::issue::edit')).toEqual([
      { repo: SHOP, number: 478, add_assignees: ['leo'] },
      { repo: SHOP, number: 478, remove_assignees: ['leo'] },
    ])
    expect(itemOf(w, 478).card.assignees.map((p: Json) => p.login)).toEqual(['ana', 'theo'])
  })
})

describe('a repository that is not there', () => {
  const gone = (): World => {
    const w = world()
    w.day['github::pending {}'].repos.push({
      repo: 'acme/gone',
      open_prs: 0,
      open_issues: 0,
      items: [],
      problem: { code: 'not_found', message: 'Could not resolve to a Repository' },
    })
    return w
  }
  it('is said in its row, and the others are there', async () => {
    await open('root', {}, gone())
    const rows = host.items('repos') as Json[]
    expect(rows).toHaveLength(12)
    expect(rows.at(-1)).toMatchObject({ key: 'acme/gone', detail: 'Not there, or you can’t see it' })
    host.dispose()
    await open('root', {}, gone(), WIDE)
    expect((host.items('desk-list') as Json[]).at(-1)).toMatchObject({
      key: 'acme/gone',
      detail: 'Not there, or you can’t see it',
    })
  })

  it('leaves nobody sure that nothing waits', async () => {
    const w = gone()
    for (const n of [482, 477, 478]) leave(w, n)
    for (const n of [95, 96]) leave(w, n, 'acme/mailer')
    for (const n of [205, 212]) leave(w, n, BILL)
    await open('root', {}, w)
    expect(read(host, 'hero')).toEqual(['Nothing waits in what was read'])
    expect(read(host, 'hero-under')).toEqual(['acme/gone could not be read.'])
  })
})

describe('what is fetched and where links go', () => {
  it('a picture is kept on the device for who is signed in, a recording or a report for nobody', async () => {
    const w = world()
    const seen: Json[] = []
    const look = async (page: string, params: Json, options: Json = {}, steps: string[] = []) => {
      await open(page, params, w, options)
      for (const s of steps) await press(s)
      seen.push(...files(host))
      if (page !== 'picture') host.dispose()
    }
    const at = { repo: SHOP, number: 482 }
    await look('item', at, {}, ['tab-artifacts'])
    await look('artifact', { ...at, artifact: 1 })
    await look('artifact', { ...at, artifact: 2 })
    await look('artifact', { ...at, artifact: 1 }, WIDE)
    await look('picture', { ...at, artifact: 1, url: '' })
    expect(seen.length).toBeGreaterThan(15)
    const [pictures, others] = [seen.filter((f) => f.payload.login), seen.filter((f) => !f.payload.login)]
    expect([pictures.length > 10, others.length > 0]).toEqual([true, true])
    for (const f of pictures)
      expect(f).toMatchObject({ fn: 'github::pr::artifact-media', key: 'ana', payload: { login: 'ana' } })
    for (const f of others) expect(f).toEqual({ fn: 'github::pr::artifact-media', payload: expect.anything() })
  })

  it('an agent gets the address of the item, wherever its GitHub is', async () => {
    const w = world()
    itemOf(w, 482).card.url = 'https://git.acme.example/acme/shop/pull/482'
    await open('item', { repo: SHOP, number: 482, tab: 'checks' }, w)
    await press('to-agent')
    expect((host.chats[0] as Json).text).toContain('Where it is: https://git.acme.example/acme/shop/pull/482\n')
    expect((host.chats[0] as Json).text).not.toContain('github.com/acme')
    host.dispose()
    const one = only(205)
    const cards = one.day['github::pending {}'].repos.flatMap((r: Json) => r.items)
    cards[0].url = 'https://git.acme.example/acme/billing/issues/205'
    await open('next', {}, one)
    await press('now-agent')
    expect((host.chats[0] as Json).text).toContain('Where it is: https://git.acme.example/acme/billing/issues/205\n')
  })
})

describe('a page the app opens together with the first one', () => {
  // A link in the Chat puts a page over the root in one go, and a phone may mount the one it draws first.
  it.each([[['root', 'item']], [['item', 'root']]])('is the one in front, mounted as %j', async (order) => {
    host = await app(world())
    // One right after the other: the item is still being read when the second comes.
    await Promise.all(
      order.map((page) => host.mount(page, page === 'item' ? { repo: SHOP, number: 482, tab: 'files' } : {})),
    )
    await host.settle()
    await host.tick(600)
    expect(called(host, 'github::pr::files')).toHaveLength(1)
    expect(called(host, 'github::pr::artifacts')).toHaveLength(1)
  })
})
