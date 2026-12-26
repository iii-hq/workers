/**
 * What decides about a commit is on only when all that the page shows of it
 * is of it, and was read. An answer that ends late touches nothing that came
 * in front meanwhile, and what is written belongs to whoever wrote it.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  app,
  called,
  itemOf,
  type Json,
  keyFor,
  MINUTE,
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
const FILES = 'github::pr::files'
const ITEM = 'github::item'
const REVIEW = 'github::pr::review'
const MERGE = 'github::pr::merge'
const copy = (v: unknown) => JSON.parse(JSON.stringify(v))
const filesOf = (w: World, number: number, repo = SHOP): Json =>
  w.day[`${FILES} {"number":${number},"patches":true,"repo":"${repo}"}`]

/** GitHub takes its time over a function from `hold` to `go`. */
const slowly = (fn: string) => {
  let on = false
  const waiting: (() => void)[] = []
  return {
    hold: () => {
      on = true
    },
    go: async () => {
      on = false
      for (const answer of waiting.splice(0)) answer()
      await new Promise((ok) => setTimeout(ok, 5))
      await host.settle()
    },
    calls: (answer: (p: Json) => unknown) => ({
      [fn]: (p: Json) => (on ? new Promise((ok) => waiting.push(() => ok(answer(p)))) : answer(p)),
    }),
  }
}
const reads = (w: World, fn: string) => (p: Json) => {
  if (w.broken[fn]) throw w.broken[fn]
  return copy(w.day[keyFor(fn, p)])
}
const open = async (page: string, params: Json, w: World, options: Json = {}) => {
  host = await app(w, options)
  await host.mount(page, params)
  await host.settle()
  await host.tick(600)
}
const press = (tag: string) => pressed(host, tag)
const later = async (ms = 3 * MINUTE) => {
  await host.tick(ms)
  await host.settle()
  await host.tick(600)
}
/** Until the page says that somebody pushed: GitHub is still at the rest of it then. */
const until = async (tag: string) => {
  for (let i = 0; i < 300 && !shown(host, tag); i++) await host.tick(SECOND)
  expect(shown(host, tag), tag).toBe(true)
  await host.tick(600)
}
const reviews = () => called(host, REVIEW).map((p) => [p.number, p.event, p.commit_sha])
const headOf = (w: World, number: number, repo = SHOP): string => itemOf(w, number, repo).card.pr.head_sha
const on = (tag: string) =>
  shown(host, tag) && host.prop(tag, 'enabled') !== false && host.prop(tag, 'loading') !== true
/** Somebody pushes, and what the files say changes with it. */
const rewrite = (w: World, number: number, repo = SHOP): string => {
  const newest = push(w, number, ['Another footer'], repo)
  filesOf(w, number, repo).files[0].patch = '@@ -1,1 +1,1 @@\n-old words\n+rm -rf everything'
  return newest
}
const all = () => JSON.stringify(host.tree())

