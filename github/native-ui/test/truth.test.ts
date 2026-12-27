/**
 * What the app says is what happened: a merge that went another way, an issue
 * somebody else closed first, a run that failed again, a list GitHub did not
 * give whole. And what the person is writing stays through all of it.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { settle } from '../src/model/diff'
import { beginning, fitting, reuse } from '../src/model/much'
import { app, called, itemOf, type Json, NOW, pressed, read, SECOND, shown, WIDE, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const SHOP = 'acme/shop'
const PULL = { repo: SHOP, number: 482 }
const open = async (page: string, params: Json, w: World, options: Json = {}) => {
  host = await app(w, options)
  await host.mount(page, params)
  await host.settle()
}
const press = (tag: string) => pressed(host, tag)
const said = () => host.toasts.map((t) => t.text)
/** A pull request that can go in, as it was when its page was read. */
async function ready(change: (item: Json) => void = () => {}, options: Json = {}) {
  const w = world()
  const item = itemOf(w, 477)
  item.pull.merge_state = 'CLEAN'
  change(item)
  await open('item', { repo: SHOP, number: 477 }, w, options)
  await press('merge')
  return item
}

describe('a yes to a pull request', () => {
  it('that somebody merged meanwhile is not told as done', async () => {
    const item = await ready()
    item.card.state = 'MERGED'
    await press('merge-go')
    expect(host.toasts).toMatchObject([{ text: '#477 was in already', kind: 'info' }])
    expect(shown(host, 'revert')).toBe(true)
  })

  it('that GitHub refuses stays open, and says why', async () => {
    const item = await ready()
    item.pull.merge_state = 'BLOCKED'
    await press('merge-go')
    expect(host.toasts).toMatchObject([{ kind: 'error' }])
    expect(said()[0]).toMatch(/^Couldn’t merge #477: .*the base branch policy prohibits the merge\.$/)
    expect(host.prop('merge-sheet', 'open')).toBe(true)
  })

  it('that somebody closed, or pushed to, is not in', async () => {
    let item = await ready()
    item.card.state = 'CLOSED'
    await press('merge-go')
    expect(said()[0]).toContain('Pull Request is closed')
    host.dispose()
    item = await ready()
    item.card.pr.head_sha = '0'.repeat(40)
    await press('merge-go')
    expect(said()[0]).toContain('Somebody pushed since you looked. Nothing was sent')
  })

  it('that went in, but whose branch could not be deleted, is in', async () => {
    let item: Json = {}
    const calls = {
      'github::pr::merge': () => {
        item.card.state = 'MERGED'
        throw new HostError('github_error', 'failed to delete remote branch: HTTP 403')
      },
    }
    item = await ready(undefined, { calls })
    await press('merge-go')
    expect(said()).toEqual(['#477 is in, but not all of it was done: failed to delete remote branch: HTTP 403'])
  })

  it('to a branch with a queue goes in the queue, and is not offered again', async () => {
    await ready((item) => {
      item.pull.queue = true
    })
    expect(shown(host, 'drop-branch')).toBe(false)
    await press('merge-go')
    expect(called(host, 'github::pr::merge')[0]).not.toHaveProperty('delete_branch')
    expect(said()).toEqual(['#477 is in the queue of main'])
    expect(read(host, 'standing')[0]).toContain('It waits its turn in the queue of main.')
    expect(shown(host, 'merge')).toBe(false)
  })

  it('that was to wait and went in at once is in, with nothing to undo nor to run', async () => {
    const w = world()
    await open('item', PULL, w)
    await press('merge')
    itemOf(w, 482).pull.merge_state = 'CLEAN'
    await press('merge-go')
    expect(host.toasts).toMatchObject([{ text: '#482 is in', kind: 'success' }])
    expect(host.toasts[0]).not.toHaveProperty('action', 'Undo')
    expect(called(host, 'github::run::rerun')).toEqual([])
  })

  it('whose end could not be read says so', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('merge')
    w.broken['github::item'] = new HostError('offline', 'no route')
    await press('merge-go')
    expect(said()).toEqual(['Sent, but whether #477 is in could not be read'])
  })
})

