/** The wall: Latest, Buckets and inside a bucket, in the VM. */
import { describe, expect, it } from 'vitest'
import { bandsOf } from '../src/bands'
import { covers, inside, wall } from '../src/layout'
import { nest } from '../src/nest'
import { bucket, file, KEYS, NARROW, piece, pressed, shop } from './shop'

const many = (n: number) => Array.from({ length: n }, (_, i) => file(i % 3 ? 'acme-media' : 'reports', `f/${i}.png`, i))

describe('the bands', () => {
  it.each([true, false])('hold every file once, in order (wide: %s)', (wide) => {
    for (const n of [0, 1, 4, 5, 6, 10, 11, 33, 200]) {
      const bands = bandsOf(many(n), { wide, column: 100 })
      const tiles = bands.flatMap((b) => [b.p0, b.p1, b.p2, b.p3, b.p4].filter((t) => t.on))
      expect(tiles.map((t) => t.name)).toEqual(many(n).map((f) => f.key.slice(2)))
      expect(bands.map((b) => b.at)).toEqual(bands.map((_, i) => tiles.slice(0, bands[i].at).length))
    }
  })

  it('give a piece the width the layout gives it', () => {
    const bands = bandsOf(many(40), { wide: true, column: 100 })
    expect(bands.flatMap((b) => [b.p0, b.p1, b.p2, b.p3, b.p4].filter((t) => t.on).map((t) => t.w))).toEqual(
      wall(40, true).map((p) => p[2]),
    )
  })
})

describe('Row and Column', () => {
  it('can draw every cover and what is inside one', () => {
    for (const wide of [true, false]) {
      for (let n = 0; n < 12; n++) expect(() => nest(covers(n, wide))).not.toThrow()
      for (let n = 1; n < 7; n++) expect(() => nest(inside(n, [0, 0, 7, 8], wide))).not.toThrow()
    }
  })

  it('say so when no line cuts the pieces', () => {
    const pinwheel = [
      [0, 0, 2, 1],
      [2, 0, 1, 2],
      [1, 2, 2, 1],
      [0, 1, 1, 2],
      [1, 1, 1, 1],
    ] as const
    expect(() => nest(pinwheel)).toThrow('no rows of columns')
  })
})