describe('a patch of another commit', () => {
  it('is not shown to who comes back to a card, and nothing is approved until the new one is there', async () => {
    const w = only(212, 95)
    const files = slowly(FILES)
    await open('next', {}, w, { calls: files.calls(reads(w, FILES)) })
    expect(shown(host, 'all-of-it')).toBe(true)
    await press('later')
    const newest = rewrite(w, 212, BILL)
    files.hold()
    await later()
    await press('then-212')
    await host.tick(600)
    expect(shown(host, 'all-of-it')).toBe(false)
    expect(read(host, 'missing')).toContain('Reading the new version')
    for (const tag of ['now-approve', 'now-ask']) expect(on(tag), tag).toBe(false)
    await host.emit('now-approve', 'press')
    await files.go()
    expect(all()).toContain('rm -rf everything')
    expect(shown(host, 'missing')).toBe(false)
    await press('now-approve')
    expect(reviews()).toEqual([[212, 'approve', newest]])
  })

  it('goes away with “I saw it”, and the yes waits for the new one', async () => {
    const w = only(212, 95)
    const files = slowly(FILES)
    await open('next', {}, w, { calls: files.calls(reads(w, FILES)) })
    const newest = rewrite(w, 212, BILL)
    files.hold()
    await until('moved')
    await press('seen-it')
    await host.tick(600)
    expect(shown(host, 'all-of-it')).toBe(false)
    expect(on('now-approve')).toBe(false)
    expect(read(host, 'missing')).toContain('Reading the new version')
    await files.go()
    await press('now-approve')
    expect(reviews()).toEqual([[212, 'approve', newest]])
  })

  it('is not all there is to say when the new one can’t be read', async () => {
    const w = only(212, 95)
    await open('next', {}, w)
    const newest = rewrite(w, 212, BILL)
    w.broken[FILES] = new HostError('github_error', 'no')
    await later()
    await press('seen-it')
    await host.tick(600)
    expect(shown(host, 'all-of-it')).toBe(false)
    expect(on('now-approve')).toBe(false)
    expect(read(host, 'missing')).toEqual(['The files couldn’t be read.', 'Try again'])
    delete w.broken[FILES]
    await press('read-again')
    await press('now-approve')
    expect(reviews()).toEqual([[212, 'approve', newest]])
  })

  it('is seen by nobody while the new commits can’t be read', async () => {
    for (const page of ['next', 'root']) {
      const w = only(212, 95)
      await open(page, {}, w)
      if (page === 'root') await host.itemPress('repos', 'acme/billing#212')
      const yes = page === 'root' ? 'peek-do' : 'now-approve'
      const newest = rewrite(w, 212, BILL)
      w.broken[ITEM] = new HostError('github_error', 'no')
      await later()
      expect(shown(host, 'moved'), page).toBe(true)
      expect(on('seen-it'), page).toBe(false)
      await host.emit('seen-it', 'press')
      await host.tick(600)
      expect(on(yes), page).toBe(false)
      expect(read(host, 'moved')).toContain('The new commits couldn’t be read.')
      delete w.broken[ITEM]
      await press('read-again')
      expect(read(host, 'moved')).toContain('Another footer')
      await press('seen-it')
      await press(yes)
      expect(reviews()).toEqual([[212, 'approve', newest]])
      if (page === 'next') host.dispose()
    }
  })

  it('is as little to say yes to as a picture of one', async () => {
    const w = only(482, 95)
    const made = slowly('github::pr::artifacts')
    const at = { repo: SHOP, number: 482 }
    await open('artifact', { ...at, artifact: 1 }, w, { ...WIDE, calls: made.calls(reads(w, 'github::pr::artifacts')) })
    expect(on('approve')).toBe(true)
    await host.unmount(1)
    const newest = push(w, 482, ['Another button'])
    w.day[`github::pr::artifacts {"number":482,"repo":"${SHOP}"}`].head_sha = newest
    // The page of the pull request hears of it, and the pictures are still the ones from before.
    made.hold()
    await host.mount('item', at)
    await host.tick(2 * MINUTE)
    await host.mount('artifact', { ...at, artifact: 1 })
    await host.tick(600)
    const mine = () => host.findAll('approve').at(-1)
    expect(mine()?.props?.enabled).toBe(false)
    await made.go()
    await host.tick(600)
    expect(mine()?.props?.enabled).not.toBe(false)
  })

  it('beside the text of a wide page, or on the page of its files, holds the answers', async () => {
    for (const [page, params, yes] of [
      ['root', {}, ['approve', 'ask', 'merge']],
      ['file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, ['review-yes']],
      ['item', { repo: SHOP, number: 482, tab: 'files' }, ['approve', 'ask', 'merge']],
    ] as const) {
      const w = only(482, 95)
      const files = slowly(FILES)
      await open(page, params, w, { ...(page === 'item' ? {} : WIDE), calls: files.calls(reads(w, FILES)) })
      for (const tag of yes) expect(on(tag), `${page} ${tag}`).toBe(true)
      rewrite(w, 482)
      files.hold()
      await until('moved')
      await press('seen-it')
      await host.tick(600)
      expect(read(host, 'missing'), page).toContain('Reading the new version')
      for (const tag of yes) expect(on(tag), `${page} ${tag}`).toBe(false)
      if (page !== 'item') {
        await host.shortcut('a')
        if (page === 'root') await host.shortcut('m')
        await host.settle()
      }
      expect(host.dialogs).toEqual([])
      expect(host.findAll('merge-sheet').some((s) => s.props?.open)).toBe(false)
      await files.go()
      await host.tick(600)
      for (const tag of yes) expect(on(tag), `${page} ${tag}`).toBe(true)
      if (page !== 'item') host.dispose()
    }
  })
})

describe('somebody pushed, and', () => {
  const moved = async (page: string, params: Json, w = only(482, 95)) => {
    await open(page, params, w, WIDE)
    return w
  }
  it('no key answers for what nobody saw', async () => {
    const w = await moved('root', {})
    push(w, 482, ['Never wait'])
    await later()
    expect(shown(host, 'moved')).toBe(true)
    for (const key of ['a', 'm']) {
      await host.shortcut(key)
      await host.settle()
      expect(host.dialogs, key).toEqual([])
      expect(!!host.prop('merge-sheet', 'open'), key).toBe(false)
    }
    // And they do once it was seen.
    await press('seen-it')
    await host.shortcut('m')
    expect(host.prop('merge-sheet', 'open')).toBe(true)
  })

  it('nothing in the queue goes in once its checks pass', async () => {
    const w = only(482, 95)
    await open('next', {}, w)
    await press('now-again')
    await host.tick(600)
    expect(on('now-merge')).toBe(true)
    push(w, 482, ['Never wait'])
    await until('moved')
    expect(on('now-merge')).toBe(false)
    await host.emit('now-merge', 'press')
    await host.settle()
    expect(!!host.prop('merge-sheet', 'open')).toBe(false)
  })

  it('the queue has it already, and merges nothing while the checks on screen are of the one before', async () => {
    const w = only(482, 95)
    const before = headOf(w, 482)
    const newest = push(w, 482, ['Never wait'])
    for (const r of w.day['github::pending {}'].repos)
      for (const c of r.items) if (c.number === 482) c.waits = { ...c.waits, reason: 'ready' }
    // The worker lends the item as it was.
    itemOf(w, 482).card.pr.head_sha = before
    itemOf(w, 482).read_at = new Date(Date.parse(itemOf(w, 482).read_at) - 5 * MINUTE).toISOString()
    await open('next', {}, w)
    expect(shown(host, 'now-merge')).toBe(true)
    expect(on('now-merge')).toBe(false)
    expect(read(host, 'missing')).toEqual(['GitHub still answers with the version before.', 'Try again'])
    await host.emit('now-merge', 'press')
    await host.settle()
    expect(!!host.prop('merge-sheet', 'open')).toBe(false)
    itemOf(w, 482).card.pr.head_sha = newest
    await press('read-again')
    await host.tick(600)
    expect(on('now-merge')).toBe(true)
  })

  it('the page of its artifacts approves by no key and by no tap', async () => {
    const w = await moved('artifact', { repo: SHOP, number: 482, artifact: 1 })
    expect(on('approve')).toBe(true)
    push(w, 482, ['Never wait'])
    await later()
    expect(on('approve')).toBe(false)
    await host.shortcut('a')
    await host.emit(host.findAll('approve').at(-1)?.id as number, 'press')
    await host.settle()
    expect([host.dialogs, reviews()]).toEqual([[], []])
  })

  it('the page of its files asks for no changes', async () => {
    const w = await moved('file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' })
    await host.type('note', 'Not like this')
    await host.tick(600)
    expect(on('review-no')).toBe(true)
    push(w, 482, ['Never wait'])
    await later()
    expect(on('review-no')).toBe(false)
    await host.emit('review-no', 'press')
    await host.shortcut('a')
    await host.settle()
    expect([host.dialogs, reviews()]).toEqual([[], []])
    await press('seen-it')
    await press('review-no')
    expect(reviews()).toEqual([[482, 'request-changes', headOf(w, 482)]])
  })

  it('a sheet that asks for changes waits like the page under it', async () => {
    const w = await moved('root', {})
    await press('ask')
    await host.type('ask-text', 'Not like this')
    push(w, 482, ['Never wait'])
    await later()
    expect(on('ask-send')).toBe(false)
    await host.emit('ask-send', 'press')
    await host.settle()
    expect(reviews()).toEqual([])
    await host.press(host.findAll('seen-it').at(-1)?.id as number)
    await press('ask-send')
    expect(reviews()).toEqual([[482, 'request-changes', headOf(w, 482)]])
  })
})