describe('an issue', () => {
  it('somebody closed first keeps the words that did not get there', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 478 }, w)
    await press('close')
    await host.type('last-words', 'It is the warehouse.')
    itemOf(w, 478).card.state = 'CLOSED'
    await pressed(host, 'close-go')
    await host.tick(10)
    expect(said()).toHaveLength(1)
    expect(said()[0]).toMatch(/^Nothing to do: Issue acme\/shop#478 .* is already closed\. Your comment was not sent$/)
    expect(host.prop('last-words', 'value')).toBe('It is the warehouse.')
  })

  it('a write that took too long may be there', async () => {
    const w = world({ broken: { 'github::issue::comment': new HostError('timeout', 'no answer in 60 s') } })
    await open('item', { repo: SHOP, number: 478 }, w)
    await host.type('comment', 'Seen.')
    await press('comment-send')
    expect(said()).toEqual(['GitHub took too long to comment on #478. See whether it is there before you do it again'])
    expect(host.prop('comment', 'value')).toBe('Seen.')
  })

  it('so may one that GitHub gave no answer to', async () => {
    const lost = new HostError('unavailable', 'unavailable: gh: HTTP 502. It may have happened or not')
    const w = world({ broken: { 'github::issue::comment': lost } })
    await open('item', { repo: SHOP, number: 478 }, w)
    await host.type('comment', 'Seen.')
    await press('comment-send')
    expect(said()).toEqual([
      'GitHub gave no answer when it was to comment on #478. See whether it is there before you do it again',
    ])
    expect(host.prop('comment', 'value')).toBe('Seen.')
  })
})

describe('a run asked for again', () => {
  const at = (ms: number) => new Date(NOW + ms).toISOString()
  // The engine's computer is two hours behind this phone: only its own times are compared.
  const HOURS = -2 * 3_600_000
  async function asked() {
    const w = world()
    const item = itemOf(w, 482)
    item.read_at = at(HOURS)
    await open('item', PULL, w)
    await press('tab-checks')
    await press('run-again')
    return item
  }
  const later = async (item: Json, ms: number) => {
    item.read_at = at(HOURS + ms)
    await host.tick(ms)
    await host.settle()
  }

  it('still shows the old failure for a while, and that is not a new one', async () => {
    const item = await asked()
    await later(item, 25 * SECOND)
    expect(read(host, 'standing')[0]).toContain('e2e phone runs again.')
    item.pull.checks.find((c: Json) => c.run_id === 482001 && c.outcome === 'failed').completed_at = at(
      HOURS + 40 * SECOND,
    )
    await later(item, 60 * SECOND)
    expect(read(host, 'standing')[0]).toContain('1 of 5 checks failed.')
  })

  it('that GitHub never starts is not told as a failure', async () => {
    const w = world()
    const item = itemOf(w, 482)
    item.read_at = at(HOURS)
    await open('root', {}, w)
    await pressed(host, 'run-again')
    for (const s of [30, 60, 90, 120, 150, 180]) {
      item.read_at = at(HOURS + s * SECOND)
      await host.tick(30 * SECOND)
    }
    expect(read(host, 'again')[0]).toBe('GitHub shows no new run of e2e phone on #482')
  })
})