describe('Latest', () => {
  it('opens on the newest files, the first one large with its name, its bucket and when', async () => {
    const { h, s } = await shop()
    await h.mount('root')
    expect(h.keys('wall')).toEqual(['0', '1'])
    expect(h.items('wall')[0]).toMatchObject({
      kind: 0,
      title: 'kyoto.png',
      where: 'acme-media,',
      when: Date.parse(s.files[0].last_modified),
    })
    expect(piece(h, 0, 'p0')).toMatchObject({ drawn: true, said: 'kyoto.png, picture, acme-media' })
    expect(piece(h, 0, 'p0').file).toEqual({
      fn: 'storage::readForMessage',
      payload: {
        bucket: 'acme-media',
        key: 'postcards/kyoto.png',
        etag: '"acme-media-postcards/kyoto.png"',
        edge: 1280,
      },
      key: '"acme-media-postcards/kyoto.png"',
    })
    expect(piece(h, 0, 'p1')).toMatchObject({ dark: true, name: 'notes.md', file: null })
  })

  it('opens on what it showed last until the engine answers, and then keeps nothing of it', async () => {
    const was = { files: [file('reports', 'gone.png', 500)], buckets: [] }
    let answer: () => void = () => {}
    const { h } = await shop(
      { after: new Promise<void>((r) => (answer = r)) },
      { storage: { latest: was as never, buckets: [bucket('reports')] as never } },
    )
    await h.mount('root')
    expect(h.items('wall')[0]).toMatchObject({ title: 'gone.png' })
    answer()
    await h.settle()
    expect(h.items('wall')[0]).toMatchObject({ title: 'kyoto.png' })
    expect(JSON.stringify(h.items('wall'))).not.toContain('gone.png')
  })

  it('asks for more at its end, and only while there is more', async () => {
    const { h, s } = await shop({ files: many(450) })
    await h.mount('root')
    const asks = () =>
      s.asked
        .filter((a) => a.fn === 'latestObjects' && !a.ask.per_bucket && a.ask.limit !== 1)
        .map((a) => a.ask.before ?? null)
    expect(asks()).toEqual([null])
    for (let i = 0; i < 4; i++) await h.emit('wall', 'endReached')
    expect(asks()).toEqual([null, '200', '400'])
    const last = h.items('wall').at(-1) as { at: number }
    expect(last.at).toBeGreaterThan(440)
  })

  it('puts a new file in the large place with one question, whatever the wall holds', async () => {
    const { h, s } = await shop({ files: many(450) })
    await h.mount('root')
    await h.emit('wall', 'endReached')
    s.asked.length = 0
    s.files = [file('acme-media', 'new.png', 0), ...s.files]
    await h.emitObserved('storage::on-latest-changed', { event_id: '1', bucket: 'acme-media' })
    expect(s.asked.filter((a) => a.fn === 'latestObjects' && !a.ask.per_bucket)).toHaveLength(1)
    expect(h.items('wall')[0]).toMatchObject({ title: 'new.png' })
  })

  it('puts the piece pressed in the large place on a wide page, and opens the large one', async () => {
    const { h } = await shop()
    await h.mount('root')
    await h.itemPress('wall', '0', pressed(h, 0, 1))
    expect(h.items('wall')[0]).toMatchObject({ title: 'notes.md' })
    expect(h.deck.map((c) => c.name)).toEqual(['root'])
    await h.itemPress('wall', '0', pressed(h, 0, 0))
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { bucket: 'reports', key: 'notes.md' } })
  })

  it('opens the piece pressed on a narrow page', async () => {
    const { h } = await shop({}, { env: NARROW })
    await h.mount('root')
    expect(h.items('wall')[0]).toMatchObject({ kind: 2, title: 'kyoto.png' })
    await h.itemPress('wall', '1', pressed(h, 1, 1))
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { key: KEYS[2] } })
  })

  it('shows a folded run as its folder', async () => {
    const { h } = await shop({
      files: [file('reports', 'nightly/0412.log', 1, { rest: { prefix: 'nightly/', files: 1048 } })],
    })
    await h.mount('root')
    expect(piece(h, 0, 'p0')).toMatchObject({ folds: true, more: '+1,048', folder: 'nightly' })
    await h.itemPress('wall', '0', pressed(h, 0, 0))
    expect(h.deck.at(-1)).toMatchObject({ name: 'folder', params: { bucket: 'reports', prefix: 'nightly/' } })
  })

  it('keeps what arrives waiting while a menu is open', async () => {
    let answer: (at: number) => void = () => {}
    const { h, s } = await shop({}, { ui: { actionMenu: () => new Promise<number>((r) => (answer = r)) } })
    await h.mount('root')
    await h.itemLongPress('wall', '0', pressed(h, 0, 0))
    s.files = [file('reports', 'late.pdf', 0), ...s.files]
    await h.emitObserved('storage::on-latest-changed', { event_id: '1', bucket: 'reports' })
    expect(h.items('wall')[0]).toMatchObject({ title: 'kyoto.png' })
    expect(h.prop('arrived', 'text')).toBe('1 new file')
    answer(-1)
    await h.settle()
    await h.press('arrived-do')
    expect(h.items('wall')[0]).toMatchObject({ title: 'late.pdf' })
  })

  it('says which buckets are still being read, and nothing of one that failed', async () => {
    const { h } = await shop({
      known: [
        { bucket: 'acme-media', state: 'reading', all: false },
        { bucket: 'reports', state: 'failed', error: { code: 'PROVIDER_AUTH_FAILED', message: 'no' } },
      ],
    })
    await h.mount('root')
    expect(h.prop('reading-still', 'text')).toBe('Still reading acme-media')
  })
})