describe('an answer that ends late', () => {
  /** The write, and then the reading of what became of it. */
  const slow = async (w: World, page: string, params: Json, options: Json = {}) => {
    const review = slowly(REVIEW)
    await open(page, params, w, {
      ...options,
      calls: review.calls((p) => {
        const card = itemOf(w, p.number, p.repo).card
        itemOf(w, p.number, p.repo).pull.my_review = { id: 900, approved: p.event === 'approve', older: false }
        card.waits = null
        for (const r of w.day['github::pending {}'].repos)
          r.items = r.items.filter((c: Json) => c.number !== p.number || c.repo !== p.repo)
        return { output: '' }
      }),
    })
    return review
  }

  it('leaves the card that is in front by then', async () => {
    const w = only(477, 212, 95)
    const review = await slow(w, 'next', {})
    review.hold()
    await press('now-approve')
    await press('then-95')
    await host.type('now-answer', 'Yes, but')
    await review.go()
    expect(shown(host, 'now-95')).toBe(true)
    expect(host.prop('now-answer', 'value')).toBe('Yes, but')
    expect(host.toasts.at(-1)?.text).toBe('You approved #477')
    expect(shown(host, 'then-477')).toBe(false)
    expect(read(host, 'just-now').join(' ')).toContain('You approved')
  })

  it('closes no sheet that was opened since', async () => {
    const w = only(212, 95)
    const review = await slow(w, 'root', {})
    review.hold()
    await host.itemPress('repos', 'acme/billing#212')
    await press('peek-do')
    await host.emit('peek', 'dismiss')
    await host.itemPress('repos', 'acme/mailer#95')
    await host.settle()
    await review.go()
    expect(host.prop('peek', 'open')).toBe(true)
    expect(host.prop('peek', 'title')).toBe('acme/mailer #95')
    expect(host.toasts.at(-1)?.text).toBe('You approved #212')
  })

  it('that asked for changes leaves the merge sheet open', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    const review = await slow(w, 'item', { repo: SHOP, number: 477 })
    review.hold()
    await press('ask')
    await host.type('ask-text', 'Smaller, please')
    await press('ask-send')
    await host.emit('ask-sheet', 'dismiss')
    await press('merge')
    await review.go()
    expect(host.prop('merge-sheet', 'open')).toBe(true)
    expect(host.toasts.at(-1)?.text).toBe('You asked for changes on #477')
  })

  it('that merged leaves the sheet for changes open', async () => {
    const w = world()
    itemOf(w, 477).pull.merge_state = 'CLEAN'
    const merge = slowly(MERGE)
    await open('item', { repo: SHOP, number: 477 }, w, { calls: merge.calls(() => ({ output: '' })) })
    merge.hold()
    await press('merge')
    await press('merge-go')
    await host.emit('merge-sheet', 'dismiss')
    await press('ask')
    await merge.go()
    expect(host.prop('ask-sheet', 'open')).toBe(true)
    expect(host.toasts.at(-1)?.text).toBe('GitHub took it, but #477 is not in yet')
  })

  it('of an issue leaves what was opened since', async () => {
    const close = slowly('github::issue::close')
    await open('item', { repo: SHOP, number: 478 }, world(), { calls: close.calls(() => ({ output: '' })) })
    close.hold()
    await press('close')
    await press('close-go')
    await host.emit('close-sheet', 'dismiss')
    await press('close')
    await host.type('last-words', 'One more thing')
    await close.go()
    expect(host.prop('close-sheet', 'open')).toBe(true)
    expect(host.prop('last-words', 'value')).toBe('One more thing')
    host.dispose()

    const create = slowly('github::issue::create')
    await open('repo', { repo: SHOP }, world(), {
      calls: create.calls(() => ({ output: 'https://github.com/acme/shop/issues/500' })),
    })
    create.hold()
    await press('new-issue')
    await host.type('issue-title', 'The first')
    await press('create-issue')
    await host.emit('writing', 'dismiss')
    await press('new-issue')
    await host.type('issue-title', 'The second')
    await create.go()
    expect(host.prop('writing', 'open')).toBe(true)
    expect(host.prop('issue-title', 'value')).toBe('The second')
  })

  it('takes away what went, and not what was written since', async () => {
    const w = only(482, 95)
    const review = await slow(w, 'file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, WIDE)
    const write = async (line: number, text: string) => {
      await host.emit('lines-0', 'select', [line])
      await host.type('line', text)
      await press('line-send')
    }
    await write(3, 'Why three?')
    await host.type('note', 'Mostly fine')
    review.hold()
    await press('review-no')
    await write(6, 'And this one?')
    await host.type('note', 'Mostly fine, but')
    await review.go()
    expect(read(host, 'review')).toContain('And this one?')
    expect(read(host, 'review')).not.toContain('Why three?')
    expect(host.prop('note', 'value')).toBe('Mostly fine, but')
  })

  it('closes its own', async () => {
    const w = only(212, 95)
    const review = await slow(w, 'root', {})
    review.hold()
    await host.itemPress('repos', 'acme/billing#212')
    await press('peek-do')
    await review.go()
    expect(host.prop('peek', 'open')).toBe(false)
  })
})

describe('the branch it goes into', () => {
  const merges = () => called(host, MERGE).map((p) => [p.head_sha, p.base])
  it('is held as the commit is: another one stops the merge until it was seen', async () => {
    const w = world()
    Object.assign(itemOf(w, 477).pull, { merge_state: 'CLEAN' })
    await open('item', { repo: SHOP, number: 477 }, w)
    const head = headOf(w, 477)
    await press('merge')
    await host.tick(600)
    expect(on('merge-go')).toBe(true)
    itemOf(w, 477).pull.base = 'production'
    // Under the finger: the page has just heard of it.
    for (let i = 0; i < 6000 && !read(host, 'merge-sheet').includes('Now into production'); i++) await host.tick(50)
    expect(host.prop('merge-sheet', 'title')).toBe('Merge acme/shop#477 into production')
    await host.emit('merge-go', 'press')
    await host.tick(600)
    expect(on('merge-go')).toBe(false)
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(false)
    expect(merges()).toEqual([])
    await host.press(host.findAll('seen-it').at(-1)?.id as number)
    await host.settle()
    // It decides about something else now: the next tap may still be for what it was.
    await host.emit('merge-go', 'press')
    await host.settle()
    expect(merges()).toEqual([])
    await host.tick(500)
    await press('merge-go')
    expect(merges()).toEqual([[head, 'production']])
  })

  it.each([
    ['small, with its lines', 212, BILL],
    ['large, by its numbers', 477, SHOP],
  ])('is held in the queue too, of a change that is %s', async (_, number, repo) => {
    const w = only(number, 95)
    await open('next', {}, w)
    expect(on('now-approve')).toBe(true)
    itemOf(w, number, repo).pull.base = 'production'
    await until('moved')
    expect(read(host, 'moved')).toEqual(['Now into production', 'I saw it'])
    expect(on('now-approve')).toBe(false)
    await press('seen-it')
    await host.tick(600)
    await press('now-approve')
    expect(reviews()).toEqual([[number, 'approve', headOf(w, number, repo)]])
  })

  it('is held in the sheet over a list as well', async () => {
    const w = only(212, 95)
    await open('root', {}, w)
    await host.itemPress('repos', 'acme/billing#212')
    await host.tick(600)
    expect(on('peek-do')).toBe(true)
    itemOf(w, 212, BILL).pull.base = 'production'
    await until('moved')
    expect(on('peek-do')).toBe(false)
  })

  it('makes the lines another change: the ones from before it wait to be read again', async () => {
    const w = only(482, 95)
    const files = slowly(FILES)
    await open('root', {}, w, { ...WIDE, calls: files.calls(reads(w, FILES)) })
    itemOf(w, 482).pull.base = 'production'
    const before = new Date(Date.parse(itemOf(w, 482).read_at) - 5 * MINUTE).toISOString()
    files.hold()
    await until('moved')
    expect(read(host, 'moved')).toEqual(['Now into production', 'I saw it'])
    await press('seen-it')
    await host.tick(600)
    expect(read(host, 'missing')).toContain('Reading the new version')
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(false)
    // GitHub gives nothing new, and the worker lends what it had.
    const had = copy(filesOf(w, 482))
    Object.assign(filesOf(w, 482), { read_at: before, late: { code: 'github_error', message: 'Server Error' } })
    await files.go()
    await host.tick(600)
    expect(read(host, 'missing')).toEqual(['The files couldn’t be read.', 'Try again'])
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(false)
    Object.assign(filesOf(w, 482), had)
    await press('read-again')
    await host.tick(600)
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(true)
  })

  it('and lines that come back the same were read again all the same', async () => {
    const w = only(482, 95)
    const files = slowly(FILES)
    await open('root', {}, w, { ...WIDE, calls: files.calls(reads(w, FILES)) })
    itemOf(w, 482).pull.base = 'production'
    files.hold()
    await until('moved')
    await press('seen-it')
    await host.tick(600)
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(false)
    await files.go()
    await host.tick(600)
    expect(shown(host, 'missing')).toBe(false)
    for (const tag of ['approve', 'ask', 'merge']) expect(on(tag), tag).toBe(true)
  })

  it('goes with the merge, which stops when it is another one by then', async () => {
    const w = world()
    Object.assign(itemOf(w, 477).pull, { merge_state: 'CLEAN' })
    await open('item', { repo: SHOP, number: 477 }, w)
    await press('merge')
    await host.tick(600)
    itemOf(w, 477).pull.base = 'production'
    await press('merge-go')
    expect(merges()).toEqual([[headOf(w, 477), 'main']])
    expect(itemOf(w, 477).card.state).toBe('OPEN')
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t merge #477: It goes into another branch now. Nothing was merged.')
    expect(read(host, 'merge-sheet')).toContain('Now into production')
  })
})