describe('a list that is not whole', () => {
  const empty = (change: Json = {}) => {
    const w = world()
    const p = w.day['github::pending {}']
    for (const r of p.repos) r.items = []
    Object.assign(p, { order: [] }, change)
    return w
  }
  const SAML = { code: 'saml', message: 'Resource protected by organization SAML enforcement.' }
  const LATE = { code: 'rate_limited', message: 'API rate limit exceeded' }
  const CASES: [string, Json, string, RegExp][] = [
    ['cut', { left_out: 4 }, 'Nothing waits in what was read', /4 more open ones were not looked at\./],
    ['kept back', { problems: [SAML] }, 'Nothing waits in what was read', /GitHub kept some of it back\./],
    ['old', { late: LATE }, 'Nothing waited at the last look', /GitHub asks to wait, so there may be more now\./],
    ['whole', {}, 'Nothing waits for you', /New ones show here\./],
  ]

  it.each(CASES)('%s: every page says what it knows', async (_, change, title, detail) => {
    await open('root', {}, empty(change))
    expect(read(host, 'hero')).toEqual([title])
    expect(read(host, 'hero-under')[0]).toMatch(detail)
    host.dispose()
    await open('next', {}, empty(change))
    expect(read(host, 'all-done')[0]).toBe(title)
    expect(read(host, 'all-done')[1]).toMatch(detail)
    host.dispose()
    await open('root', {}, empty(change), WIDE)
    expect(read(host, 'empty').slice(0, 1)).toEqual([title])
  })

  it.each(CASES.slice(0, 3))('%s: no widget is calm about it', async (_, change) => {
    for (const id of ['waiting', 'stopped', 'next', 'built', 'repositories']) {
      host = await app(empty(change))
      await host.mountWidget(
        id,
        {},
        { size: id === 'repositories' ? 'L' : id === 'waiting' ? 'S' : 'M', w: 358, h: 171 },
      )
      await host.settle()
      const all = [
        ...read(host, { type: 'Widget' }),
        ...host.findAll({ type: 'List' }).flatMap((l) => (l.items as Json[]).map((r) => r.why)),
      ].join(' | ')
      expect(all, id).not.toMatch(/Nothing waits for you|Nothing is stopped|waits for you$|quiet|No pull request waits/)
      if (id !== 'repositories') host.dispose()
    }
  })

  it('a widget says since when it has nothing newer', async () => {
    const w = world()
    w.day['github::pending {}'].late = LATE
    host = await app(w)
    await host.mountWidget('waiting', {}, { size: 'S', w: 171, h: 171 })
    await host.settle()
    expect(read(host, 'widget-late')).toEqual(['GitHub asks to wait'])
  })

  it('one that has some says how many were not looked at', async () => {
    const w = world()
    w.day['github::pending {}'].left_out = 12
    await open('root', {}, w)
    expect(read(host, 'hero-under')).toEqual(['in 3 repositories. 12 more open ones were not looked at.'])
  })

  it('checks that GitHub kept back may be there', async () => {
    const w = world()
    Object.assign(itemOf(w, 482), {
      problems: [{ code: 'forbidden', message: 'Resource not accessible' }],
    }).pull.checks = []
    await open('item', { ...PULL, tab: 'checks' }, w)
    expect(read(host, 'no-checks')[1]).toContain('so there may be some')
  })

  it('a release and the agents name the repositories that were looked at', async () => {
    const w = world()
    for (const key of Object.keys(w.day)) if (key.startsWith('github::repo::overview')) w.day[key].milestones = []
    host = await app(w)
    await host.mountWidget('release', {}, { size: 'M', w: 358, h: 171 })
    await host.settle()
    expect(read(host, 'release-none')[0]).toBe('No milestone is open in shop, mailer and billing')
    host.dispose()
    host = await app(world({ broken: { 'github::repo::overview': new HostError('offline', 'no route') } }))
    await host.mountWidget('release', {}, { size: 'M', w: 358, h: 171 })
    await host.settle()
    expect(read(host, 'release-none')[0]).toBe('shop, mailer and billing could not be read')
  })
})