describe('without', () => {
  it('buckets: two ways to have one', async () => {
    const { h } = await shop({ buckets: [], files: [] })
    await h.mount('root')
    expect(h.prop('no-bucket', 'title')).toBe('Nothing here yet')
    await h.press('keep')
    expect(h.deck.at(-1)).toMatchObject({ name: 'editor', params: { name: 'files', local: true } })
  })

  it('files: the page says what comes here', async () => {
    const { h } = await shop({ files: [] })
    await h.mount('root')
    expect(h.prop('no-file', 'title')).toBe('Nothing here yet')
    // What to ask an agent for goes to a new conversation, where the person sends it.
    await h.press('ask-2')
    expect(h.chats).toEqual([{ text: 'Put my week on one page, as a PDF, and keep it in Storage.' }])
  })

  it.each([
    { code: 'LATEST_OFF', message: 'off' },
    { code: 'function_not_found', message: 'Function not found' },
  ])('the newest files ($code): a plain list of the buckets', async (why) => {
    const { h } = await shop({ fails: { latestObjects: why } })
    await h.mount('root')
    expect(h.items('buckets')[0]).toMatchObject({ key: 'acme-media', about: 'This engine’s disk' })
    await h.itemPress('buckets', 'acme-media')
    expect(h.deck.at(-1)).toMatchObject({ name: 'folder', params: { bucket: 'acme-media', prefix: '' } })
  })

  it('a worker: it says so, and offers nothing that fails', async () => {
    const { h } = await shop({
      fails: { listBuckets: { code: 'function_not_found' }, latestObjects: { code: 'function_not_found' } },
    })
    await h.mount('root')
    expect(h.prop('no-worker', 'title')).toBe('Storage isn’t running')
  })
})

describe('the faces', () => {
  it('say what was read of a file, and the rest its ending and its name', async () => {
    const { h, s } = await shop()
    await h.mount('root')
    await h.settle()
    // notes.md: the made-up worker answers every text with the same page.
    expect(piece(h, 0, 'p1')).toMatchObject({ headed: true, head: 'Quay', worded: true, titled: false })
    expect(piece(h, 0, 'p3')).toMatchObject({ titled: true, big: '.pdf', name: 'plan.pdf', dark: true })
    const reads = s.asked.filter((a) => a.fn === 'readForMessage').map((a) => [a.ask.key, a.ask.length])
    expect(reads).toEqual([
      ['notes.md', 4096],
      ['orders.csv', 16_384],
    ])
  })

  it('are read four at a time, those of the first sixty pieces and no other', async () => {
    let answer: () => void = () => {}
    const files = Array.from({ length: 150 }, (_, i) => file('reports', `n/${i}.md`, i))
    const { h, s } = await shop({ files })
    s.gate = new Promise<void>((r) => (answer = r))
    await h.mount('root')
    const reads = () => s.asked.filter((a) => a.fn === 'readForMessage').length
    expect(reads()).toBe(4)
    answer()
    await h.settle()
    expect(reads()).toBe(60)
  })
})