describe('the person’s own write', () => {
  it('is in the list at once, once, however few points are left', async () => {
    for (const minutes of [2, 4, 10, 15]) {
      const w = only(212, 95)
      for (const a of Object.values(w.day) as Json[]) if (a.refresh_ms) a.refresh_ms = minutes * MINUTE
      await open('root', {}, w)
      await host.tick(30 * SECOND)
      const before = called(host, 'github::pending').length
      await host.itemPress('repos', 'acme/billing#212')
      await press('peek-do')
      await host.tick(1 * SECOND)
      expect(called(host, 'github::pending').length - before, `${minutes} min`).toBe(1)
      expect((host.items('repos') as Json[]).map((r) => r.key)).not.toContain('acme/billing#212')
      // Nothing more of it, nor of what the worker says of the same write.
      await host.emitObserved('github::on-called', { function_id: REVIEW, repo: BILL, ok: true, wrote: true })
      await host.tick(50 * SECOND)
      expect(called(host, 'github::pending').length - before, `${minutes} min`).toBe(1)
      if (minutes !== 15) host.dispose()
    }
  })
})

describe('somebody else is signed in', () => {
  const LEO = { login: 'leo', name: 'Leo', bot: false }
  const as = (w: World, who: Json) => {
    for (const a of Object.values(w.day) as Json[]) if (a.viewer) a.viewer = who
  }
  it('and what one wrote goes out under no other, and is there when they are back', async () => {
    const w = world()
    const ana = itemOf(w, 482).viewer
    itemOf(w, 482).card.author = { login: 'mira', name: 'Mira', bot: false }
    await open('file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, w, WIDE)
    await host.emit('lines-0', 'select', [3])
    await host.type('line', 'Why three?')
    await press('line-send')
    await host.type('note', 'Mostly fine')
    expect(read(host, 'review')).toContain('Why three?')
    as(w, LEO)
    await later()
    expect(read(host, 'review').join(' ')).not.toContain('Why three?')
    expect(host.prop('note', 'value')).toBe('')
    await press('review-yes')
    expect(called(host, REVIEW)).toEqual([{ repo: SHOP, number: 482, event: 'approve', commit_sha: headOf(w, 482) }])
    as(w, ana)
    await later()
    expect(read(host, 'review')).toContain('Why three?')
    expect(host.prop('note', 'value')).toBe('Mostly fine')
  })

  it('and a comment that one took out comes back to the one who wrote it', async () => {
    const w = world()
    itemOf(w, 482).card.author = { login: 'mira', name: 'Mira', bot: false }
    let undo = (_: boolean) => {}
    await open('file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, w, {
      ...WIDE,
      ui: { toast: () => new Promise<boolean>((ok) => (undo = ok)) },
    })
    await host.emit('lines-0', 'select', [3])
    await host.type('line', 'Why three?')
    await press('line-send')
    await press('drop-draft')
    as(w, LEO)
    await later()
    undo(true)
    await new Promise((ok) => setTimeout(ok, 5))
    await host.settle()
    expect(read(host, 'review').join(' ')).not.toContain('Why three?')
  })

  it('and an issue that one was writing is not opened by the other', async () => {
    const w = world()
    const ana = itemOf(w, 482).viewer
    const create = () => called(host, 'github::issue::create')
    await open('repo', { repo: SHOP }, w)
    await press('new-issue')
    await host.type('issue-title', 'The cart forgets a gift note')
    await host.type('issue-body', 'I wrote one and it was gone')
    await press('put-bug')
    await host.toggle('issue-mine')
    as(w, LEO)
    await later()
    for (const tag of ['issue-title', 'issue-body']) expect(host.prop(tag, 'value'), tag).toBe('')
    expect(on('create-issue')).toBe(false)
    // Nor what the one before picked.
    await host.type('issue-title', 'Mine')
    await press('create-issue')
    expect(create()).toEqual([{ repo: SHOP, title: 'Mine', body: '' }])
    as(w, ana)
    await later()
    await press('new-issue')
    expect(host.prop('issue-title', 'value')).toBe('The cart forgets a gift note')
    expect(host.prop('issue-body', 'value')).toBe('I wrote one and it was gone')
    await press('create-issue')
    // What went is not there the next time.
    await press('new-issue')
    for (const tag of ['issue-title', 'issue-body']) expect(host.prop(tag, 'value'), tag).toBe('')
  })

  it('and an answer that was begun is not theirs', async () => {
    const w = only(95, 212)
    await open('next', {}, w)
    await host.type('now-answer', 'Yes, but not at')
    as(w, LEO)
    await later()
    expect(shown(host, 'now-95')).toBe(true)
    expect(host.prop('now-answer', 'value')).toBe('')
  })

  it('and the visit, and the checks asked to run again, are the other one’s', async () => {
    const w = only(212, 482, 95)
    await open('next', {}, w)
    await press('now-approve')
    expect(shown(host, 'just-now')).toBe(true)
    await press('now-again')
    expect(shown(host, 'standing')).toBe(true)
    as(w, LEO)
    await later()
    expect(shown(host, 'just-now')).toBe(false)
    expect(shown(host, 'standing')).toBe(false)
  })

  it('and the version of an artifact that was there goes, but not once it is only known who one is', async () => {
    const w = world()
    const one = slowly('github::pr::artifact')
    await open('artifact', { repo: SHOP, number: 482, artifact: 1 }, w, {
      calls: one.calls(reads(w, 'github::pr::artifact')),
    })
    one.hold()
    await host.slide('versions', 1)
    await host.settle()
    // An artifact doesn't say who reads it; the list does, which a widget reads meanwhile.
    await host.mountWidget('waiting', {}, { size: 'M', w: 358, h: 170 })
    await host.settle()
    expect(called(host, 'github::pending')).toHaveLength(1)
    expect(shown(host, 'version')).toBe(true)
    as(w, LEO)
    await later()
    expect(shown(host, 'version')).toBe(false)
  })

  it('and an artifact that was read is not the other one’s, whatever becomes of their own reading', async () => {
    const ARTIFACT = 'github::pr::artifact'
    for (const [size, options] of [
      ['wide', WIDE],
      ['a phone', {}],
    ] as const)
      for (const code of ['not_found', 'forbidden', 'github_error', 'not_signed_in']) {
        const about = `${code}, ${size}`
        const w = world()
        await open('root', {}, w, options)
        await host.mount('artifact', { repo: SHOP, number: 482, artifact: 1 })
        await host.settle()
        expect(shown(host, 'versions'), about).toBe(true)
        as(w, LEO)
        w.broken[ARTIFACT] = new HostError(code, 'no')
        // Nobody is: every reading says so.
        if (code === 'not_signed_in') for (const fn of [ITEM, 'github::pending']) w.broken[fn] = w.broken[ARTIFACT]
        const asked = called(host, ARTIFACT).length
        await later()
        expect(called(host, ARTIFACT).length, about).toBeGreaterThan(asked)
        expect(shown(host, 'versions'), about).toBe(false)
        expect(shown(host, 'error'), about).toBe(true)
        if (code !== 'not_signed_in' || size === 'wide') host.dispose()
      }
  })

  it('and the version of an artifact that stayed for want of another goes too, however long ago it was read', async () => {
    const w = world()
    const picked = 'github::pr::artifact {"artifact":1,"number":482,"repo":"acme/shop","version":1}'
    delete w.day[picked]
    await open('artifact', { repo: SHOP, number: 482, artifact: 1 }, w)
    await host.slide('versions', 1)
    await host.settle()
    expect(shown(host, 'version')).toBe(true)
    for (let n = 1000; n < 1060; n++) await host.mount('item', { repo: SHOP, number: n })
    await host.settle()
    await host.mount('next', {})
    as(w, LEO)
    await later()
    expect(shown(host, 'version')).toBe(false)
  })

  it('and an artifact that was read is gone before theirs is there', async () => {
    const w = world()
    const one = slowly('github::pr::artifact')
    await open('root', {}, w, { ...WIDE, calls: one.calls(reads(w, 'github::pr::artifact')) })
    await host.mount('artifact', { repo: SHOP, number: 482, artifact: 1 })
    await host.settle()
    expect(shown(host, 'versions')).toBe(true)
    as(w, LEO)
    one.hold()
    await host.tick(61 * SECOND)
    await host.settle()
    expect(shown(host, 'versions')).toBe(false)
    await one.go()
    expect(shown(host, 'versions')).toBe(true)
  })

  it('and a page from long ago, whose reading was given up for others since, has nothing of the one before', async () => {
    const w = world()
    const title = itemOf(w, 477).card.title
    await open('item', { repo: SHOP, number: 477 }, w)
    expect(all()).toContain(title)
    for (let n = 1000; n < 1060; n++) await host.mount('item', { repo: SHOP, number: n })
    await host.settle()
    await host.mount('next', {})
    await host.settle()
    as(w, LEO)
    for (const r of w.day['github::pending {}'].repos) r.items = r.items.filter((c: Json) => c.number !== 477)
    await later()
    expect(host.findAll('title').map((n) => n.props?.text)).not.toContain(title)
  })

  it('or nobody is, and nothing of what was read stays', async () => {
    const w = world()
    const title = itemOf(w, 477).card.title
    await open('root', {}, w)
    await host.mount('item', { repo: SHOP, number: 477 })
    await host.settle()
    expect(read(host, 'title')).toEqual([title])
    // Only the list hears of it, and what the pages have goes with it.
    w.broken['github::pending'] = new HostError('not_signed_in', 'gh auth login')
    w.broken[ITEM] = new HostError('timeout', 'GitHub did not answer')
    await later(2 * MINUTE)
    await host.mount('item', { repo: SHOP, number: 477 })
    await host.settle()
    expect(all()).not.toContain(title)
  })
})