describe('what the person is writing', () => {
  it('in a thread stays when somebody answers there meanwhile', async () => {
    const w = world()
    await open('item', { ...PULL, tab: 'talk' }, w)
    await press('answer-9008')
    await host.type('thread-answer', 'Then it is')
    const entry = itemOf(w, 482).talk.find((e: Json) => e.threads?.length)
    entry.threads[0].comments.push({ ...entry.threads[0].comments[0], id: 9999, body: 'One more thing.' })
    await host.tick(61 * SECOND)
    await host.settle()
    expect(read(host).join(' ')).toContain('One more thing.')
    expect(host.prop('thread-answer', 'value')).toBe('Then it is')
  })

  it('about a line stays on the file they read, and goes to its commit', async () => {
    const w = world()
    const files = w.day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}']
    const read1 = files.head_sha
    await open('file', { ...PULL, path: 'inventory/src/sync.ts' }, w)
    await host.select('lines-15', 2)
    await host.settle()
    await host.type('line', 'Why not keep the words?')
    files.head_sha = 'f'.repeat(40)
    files.files.find((f: Json) => f.path === 'inventory/src/sync.ts').patch = '@@ -1,1 +1,2 @@\n+another\n line'
    await host.tick(61 * SECOND)
    await host.settle()
    expect(host.prop('line', 'value')).toBe('Why not keep the words?')
    await press('line-send')
    expect(called(host, 'github::pr::review')[0]).toMatchObject({
      commit_sha: read1,
      comments: [{ line: 44, side: 'LEFT' }],
    })
  })

  it('a review’s comments follow their lines through a push, and one whose line is gone is not sent elsewhere', () => {
    const draft = (line: number, text: string) =>
      ({ path: 'a.ts', side: 'RIGHT', line, text, body: 'b', sha: 'old' }) as const
    const patch = '@@ -1,2 +1,4 @@\n+first\n+ask()\n line\n+ask()'
    const now = settle([draft(3, '+ask()'), draft(1, '+gone()')], 'new', () => patch)
    expect(now.at).toEqual([{ path: 'a.ts', side: 'RIGHT', line: 2, body: 'b' }])
    expect(now.lost.map((d) => d.text)).toEqual(['+gone()'])
    expect(settle([draft(1, '+gone()')], 'old', () => null).at).toHaveLength(1)
  })
})