describe('Buckets', () => {
  it('has a cover for each, the newest first, and another one last', async () => {
    const { h } = await shop({ buckets: [bucket('empty'), bucket('reports'), bucket('acme-media')] })
    await h.mount('root')
    await h.select('reading', 1)
    const covers = h
      .findAll({})
      .map((c) => String(c.props?.testTag))
      .filter((tag) => /^cover-|^another$/.test(tag))
    expect(covers).toEqual(['cover-acme-media', 'cover-reports', 'cover-empty', 'another'])
    expect(h.prop('cover-acme-media', 'a11yLabel')).toBe('acme-media, 3 files')
    await h.press('cover-reports')
    expect(h.deck.at(-1)).toMatchObject({ name: 'bucket', params: { bucket: 'reports' } })
  })

  it('is one key away', async () => {
    const { h } = await shop()
    await h.mount('root')
    await h.shortcut('b')
    expect(h.find('covers')).toBeTruthy()
    await h.shortcut('l')
    expect(h.find('wall')).toBeTruthy()
  })

  it('says why a bucket has no pictures', async () => {
    const { h, s } = await shop({
      known: [{ bucket: 'reports', state: 'failed', error: { code: 'PROVIDER_AUTH_FAILED', message: 'denied' } }],
    })
    await h.mount('root')
    await h.select('reading', 1)
    expect(h.prop('cover-reports', 'a11yLabel')).toBe('reports, The provider refused the bucket’s credentials')
    expect(h.findAll({ type: 'Text' }).map((t) => t.props?.text)).toContain('denied')
    await h.press('edit-reports')
    expect(h.deck.at(-1)).toMatchObject({ name: 'editor', params: { name: 'reports' } })
    await h.back()
    const before = s.asked.length
    await h.press('again-reports')
    expect(s.asked.slice(before).find((a) => a.fn === 'latestObjects')?.ask).toMatchObject({ refresh: true })
  })

  it('says at which step a bucket fails, which only its configuration knows', async () => {
    const { h } = await shop({
      buckets: [bucket('reports', { error: 'ACME_ID isn’t there', error_stage: 'secrets' })],
      known: [{ bucket: 'reports', state: 'failed', error: { code: 'BUCKET_UNAVAILABLE', message: 'no key' } }],
      files: [],
    })
    // Every bucket failed, so the page opens on them.
    await h.mount('root')
    expect(h.prop('cover-reports', 'a11yLabel')).toBe('reports, The bucket’s secrets didn’t resolve')
    await h.press('cover-reports')
    expect(h.deck.at(-1)).toMatchObject({ name: 'bucket' })
    expect(h.prop('problem', 'title')).toBe('The bucket’s secrets didn’t resolve')
  })

  it('asks before it lets one go', async () => {
    const asked: unknown[] = []
    const { h, s } = await shop(
      {},
      {
        ui: {
          actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Delete…'),
          confirm: (c) => asked.push(c) > 0,
        },
      },
    )
    await h.mount('root')
    await h.select('reading', 1)
    await h.longPress('cover-reports')
    expect(asked[0]).toMatchObject({ title: 'Delete reports?', destructive: true })
    expect(s.asked.some((a) => a.fn === 'deleteBucket' && a.ask.name === 'reports')).toBe(true)
  })
})

describe('inside a bucket', () => {
  it('has its service, its folders and its wall, whose large piece says the folder', async () => {
    const { h, s } = await shop()
    await h.mount('bucket', { bucket: 'acme-media' })
    expect(h.prop('bucket', 'subtitle')).toBe('This engine’s disk, 3 files')
    expect(h.findAll({ type: 'Chip' }).map((c) => c.props?.text)).toEqual(['postcards 1', 'clips 1', 'All folders'])
    expect(h.items('wall')[0]).toMatchObject({ title: 'kyoto.png', where: 'postcards,' })
    expect(s.asked.find((a) => a.fn === 'latestObjects')?.ask.buckets).toEqual(['acme-media'])
    await h.press('all-folders')
    expect(h.deck.at(-1)).toMatchObject({ name: 'folder', params: { bucket: 'acme-media', prefix: '' } })
  })

  it('that failed says why and what to do', async () => {
    const { h } = await shop({
      known: [
        {
          bucket: 'reports',
          state: 'failed',
          error: { code: 'BUCKET_UNAVAILABLE', message: 'secret://ACME isn’t there', stage: 'secrets' },
        },
      ],
    })
    await h.mount('bucket', { bucket: 'reports' })
    expect(h.prop('problem', 'title')).toBe('The bucket’s secrets didn’t resolve')
    await h.press('do-edit')
    expect(h.deck.at(-1)).toMatchObject({ name: 'editor', params: { name: 'reports' } })
  })
})