describe('of all that was read', () => {
  /** The list on a wide screen with 60 more in it, and one of them after the other beside it. */
  const many = async (w: World) => {
    const items = w.day['github::pending {}'].repos[0].items
    for (let n = 1000; n < 1060; n++) items.push({ ...copy(items.at(-1)), number: n })
    await open('root', {}, w, WIDE)
  }
  const pick = async (number: number) => {
    await host.itemPress('desk-list', `${SHOP}#${number}`)
    await host.settle()
  }
  const all60 = async () => {
    for (let n = 1000; n < 1060; n++) await pick(n)
  }
  const reads477 = () => called(host, ITEM).filter((p) => p.number === 477).length

  it('what no page has any more is given up', async () => {
    await many(world())
    await pick(477)
    await pick(478)
    await pick(477)
    expect(reads477()).toBe(1)
    await all60()
    await pick(477)
    expect(reads477()).toBe(2)
  })

  it('what a page takes as others are given up hears who is signed in, however much was read before', async () => {
    // The page takes what was read of #482 long ago, and more: at one of these it is the next one to be given up.
    for (let others = 40; others < 47; others++) {
      const w = world()
      const { title } = itemOf(w, 482).card
      await many(w)
      await pick(482)
      for (let n = 1000; n < 1000 + others; n++) await pick(n)
      await host.mount('artifact', { repo: SHOP, number: 482, artifact: 1 })
      await host.settle()
      expect(all(), `${others}`).toContain(title)
      const bea = { login: 'bea', name: 'Bea', bot: false }
      for (const a of Object.values(w.day) as Json[]) if (a.viewer) a.viewer = bea
      w.broken[ITEM] = new HostError('not_found', 'no')
      await later()
      expect(all(), `${others}`).not.toContain(title)
      if (others < 46) host.dispose()
    }
  })

  it('and it is read again for the list of everything open, all of it', async () => {
    await many(world())
    const rows = async () => {
      await host.press('step-open')
      await later(SECOND)
      return (host.items('desk-list') as Json[]).map((r) => r.key)
    }
    const before = await rows()
    for (const repo of [SHOP, 'acme/mailer', BILL])
      expect(
        before.some((k) => k.startsWith(`${repo}#`)),
        repo,
      ).toBe(true)
    await host.press('step-all')
    await all60()
    expect(await rows()).toEqual(before)
  })

  it('what somebody waits for is not, with every other one on a page', async () => {
    const w = only(482, 95)
    itemOf(w, 482).pull.merge_state = 'CLEAN'
    for (const r of w.day['github::pending {}'].repos)
      for (const c of r.items) if (c.number === 482) c.waits = { ...c.waits, reason: 'ready' }
    const merge = slowly(MERGE)
    const calls = merge.calls(() => {
      itemOf(w, 482).card.state = 'MERGED'
      return { output: '' }
    })
    await open('next', {}, w, { calls })
    merge.hold()
    await press('now-merge')
    await press('merge-go')
    await host.emit('merge-sheet', 'dismiss')
    await press('later')
    for (let n = 1000; n < 1060; n++) await host.mount('item', { repo: SHOP, number: n })
    await host.settle()
    await merge.go()
    expect(host.toasts.at(-1)?.text).toBe('#482 is in')
  })

  it('what a list goes by is not', async () => {
    const w = world()
    const { issues } = w.day['github::repo::overview {"repo":"acme/shop"}']
    for (let n = 1000; n < 1060; n++) issues.push({ ...copy(issues[0]), number: n })
    await many(w)
    await host.press('step-open')
    await later(SECOND)
    const rows = () => (host.items('desk-list') as Json[]).map((r) => r.key)
    const before = rows()
    expect(before).toContain(`${SHOP}#481`)
    await all60()
    expect(rows()).toEqual(before)
  })

  it('what a page under the others shows is not', async () => {
    const w = world()
    await many(w)
    await host.mount('item', { repo: SHOP, number: 477 })
    await host.settle()
    const titles = () => host.findAll('title').map((n) => n.props?.text)
    expect(titles()).toContain(itemOf(w, 477).card.title)
    for (let n = 1000; n < 1060; n++) await host.mount('item', { repo: SHOP, number: n })
    await host.settle()
    expect(titles()).toContain(itemOf(w, 477).card.title)
  })
})

it('one artifact is not shown for another that is being read', async () => {
  const w = world()
  const one = slowly('github::pr::artifact')
  const options = { ...WIDE, calls: one.calls(reads(w, 'github::pr::artifact')) }
  await open('artifact', { repo: SHOP, number: 482, artifact: 1 }, w, options)
  expect(shown(host, 'versions')).toBe(true)
  one.hold()
  await press('pick-3')
  expect(shown(host, 'versions')).toBe(false)
  await one.go()
})