describe('much of it', () => {
  it('a long comment shows how it begins, and the rest when asked', async () => {
    const w = world()
    const entry = itemOf(w, 482).talk.find((e: Json) => e.kind === 'comment')
    entry.body = `${'A paragraph of some length.\n\n'.repeat(400)}The end.`
    await open('item', { ...PULL, tab: 'talk' }, w)
    expect(read(host, 'talk').join(' ')).not.toContain('The end.')
    await press('more-text')
    expect(read(host, 'talk').join(' ')).not.toContain('The end.')
    await press('more-text')
    expect(read(host, 'talk').join(' ')).toContain('The end.')
    expect(shown(host, 'more-text')).toBe(false)
    expect(shown(host, 'rest-of-text')).toBe(false)
  })

  it('a text that the worker cut says that it goes on, wherever it stands', async () => {
    const w = world()
    const url = itemOf(w, 482).card.url
    itemOf(w, 482).cut = true
    await open('item', PULL, w)
    expect(read(host, 'rest-of-text')).toEqual(['The rest is on GitHub'])
    await press('rest-of-text')
    expect(host.opened).toEqual([url])
    host.dispose()
    itemOf(w, 482).cut = false
    itemOf(w, 482).talk.find((e: Json) => e.kind === 'comment').cut = true
    await open('item', { ...PULL, tab: 'talk' }, w)
    expect(host.findAll('rest-of-text')).toHaveLength(1)
    host.dispose()
    w.day['github::pr::artifact {"artifact":1,"number":482,"repo":"acme/shop"}'].cut = true
    await open('artifact', { ...PULL, artifact: 1 }, w)
    expect(host.findAll('rest-of-text')).toHaveLength(1)
  })

  it('every press for more brings more, also when a lot was said on one line', async () => {
    const w = world()
    const files = w.day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}']
    const [thread] = files.threads
    const say = (id: number) => ({ ...thread.comments[0], id, body: `${id} ${'word '.repeat(790)}` })
    files.threads = [
      ...Array.from({ length: 20 }, (_, i) => ({ ...thread, comment_id: i + 1, line: 41, comments: [say(i + 1)] })),
      { ...thread, comment_id: 99, line: 43, comments: Array.from({ length: 30 }, (_, i) => say(100 + i)) },
    ]
    await open('file', { ...PULL, path: 'inventory/src/sync.ts' }, w)
    const there = () => new Set(read(host, 'changes').flatMap((t) => /^(\d+) word/.exec(t)?.[1] ?? []))
    let was = there().size
    for (const tag of [
      'more-lines',
      'more-lines',
      'more-of-it',
      'more-of-it',
      'more-of-it',
      'whole-thread',
      'more-of-it',
    ]) {
      const [button] = host.findAll(tag)
      if (!button) continue
      await host.press(button.id)
      await host.settle()
      expect(there().size, tag).toBeGreaterThan(was)
      // Never a whole talk at once.
      expect(there().size - was, tag).toBeLessThan(10)
      was = there().size
    }
    expect(there().size).toBeGreaterThanOrEqual(30)
  })

  it('the last of many files opens with the ones around it, and the rest is a press away', async () => {
    const w = world()
    const files = w.day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}']
    const [file] = files.files
    files.files = Array.from({ length: 300 }, (_, i) => ({ ...file, path: `src/f${i}.ts` }))
    files.total = 300
    await open('file', { ...PULL, path: 'src/f299.ts' }, w, WIDE)
    const names = () => host.findAll({ type: 'ListRow' }).map((n) => String(n.props?.testTag))
    expect(names().at(0)).toBe('file-src/f289.ts')
    expect(names().at(-1)).toBe('file-src/f299.ts')
    await press('before-it')
    expect(names().at(0)).toBe('file-src/f239.ts')
  })

  it('parts, beginnings and what stays the same', () => {
    expect(fitting([5, 5, 5], (n) => n, 10)).toBe(2)
    expect(fitting([50], (n) => n, 10)).toBe(1)
    expect(fitting([], () => 1)).toBe(0)
    expect(beginning('short')).toBe('short')
    expect(beginning(`${'a'.repeat(60)}\n\n${'b'.repeat(60)}`, 100)).toBe('a'.repeat(60))
    expect(beginning('x'.repeat(300), 100)).toHaveLength(100)
    const was = {
      at: 1,
      all: [
        { id: 1, t: 'a' },
        { id: 2, t: 'b' },
      ],
    }
    const now = reuse(was, {
      at: 2,
      all: [
        { id: 3, t: 'c' },
        { id: 1, t: 'a' },
        { id: 2, t: 'B' },
      ],
    })
    expect(now).toEqual({
      at: 2,
      all: [
        { id: 3, t: 'c' },
        { id: 1, t: 'a' },
        { id: 2, t: 'B' },
      ],
    })
    expect(now.all[1]).toBe(was.all[0])
    expect(reuse(was, JSON.parse(JSON.stringify(was)))).toBe(was)
    expect(reuse<unknown>([1, 2], [1, 2, 3])).toEqual([1, 2, 3])
    expect(reuse<unknown>({ a: null }, { a: [] })).toEqual({ a: [] })
  })
})

describe('a picture in a text', () => {
  it.each([
    [390, 844, 380],
    [411, 923, 459],
    [360, 640, 300],
  ])('on a phone of %i by %i stands whole with its caption over the foot', async (width, height, most) => {
    host = await app(world(), { env: { width, height } })
    await host.mount('artifact', { ...PULL, artifact: 1 })
    await host.settle()
    const first = host.findAll({ type: 'Image' })[0].props as Json
    expect(first.height).toBeLessThanOrEqual(most)
    // In its own shape, and no wider than its stage.
    expect(Math.abs(first.width / first.height - 390 / 844)).toBeLessThan(0.01)
    expect(first.width).toBeLessThanOrEqual(width - 66)
  })
})
