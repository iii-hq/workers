/** The wall: Latest, Buckets and inside a bucket, in the VM. */
import { describe, expect, it } from 'vitest'
import { covers, inside } from '../src/layout'
import { nest } from '../src/nest'
import { hueOf } from '../src/piece'
import { bucket, file, KEYS, names, shop } from './shop'

const many = (n: number) => Array.from({ length: n }, (_, i) => file(i % 3 ? 'acme-media' : 'reports', `f/${i}.png`, i))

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
  it('opens on the newest files, and leaves their places and their faces to the app', async () => {
    const { h, s } = await shop()
    await h.mount('root')
    expect(names(h)).toEqual(KEYS.map((k) => k.slice(k.indexOf('/') + 1)))
    expect(h.items('wall')[0]).toEqual({
      id: 'acme-media/postcards/kyoto.png',
      name: 'kyoto.png',
      mime: null,
      size: 48_211,
      file: null,
      pictures: [640, 1280].map((edge) => ({
        w: edge,
        fn: 'storage::readForMessage',
        payload: {
          bucket: 'acme-media',
          key: 'postcards/kyoto.png',
          etag: '"acme-media-postcards/kyoto.png"',
          edge,
        },
        key: '"acme-media-postcards/kyoto.png"',
      })),
      over: null,
      said: null,
      where: 'acme-media,',
      when: Date.parse(s.files[0].last_modified),
      alone: true,
    })
    expect(h.items('wall')[1]).toMatchObject({
      name: 'notes.md',
      pictures: null,
      file: { fn: 'storage::readForMessage', payload: { bucket: 'reports', key: 'notes.md' } },
    })
    expect(s.asked.some((a) => a.fn === 'readForMessage')).toBe(false)
    // The page's own name is its title, for who hears it and for the way back.
    expect(h.prop('storage', 'title')).toBe('Storage')
  })

  it('opens on what it showed last until the engine answers, and then keeps nothing of it', async () => {
    const was = { files: [file('reports', 'gone.png', 500)], buckets: [] }
    let answer: () => void = () => {}
    const { h } = await shop(
      { after: new Promise<void>((r) => (answer = r)) },
      { storage: { latest: was as never, buckets: [bucket('reports')] as never } },
    )
    await h.mount('root')
    expect(names(h)).toEqual(['gone.png'])
    answer()
    await h.settle()
    expect(names(h)[0]).toBe('kyoto.png')
    expect(names(h)).not.toContain('gone.png')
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
    expect(names(h)).toEqual(many(450).map((f) => f.key.slice(2)))
  })

  it('asks one question for a new file and sends one piece, whatever the wall holds', async () => {
    const { h, s } = await shop({ files: many(450) })
    await h.mount('root')
    await h.emit('wall', 'endReached')
    s.asked.length = 0
    const before = h.ops.length
    s.files = [file('acme-media', 'new.png', 0), ...s.files]
    await h.emitObserved('storage::on-latest-changed', { event_id: '1', bucket: 'acme-media' })
    expect(s.asked.filter((a) => a.fn === 'latestObjects' && !a.ask.per_bucket)).toHaveLength(1)
    expect(names(h)[0]).toBe('new.png')
    // One item of 451: another place for every other piece is the app's to find.
    const LIST_SPLICE = 8
    const splices = h.ops.slice(before).filter((op) => op[0] === LIST_SPLICE)
    expect(splices.map((op) => [...op.slice(2, 4), (op[4] as unknown[]).length])).toEqual([[0, 0, 1]])
  })

  it('asks for the piece selected in the large place, and opens the one opened', async () => {
    const { h } = await shop()
    await h.mount('root')
    expect(h.prop('wall', 'lead') ?? null).toBeNull()
    await h.emit('wall', 'select', ['reports/notes.md'])
    expect(h.prop('wall', 'lead')).toBe('reports/notes.md')
    expect(h.deck.map((c) => c.name)).toEqual(['root'])
    await h.emit('wall', 'open', ['reports/notes.md'])
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { bucket: 'reports', key: 'notes.md' } })
  })

  it('shows a folded run as its folder', async () => {
    const { h } = await shop({
      files: [file('reports', 'nightly/0412.log', 1, { rest: { prefix: 'nightly/', files: 1048 } })],
    })
    await h.mount('root')
    expect(h.items('wall')[0]).toMatchObject({
      over: { title: '+1,048', detail: 'nightly' },
      said: '0412.log, and 1,048 more in nightly',
      alone: false,
    })
    await h.emit('wall', 'open', ['reports/nightly/0412.log'])
    expect(h.deck.at(-1)).toMatchObject({ name: 'folder', params: { bucket: 'reports', prefix: 'nightly/' } })
  })

  it('has a menu for each file, and says how the app counts those that arrive meanwhile', async () => {
    const titles: unknown[] = []
    const { h } = await shop({}, { ui: { actionMenu: (m: any) => -titles.push(m.title) } })
    await h.mount('root')
    await h.emit('wall', 'longPress', ['reports/notes.md'])
    expect(titles).toHaveLength(1)
    expect(h.prop('wall', 'arrived')).toEqual({ one: '1 new file', many: '{n} new files' })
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

describe('a bucket’s colour', () => {
  it('is its name’s, by the rule of an Avatar', () => {
    // The sums of the letters: 1015, 760, 321.
    expect(['acme-media', 'reports', 'quay'].map(hueOf)).toEqual(
      ['acme-media', 'reports', 'quay'].map(
        (n) =>
          ['blue', 'purple', 'teal', 'green', 'amber', 'rose'][[...n].reduce((a, c) => a + c.charCodeAt(0), 0) % 6],
      ),
    )
    expect(new Set('abcdef'.split('').map(hueOf)).size).toBe(6)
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
    expect(h.items('wall')[0]).toMatchObject({ name: 'kyoto.png', where: 'postcards,' })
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