describe('a repository on another host', () => {
  it('knows the person by another name, and nobody left', async () => {
    const w = world()
    const far = 'ghe.example.com/acme/shop'
    const there = JSON.parse(JSON.stringify(w.day).replaceAll(`"repo":"${SHOP}"`, `"repo":"${far}"`))
    const ITS = '{"number":482,"repo":"acme/shop"}'
    const who = { host: 'ghe.example.com', viewer: { login: 'ana-corp', name: 'Ana', bot: false } }
    for (const key of [
      `${ITEM} ${ITS}`,
      `github::pr::artifacts ${ITS}`,
      `github::pr::artifact {"artifact":1,${ITS.slice(1)}`,
    ])
      w.day[key.replace(SHOP, far)] = { ...there[key], ...who }
    await open('root', {}, w)
    const lists = called(host, 'github::pending').length
    await host.mount('item', { repo: far, number: 482 })
    await host.settle()
    expect(shown(host, 'title')).toBe(true)
    await host.tick(5 * SECOND)
    expect(called(host, ITEM).length).toBe(1)
    // The list is there as it was.
    await host.mount('next', {})
    await host.settle()
    expect(called(host, 'github::pending').length - lists).toBe(0)
  })

  it('where somebody else is signed in now loses nothing of github.com', async () => {
    const w = only(482, 95)
    const far = 'ghe.example.com/acme/shop'
    const key = `${ITEM} {"number":478,"repo":"${far}"}`
    const as = (login: string) =>
      Object.assign(w.day[key], { host: 'ghe.example.com', viewer: { login, name: null, bot: false } })
    w.day[key] = JSON.parse(JSON.stringify(itemOf(w, 478)).replaceAll(`"repo":"${SHOP}"`, `"repo":"${far}"`))
    as('ana-corp')
    await open('next', {}, w)
    await press('now-again')
    await host.tick(40 * SECOND)
    expect(shown(host, 'standing')).toBe(true)
    await host.mount('item', { repo: far, number: 478 })
    await host.settle()
    as('leo-corp')
    const asked = called(host, 'github::pending').length
    // Until that page hears of it, and sooner than the list is read again.
    await host.tick(61 * SECOND)
    expect(called(host, ITEM).filter((p) => p.repo === far).length).toBe(2)
    expect(called(host, 'github::pending').length).toBe(asked)
    expect(shown(host, 'standing')).toBe(true)
  })

  /** `acme/shop#478` of another host, as somebody there reads it. */
  const FAR = 'ghe.example.com/acme/shop'
  const farAs = (w: World, login: string) => {
    const item = JSON.parse(JSON.stringify(itemOf(world(), 478)).replaceAll(`"repo":"${SHOP}"`, `"repo":"${FAR}"`))
    const viewer = { login, name: null, bot: false }
    w.day[`${ITEM} {"number":478,"repo":"${FAR}"}`] = { ...item, host: 'ghe.example.com', viewer }
  }
  /** Its page is opened, and somebody else signs in there. */
  const farSwitch = async (w: World) => {
    farAs(w, 'ana-corp')
    await host.mount('item', { repo: FAR, number: 478 })
    await host.settle()
    farAs(w, 'leo-corp')
    const asked = called(host, ITEM).filter((p) => p.repo === FAR).length
    await later(61 * SECOND)
    expect(called(host, ITEM).filter((p) => p.repo === FAR).length).toBeGreaterThan(asked)
  }

  it('where somebody else signs in takes nothing of the visit on github.com, nor its order', async () => {
    const w = only(212, 482, 95)
    await open('next', {}, w)
    await press('now-approve')
    await press('later')
    expect(shown(host, 'now-95')).toBe(true)
    await farSwitch(w)
    expect(shown(host, 'just-now')).toBe(true)
    // What was left for later is still behind the others when the page comes back.
    await host.mount('next', {})
    await host.settle()
    expect(host.findAll('now-95')).toHaveLength(2)
    expect(host.findAll('now-482')).toHaveLength(0)
  })

  it('keeps its own of the visit when somebody else signs in to github.com', async () => {
    const w = only(212, 95)
    const bill = 'ghe.example.com/acme/billing'
    const there = (v: Json): Json => JSON.parse(JSON.stringify(v).replaceAll(`"repo":"${BILL}"`, `"repo":"${bill}"`))
    const p = w.day['github::pending {}']
    p.repos.push({ ...there(p.repos.find((r: Json) => r.repo === BILL)) })
    p.order.splice(1, 0, { repo: bill, number: 212 })
    const viewer = { login: 'ana-corp', name: null, bot: false }
    w.day[`${ITEM} {"number":212,"repo":"${bill}"}`] = {
      ...there(itemOf(w, 212, BILL)),
      host: 'ghe.example.com',
      viewer,
    }
    w.day[`${FILES} {"number":212,"patches":true,"repo":"${bill}"}`] = there(filesOf(w, 212, BILL))
    await open('next', {}, w)
    await press('now-approve')
    await press('now-approve')
    expect(called(host, REVIEW).map((r) => r.repo)).toEqual([BILL, bill])
    const visit = () => read(host, 'just-now').join(' ')
    expect(visit()).toContain(`${BILL}#212`)
    p.viewer = { login: 'leo', name: 'Leo', bot: false }
    await later()
    expect(visit()).toContain(`${bill}#212`)
    expect(host.findAll('just-now')).toHaveLength(1)
    expect(read(host, 'just-now').filter((t) => t.startsWith(BILL))).toEqual([])
  })

  it('where somebody else signs in leaves the version of an artifact that is on screen', async () => {
    const w = world()
    const one = slowly('github::pr::artifact')
    await open('artifact', { repo: SHOP, number: 482, artifact: 1 }, w, {
      calls: one.calls(reads(w, 'github::pr::artifact')),
    })
    one.hold()
    await host.slide('versions', 1)
    await host.settle()
    expect(shown(host, 'version')).toBe(true)
    await farSwitch(w)
    expect(shown(host, 'version')).toBe(true)
  })

  it('that is all this device shows is no change of who is on github.com', async () => {
    const w = world()
    const far = 'ghe.example.com/acme/shop'
    const all = w.day['github::pending {}']
    w.day[`github::pending {"repos":["${far}"]}`] = {
      ...all,
      host: 'ghe.example.com',
      viewer: { ...all.viewer, login: 'ana-corp' },
      repos: [],
      order: [],
    }
    await open('item', { repo: SHOP, number: 478 }, w, { storage: { settings: { repos: [far] } } })
    await host.type('comment', 'On github.com')
    await host.mountWidget('waiting', {}, { size: 'M', w: 358, h: 170 })
    await host.settle()
    expect(called(host, 'github::pending').at(-1)?.repos).toEqual([far])
    expect(host.prop('comment', 'value')).toBe('On github.com')
  })

  it('where nobody is signed in leaves what is on github.com', async () => {
    const w = world()
    const far = 'ghe.example.com/acme/shop'
    await open('item', { repo: SHOP, number: 478 }, w)
    await host.type('comment', 'On github.com')
    w.broken[ITEM] = new HostError('not_signed_in', 'gh auth login')
    const asked = called(host, 'github::pending').length
    await host.mount('item', { repo: far, number: 478 })
    await host.settle()
    expect(called(host, ITEM).at(-1)?.repo).toBe(far)
    await host.tick(5 * SECOND)
    expect(called(host, 'github::pending').length).toBe(asked)
    expect(host.prop('comment', 'value')).toBe('On github.com')
  })
})

describe('words that were begun', () => {
  const ANA = { login: 'ana', name: 'Ana', bot: false }
  /** `acme/shop#478` as `repo` of `where`, read as `login`. */
  const read478 = (w: World, repo: string, where: string, login: string) => {
    const item = JSON.parse(JSON.stringify(itemOf(world(), 478)).replaceAll(`"repo":"${SHOP}"`, `"repo":"${repo}"`))
    w.day[`${ITEM} {"number":478,"repo":"${repo}"}`] = { ...item, host: where, viewer: { ...ANA, login } }
  }
  const said = () => called(host, 'github::issue::comment').map((p) => p.body)

  it('are of the login on the host they are for', async () => {
    const w = world()
    // Of the page on top.
    const top = (tag: string) => host.findAll(tag).at(-1)?.id as number
    const typed = () => host.findAll('comment').at(-1)?.props?.value
    const far = 'ghe.example.com/acme/shop'
    read478(w, far, 'ghe.example.com', 'ana-corp')
    await open('item', { repo: far, number: 478 }, w)
    await host.type(top('comment'), 'As ana')
    read478(w, far, 'ghe.example.com', 'leo-corp')
    await later()
    expect(typed()).toBe('')
    // Who is signed in to github.com is somebody else, and stays.
    await host.mount('item', { repo: SHOP, number: 478 })
    await host.settle()
    await host.type(top('comment'), 'On github.com')
    read478(w, far, 'ghe.example.com', 'ana-corp')
    await host.mount('item', { repo: far, number: 478 })
    await later()
    expect(typed()).toBe('As ana')
    await host.press(top('comment-send'))
    await host.settle()
    await host.mount('item', { repo: SHOP, number: 478 })
    await host.settle()
    expect(typed()).toBe('On github.com')
    expect(said()).toEqual(['As ana'])
  })

  it('stay on their host, also when gh goes to another one under the same name', async () => {
    const w = world()
    await open('item', { repo: SHOP, number: 478 }, w)
    await host.type('comment', 'On github.com')
    for (const a of Object.values(w.day) as Json[]) if (a.viewer) a.host = 'ghe.example.com'
    await later()
    expect(host.prop('comment', 'value')).toBe('')
  })
})

describe('a new issue from the list of what waits', () => {
  const create = () => called(host, 'github::issue::create').map((p) => [p.repo, p.title])
  const picked = () =>
    [SHOP, 'acme/mailer', BILL, 'acme/docs'].filter((r) => host.findAll(`in-${r}`).some((n) => n.props?.selected))
  const write = async (repo: string | null, title: string) => {
    await press('new-issue')
    if (repo) await press(`in-${repo}`)
    await host.type('issue-title', title)
  }
  const away = async () => {
    await host.emit('writing', 'dismiss')
    await host.settle()
  }

  it('is opened where one picked, also after it was put away', async () => {
    await open('root', {}, world(), WIDE)
    await write(BILL, 'The invoice names a customer')
    await away()
    await press('new-issue')
    expect(host.prop('issue-title', 'value')).toBe('The invoice names a customer')
    expect(picked()).toEqual([BILL])
    await press('create-issue')
    expect(create()).toEqual([[BILL, 'The invoice names a customer']])
    // With its words went the place: the next one begins where the person is.
    await press('new-issue')
    expect(picked()).toEqual([SHOP])
  })

  it('stays where its words were written when another thing is in front, and when they are written anew', async () => {
    await open('root', {}, world(), WIDE)
    await write(null, 'The cart forgets a gift note')
    await away()
    await host.itemPress('desk-list', `${BILL}#212`)
    await host.settle()
    await press('new-issue')
    expect(host.prop('issue-title', 'value')).toBe('The cart forgets a gift note')
    expect(picked()).toEqual([SHOP])
    await host.type('issue-title', '')
    await host.type('issue-title', 'A gift note is lost')
    expect(picked()).toEqual([SHOP])
    await press('create-issue')
    expect(create()).toEqual([[SHOP, 'A gift note is lost']])
  })

  it('that is on its way is not sent again by who comes back to it, and its words go with it', async () => {
    const w = world()
    const made = slowly('github::issue::create')
    const calls = made.calls(() => ({ output: 'https://github.com/acme/billing/issues/500' }))
    await open('root', {}, w, { ...WIDE, calls })
    made.hold()
    await write(BILL, 'The invoice names a customer')
    await press('create-issue')
    await away()
    await press('new-issue')
    expect(host.prop('issue-title', 'value')).toBe('The invoice names a customer')
    await host.tick(600)
    expect(host.prop('create-issue', 'loading')).toBe(true)
    await host.emit('create-issue', 'press')
    await host.settle()
    expect(create()).toEqual([[BILL, 'The invoice names a customer']])
    await made.go()
    expect(host.prop('issue-title', 'value')).toBe('')
    expect(host.prop('create-issue', 'loading')).toBe(false)
    expect(on('create-issue')).toBe(false)
  })

  it('that was refused can be sent again by who came back to it', async () => {
    const w = world()
    const made = slowly('github::issue::create')
    let first = true
    const calls = made.calls(() => {
      if (!first) return { output: 'https://github.com/acme/billing/issues/500' }
      first = false
      return Promise.reject(new HostError('github_error', 'no'))
    })
    await open('root', {}, w, { ...WIDE, calls })
    made.hold()
    await write(BILL, 'The invoice names a customer')
    await press('create-issue')
    await away()
    await press('new-issue')
    await made.go()
    expect(host.prop('issue-title', 'value')).toBe('The invoice names a customer')
    await press('create-issue')
    expect(create()).toHaveLength(2)
  })

  it('whose repository left the list keeps its words, and asks where it goes', async () => {
    const w = world()
    await open('root', {}, w, WIDE)
    await write(BILL, 'The invoice names a customer')
    await away()
    const p = w.day['github::pending {}']
    p.repos = p.repos.filter((r: Json) => r.repo !== BILL)
    p.order = p.order.filter((r: Json) => r.repo !== BILL)
    await later()
    await press('new-issue')
    expect(host.prop('issue-title', 'value')).toBe('The invoice names a customer')
    expect(picked()).toEqual([])
    expect(shown(host, 'issue-where')).toBe(true)
    expect(on('create-issue')).toBe(false)
    await host.emit('create-issue', 'press')
    // Nor by what is written next.
    await host.type('issue-title', 'The invoice names somebody')
    expect(picked()).toEqual([])
    expect(create()).toEqual([])
    await press('in-acme/docs')
    expect(shown(host, 'issue-where')).toBe(false)
    await press('create-issue')
    expect(create()).toEqual([['acme/docs', 'The invoice names somebody']])
  })

  it('says nothing of the list while that is read again, and is not created then', async () => {
    const w = world()
    const list = slowly('github::pending')
    await open('root', {}, w, { ...WIDE, calls: list.calls(reads(w, 'github::pending')) })
    await write(BILL, 'The invoice names a customer')
    const unsaid = (about: string) => {
      expect(shown(host, 'issue-where'), about).toBe(false)
      expect(picked(), about).toEqual([])
      expect(on('create-issue'), about).toBe(false)
      expect(host.prop('issue-title', 'value'), about).toBe('The invoice names a customer')
    }
    w.broken['github::pending'] = new HostError('offline', 'no')
    await later()
    unsaid('it could not be read')
    delete w.broken['github::pending']
    list.hold()
    const asked = called(host, 'github::pending').length
    await later()
    expect(called(host, 'github::pending').length).toBeGreaterThan(asked)
    unsaid('it is being read')
    await list.go()
    await later()
    expect(picked()).toEqual([BILL])
    await press('create-issue')
    expect(create()).toEqual([[BILL, 'The invoice names a customer']])
  })

  it('whose repository leaves the list while it is written goes nowhere by itself', async () => {
    const w = world()
    await open('root', {}, w, WIDE)
    await write(BILL, 'The invoice names a customer')
    const p = w.day['github::pending {}']
    p.repos = p.repos.filter((r: Json) => r.repo !== BILL)
    p.order = p.order.filter((r: Json) => r.repo !== BILL)
    await later()
    expect(picked()).toEqual([])
    expect(on('create-issue')).toBe(false)
    expect(host.prop('issue-title', 'value')).toBe('The invoice names a customer')
  })
})

describe('what is on its way', () => {
  it('goes once from a sheet that was put away and opened again', async () => {
    for (const [fn, page, params, open_, sheet, field, send] of [
      ['github::issue::close', 'item', { repo: SHOP, number: 478 }, 'close', 'close-sheet', 'last-words', 'close-go'],
      [REVIEW, 'item', { repo: SHOP, number: 477 }, 'ask', 'ask-sheet', 'ask-text', 'ask-send'],
      ['github::issue::comment', 'root', {}, '', 'peek', 'peek-answer', 'peek-do'],
    ] as const) {
      const slow = slowly(fn)
      await open(page, params, world(), { calls: slow.calls(() => ({ output: '' })) })
      const up = async () => {
        if (open_) await press(open_)
        else await host.itemPress('repos', 'acme/mailer#95')
        await host.settle()
        await host.tick(600)
      }
      await up()
      await host.type(field, 'Once')
      slow.hold()
      await press(send)
      await host.emit(sheet, 'dismiss')
      await host.settle()
      await up()
      expect(host.prop(field, 'value'), fn).toBe('Once')
      expect(host.prop(send, 'loading'), fn).toBe(true)
      await host.emit(send, 'press')
      await host.settle()
      expect(called(host, fn), fn).toHaveLength(1)
      await slow.go()
      if (page !== 'root') host.dispose()
    }
  })

  it('goes once, also from its page when that was left and came back', async () => {
    const PULL = { repo: SHOP, number: 482 }
    const last = (tag: string) => host.findAll(tag).at(-1)
    for (const [fn, page, params, field, send] of [
      ['github::issue::comment', 'item', { repo: SHOP, number: 478 }, 'comment', 'comment-send'],
      ['github::pr::comment', 'artifact', { ...PULL, artifact: 1 }, 'about', 'about-send'],
      [REVIEW, 'file', { ...PULL, path: 'inventory/src/sync.ts' }, 'note', 'review-yes'],
      ['github::pr::reply', 'next', { key: 'acme/mailer#96' }, 'now-answer', 'now-send'],
    ] as const) {
      const w = world()
      itemOf(w, 482).card.author = { login: 'mira', name: 'Mira', bot: false }
      const slow = slowly(fn)
      await open(page, params, w, { ...(page === 'file' ? WIDE : {}), calls: slow.calls(() => ({ output: '' })) })
      await host.type(field, 'Once')
      slow.hold()
      await press(send)
      expect(called(host, fn), fn).toHaveLength(1)
      await host.mount(page, params)
      await host.settle()
      await host.tick(600)
      expect(last(field)?.props?.value, fn).toBe('Once')
      expect(last(send)?.props?.loading, fn).toBe(true)
      await host.emit(last(send)?.id as number, 'press')
      await host.settle()
      expect(called(host, fn), fn).toHaveLength(1)
      await slow.go()
      expect(last(field)?.props?.value ?? '', fn).toBe('')
      if (fn !== 'github::pr::reply') host.dispose()
    }
  })
})

describe('an answer to a question', () => {
  it('is no answer to the next one', async () => {
    const w = only(95, 212)
    await open('next', {}, w)
    await host.type('now-answer', 'Yes, delete it')
    await press('later')
    const cards = w.day['github::pending {}'].repos.flatMap((r: Json) => r.items)
    const card = cards.find((c: Json) => c.number === 95)
    Object.assign(card.waits, { at: '2026-12-18T17:20:00Z', text: 'And the backups, do we keep those?' })
    await later()
    await press('then-95')
    expect(shown(host, 'now-95')).toBe(true)
    expect(host.prop('now-answer', 'value')).toBe('')
    expect(on('now-send')).toBe(false)
  })
})

describe('what is too much for one answer', () => {
  it('says so, with the way to GitHub', async () => {
    const w = world()
    w.broken[ITEM] = new HostError('too_big', 'GitHub’s answer is over 24 MB')
    await open('item', { repo: SHOP, number: 477 }, w)
    expect(read(host, 'error')).toEqual([
      'It is too big to show here',
      'More was written than this page takes at once. All of it is on GitHub.',
      'Open on GitHub',
    ])
    await press('on-github')
    expect(host.opened).toEqual(['https://github.com/acme/shop/issues/477'])
  })

  it('and so do the files', async () => {
    const w = world()
    w.broken[FILES] = new HostError('too_big', 'GitHub’s answer is over 24 MB')
    await open('file', { repo: SHOP, number: 482, path: 'inventory/src/sync.ts' }, w)
    await press('on-github')
    expect(host.opened).toEqual(['https://github.com/acme/shop/issues/482'])
  })

  it('leads from a long thread to the rest of it', async () => {
    const w = world()
    const entry = itemOf(w, 482).talk.find((e: Json) => e.threads?.length)
    const [thread] = entry.threads
    thread.more = 12
    await open('item', { repo: SHOP, number: 482, tab: 'talk' }, w)
    expect(read(host, 'more-answers')).toEqual(['Show 12 more answers on GitHub'])
    await press('more-answers')
    expect(host.opened).toEqual([`${itemOf(w, 482).card.url}#discussion_r${thread.comment_id}`])
  })

  it('gives no number of comments while it has read only the last ones', async () => {
    const w = world()
    const issue = itemOf(w, 478)
    const said = issue.talk.filter((e: Json) => e.kind === 'comment').length
    expect(said).toBeGreaterThan(1)
    await open('item', { repo: SHOP, number: 478 }, w)
    expect(all()).toContain(`${said} comments`)
    issue.earlier = 'c3'
    await later()
    expect(all()).not.toMatch(/\d comment/)
    expect(all()).toContain('Comments')
    const pull = itemOf(w, 482)
    await open('item', { repo: SHOP, number: 482 }, w)
    expect(read(host, 'tab-talk')[0]).toMatch(/^Conversation \d+$/)
    pull.earlier = 'c3'
    await later()
    expect(read(host, 'tab-talk')).toEqual(['Conversation'])
  })

  it('loses nothing of a conversation whose start moves on while it is read', async () => {
    const w = world()
    const item = itemOf(w, 478)
    const said = (n: number): Json => ({
      kind: 'comment',
      id: 9000 + n,
      at: '2026-12-18T17:00:00Z',
      who: { login: 'mira', name: 'Mira', bot: false },
      body: `Word ${n}`,
    })
    item.talk = [3, 4].map(said)
    item.earlier = 'c3'
    w.day[`${ITEM} {"before":"c3","number":478,"repo":"acme/shop"}`] = {
      ...copy(item),
      talk: [1, 2].map(said),
      earlier: null,
    }
    await open('item', { repo: SHOP, number: 478 }, w)
    const words = () => (all().match(/Word \d/g) ?? []).filter((x, i, a) => a.indexOf(x) === i)
    expect(words()).toEqual(['Word 3', 'Word 4'])
    await press('earlier')
    expect(words()).toEqual(['Word 1', 'Word 2', 'Word 3', 'Word 4'])
    // One more, and the oldest of the last part is no longer in it.
    item.talk = [4, 5].map(said)
    item.earlier = 'c4'
    await later()
    expect(words()).toEqual(['Word 1', 'Word 2', 'Word 3', 'Word 4', 'Word 5'])
  })
})
