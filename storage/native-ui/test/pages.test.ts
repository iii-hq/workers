/** A folder, a file and the bucket editor, in the VM. */
import { describe, expect, it } from 'vitest'
import { hasPages, shownAs } from '../src/kinds'
import { copyName, wrongWith } from '../src/names'
import { sizeOf } from '../src/words'
import { bucket, file, NARROW, shop } from './shop'

const FOLDER = { bucket: 'acme-media', prefix: 'scans/' }
const files = () => [
  file('acme-media', 'scans/page-10.md', 1, { size: 900 }),
  file('acme-media', 'scans/page-2.jpg', 50, { size: 5_000_000 }),
  file('acme-media', 'scans/Page-1.jpg', 30, { size: 48_000 }),
  file('acme-media', 'scans/old/a.txt', 90),
  file('acme-media', 'scans/', 100, { size: 0 }),
]
const names = (h: { items(t: string): unknown[] }) => (h.items('entries') as { name: string }[]).map((r) => r.name)
/** Answers the menus by the label of the item. */
const picks = (...labels: string[]) => ({
  actionMenu: (m: any) => {
    const label = labels.shift()
    return m.actions.findIndex((a: any) => a.label === label)
  },
})

describe('a folder', () => {
  it('has its folders, then its files by name, a number by its value, and never its own marker', async () => {
    const { h } = await shop({ files: files() })
    await h.mount('folder', FOLDER)
    expect(names(h)).toEqual(['old', 'Page-1.jpg', 'page-2.jpg', 'page-10.md'])
    expect(h.items('entries')[1]).toMatchObject({
      size: '46 KB',
      at: Date.parse(files()[2].last_modified),
      icon: 'image',
    })
  })

  it('sorts by size and by date, the largest and the newest first', async () => {
    const { h } = await shop({ files: files() }, { ui: picks('Size', 'Date') })
    await h.mount('folder', FOLDER)
    await h.press('sort')
    expect(names(h)).toEqual(['old', 'page-2.jpg', 'Page-1.jpg', 'page-10.md'])
    await h.press('sort')
    expect(names(h)).toEqual(['old', 'page-10.md', 'Page-1.jpg', 'page-2.jpg'])
  })

  it('is read to its end, a thousand at a time, with the first thousand on screen before the rest', async () => {
    const all = Array.from({ length: 2500 }, (_, i) => file('acme-media', `scans/${i}.jpg`, i))
    const { h, s } = await shop({ files: all })
    await h.mount('folder', FOLDER)
    expect(s.asked.filter((a) => a.fn === 'listObjects').map((a) => a.ask.cursor ?? null)).toEqual([
      null,
      '1000',
      '2000',
    ])
    expect(names(h)).toEqual(all.map((_, i) => `${i}.jpg`))
  })

  it('has the details of a file beside it, and opens it with a second press', async () => {
    const { h } = await shop({ files: files() })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-2.jpg')
    expect(h.prop('folder', 'showDetail')).toBe(true)
    expect(h.prop('beside', 'title')).toBe('page-2.jpg')
    expect(h.findAll({ type: 'Text' }, { within: h.find('details').id }).map((t) => t.props?.text)).toEqual(
      expect.arrayContaining(['Picture (JPG)', '4.8 MB (5,000,000 bytes)', 'acme-media/scans/page-2.jpg']),
    )
    await h.itemPress('entries', 'scans/page-2.jpg')
    expect(h.deck.at(-1)).toMatchObject({ name: 'file' })
  })

  it('opens a file at once on a narrow page', async () => {
    const { h } = await shop({ files: files() }, { env: NARROW })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-2.jpg')
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { key: 'scans/page-2.jpg' } })
  })

  it('renames a file without ever writing over another', async () => {
    const typed = ['page-10.md', 'cover.jpg']
    const asked: any[] = []
    const { h, s } = await shop(
      { files: files() },
      {
        ui: { ...picks('Rename…'), prompt: (p) => (asked.push(p) ? (typed.shift() ?? null) : null) },
      },
    )
    await h.mount('folder', FOLDER)
    await h.itemLongPress('entries', 'scans/page-2.jpg')
    expect(asked.map((a) => a.message ?? null)).toEqual([null, 'There’s already a “page-10.md” in this folder.'])
    expect(s.asked.find((a) => a.fn === 'moveObject')?.ask).toEqual({
      bucket: 'acme-media',
      source_key: 'scans/page-2.jpg',
      key: 'scans/cover.jpg',
      if_none_match: '*',
    })
  })

  it('duplicates a file beside itself', async () => {
    const { h, s } = await shop({ files: files() }, { ui: picks('Duplicate') })
    await h.mount('folder', FOLDER)
    await h.itemLongPress('entries', 'scans/page-2.jpg')
    expect(s.asked.find((a) => a.fn === 'copyObject')?.ask).toMatchObject({
      key: 'scans/page-2-copy.jpg',
      if_none_match: '*',
    })
  })

  it('deletes a file only after a yes, and says why when it can’t', async () => {
    let yes = false
    const { h, s } = await shop(
      { files: files(), fails: { deleteObject: { code: 'PROVIDER_ERROR', message: 'The disk is full' } } },
      { ui: { actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Delete…'), confirm: () => yes } },
    )
    await h.mount('folder', FOLDER)
    await h.itemLongPress('entries', 'scans/page-2.jpg')
    expect(s.asked.some((a) => a.fn === 'deleteObject')).toBe(false)
    yes = true
    await h.itemLongPress('entries', 'scans/page-2.jpg')
    expect(h.toasts.at(-1)).toMatchObject({ text: 'The disk is full', kind: 'error' })
  })

  it('offers no change in a read-only bucket', async () => {
    const menus: string[][] = []
    const { h } = await shop(
      { files: files(), buckets: [bucket('acme-media', { read_only: true })] },
      {
        ui: { actionMenu: (m: any) => menus.push(m.actions.map((a: any) => a.label)) && -1 },
      },
    )
    await h.mount('root')
    await h.mount('folder', FOLDER)
    await h.itemLongPress('entries', 'scans/page-2.jpg')
    expect(menus[0]).toEqual(['View', 'Save as…', 'Copy link', 'Copy path', 'Show in its folder', 'Details'])
    expect(h.prop('new-folder', 'visible')).toBe(false)
  })

  it('makes a folder in it', async () => {
    const { h, s } = await shop({ files: files() }, { ui: { prompt: () => ' prints ' } })
    await h.mount('folder', FOLDER)
    await h.press('new-folder')
    expect(s.asked.find((a) => a.fn === 'putObject')?.ask).toEqual({
      bucket: 'acme-media',
      key: 'scans/prints/',
      body_base64: '',
      if_none_match: '*',
    })
  })

  it('says it is empty', async () => {
    const { h } = await shop({ files: [] })
    await h.mount('folder', FOLDER)
    expect(h.prop('empty', 'title')).toBe('This folder is empty')
  })

  it.each([
    ['UNKNOWN_BUCKET', undefined, 'Bucket not found', ['do-buckets']],
    ['BUCKET_UNAVAILABLE', 'config', 'The bucket’s settings aren’t valid', ['do-edit', 'do-again']],
    ['PROVIDER_ERROR', undefined, 'Couldn’t read this folder', ['do-again']],
  ])('that can’t be read says why (%s)', async (code, stage, title, does) => {
    const { h, s } = await shop({
      files: files(),
      fails: { listObjects: { code, message: 'why', ...(stage ? { stage } : {}) } },
    })
    await h.mount('folder', FOLDER)
    expect(h.prop('problem', 'title')).toBe(title)
    const buttons = h.findAll({ type: 'Button' }).map((b) => String(b.props?.testTag))
    expect(buttons.filter((tag) => tag.startsWith('do-'))).toEqual(does)
    if (!does.includes('do-again')) return
    s.fails = {}
    await h.press('do-again')
    expect(names(h)).toHaveLength(4)
  })
})

describe('a file', () => {
  it.each([
    ['a.png', 1000, 'picture'],
    ['a.heic', 1000, 'none'],
    ['a.png', 9 * 1024 * 1024, 'none'],
    ['a.mp4', 1000, 'video'],
    ['a.mov', 1000, 'none'],
    ['a.md', 1000, 'viewer'],
    ['a.svg', 1000, 'viewer'],
    ['a.pdf', 90_000_000, 'viewer'],
    ['a.fig', 1000, 'viewer'],
  ])('%s of %s bytes is shown as %s', (key, size, as) => {
    expect(shownAs({ key, size })).toBe(as)
  })

  it('beside a list has pages when the viewer has some for it, else its face', () => {
    const paged = ['a.pdf', 'a.md', 'a.csv', 'a.log', 'a.rs', 'a.svg', 'a.zip', 'a.fig', 'a.mp3', 'a.tar', 'a.png']
    expect(paged.filter((key) => hasPages({ key, size: 9 })).join(' ')).toBe('a.pdf a.md a.csv a.log a.rs a.svg a.zip')
    expect(hasPages({ key: 'plan', size: 9, content_type: 'text/plain; charset=utf-8' })).toBe(true)
  })

  it('has its size in the words of the app, which says it too', () => {
    const said = [0, 1023, 1024, 1536, 87_534_985, 1024 ** 2 * 10.9, 2 * 1024 ** 3].map(sizeOf)
    expect(said).toEqual(['0 B', '1023 B', '1 KB', '1.5 KB', '83 MB', '10 MB', '2 GB'])
  })

  const page = (key: string, size = 40) => ({
    bucket: 'reports',
    key,
    etag: '"e"',
    size,
    at: '2026-12-30T18:00:00Z',
    type: null,
  })

  it('is duplicated as often as one likes, each copy with the next name', async () => {
    const menu = { ui: { actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Duplicate') } }
    const { h, s } = await shop(
      { files: [file('reports', 'x/week.md', 1), file('reports', 'x/week-copy.md', 2)] },
      menu,
    )
    await h.mount('file', page('x/week.md'))
    for (const _ of [1, 2, 3]) await h.press('more')
    expect(s.files.map((f) => f.key).slice(2)).toEqual(['x/week-copy-2.md', 'x/week-copy-3.md', 'x/week-copy-4.md'])
    expect(h.toasts).toEqual([])
    // Another failure is said, once.
    s.fails.copyObject = { code: 'BUCKET_READ_ONLY', message: 'no' }
    s.asked.length = 0
    await h.press('more')
    expect(s.asked.filter((a) => a.fn === 'copyObject')).toHaveLength(1)
    expect(h.toasts).toHaveLength(1)
  })

  it('that is a picture is that picture, whole, and can be enlarged', async () => {
    const { h } = await shop()
    await h.mount('file', page('kyoto.png'))
    expect(h.find('picture').props).toMatchObject({
      zoom: true,
      file: { fn: 'storage::readForMessage', payload: { key: 'kyoto.png', etag: '"e"' } },
    })
  })

  it('that is anything else is given to the app’s viewer, in the version that the page knows', async () => {
    const { h, s } = await shop()
    await h.mount('file', page('week.md', 300_000))
    expect(h.find('viewer').props).toMatchObject({
      name: 'week.md',
      size: 300_000,
      file: { fn: 'storage::readForMessage', payload: { bucket: 'reports', key: 'week.md', etag: '"e"' }, key: '"e"' },
      more: { before: false, after: false },
    })
    // The script reads nothing of it, and has nothing to go to.
    expect(s.asked.map((a) => a.fn)).not.toContain('readForMessage')
    expect(h.findAll({}).some((n) => n.props?.testTag === 'after')).toBe(false)
  })

  it('without a viewer has the page’s own words, and downloads', async () => {
    const { h } = await shop()
    await h.mount('file', page('plan.fig'))
    expect(h.prop('no-preview', 'title')).toBe('No preview')
    await h.press('download')
    expect(h.toasts).toEqual([{ kind: 'success', text: 'Saved to Downloads/iii/plan.fig' }])
    expect(h.saved).toHaveLength(1)
  })

  it('goes on to the ones that were beside it in its folder, in the order they had there', async () => {
    const { h } = await shop({ files: files() })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-10.md')
    // Beside the list it waits until the arrows rest.
    expect(h.find('beside-file').props).toMatchObject({
      rest: true,
      name: 'page-10.md',
      file: { key: expect.any(String) },
    })
    await h.press('open')
    // Page-1.jpg, page-2.jpg, page-10.md: the last.
    expect(h.prop('viewer', 'more')).toEqual({ before: true, after: false })
    expect(h.prop('after', 'enabled')).toBe(false)
    await h.emit('viewer', 'step', [1])
    expect(h.prop('file', 'title')).toBe('page-10.md')
    await h.emit('viewer', 'step', [-1])
    expect(h.prop('file', 'title')).toBe('page-2.jpg')
    expect(h.find('picture').props?.file).toMatchObject({ payload: { key: 'scans/page-2.jpg' } })
    // A picture has no step of its own: the arrows are the page's.
    await h.shortcut('arrowright')
    expect(h.prop('viewer', 'name')).toBe('page-10.md')
    await h.shortcut('arrowright')
    await h.shortcut('arrowleft')
    expect(h.prop('file', 'title')).toBe('page-2.jpg')
    await h.press('after')
    expect(h.prop('viewer', 'name')).toBe('page-10.md')
  })

  it('that somebody wrote again is asked about again, and shown as it is now', async () => {
    const { h, s } = await shop({ files: [file('reports', 'week.md', 1, { etag: '"new"', size: 9 })] })
    await h.mount('file', page('week.md'))
    await h.emit('viewer', 'error', ['invocation_failed: {"code":"SOURCE_CHANGED","message":"It changed"}'])
    expect(h.find('viewer').props).toMatchObject({ size: 9, file: { key: '"new"', payload: { etag: '"new"' } } })
    // Written on and on, or the worker's word against the bucket's: it stops asking.
    for (let i = 0; i < 9; i++) await h.emit('viewer', 'error', ['invocation_failed: {"code":"SOURCE_CHANGED"}'])
    expect(s.asked.filter((a) => a.fn === 'headObject')).toHaveLength(3)
    // Another failure asks for nothing.
    s.asked.length = 0
    await h.emit('viewer', 'error', ['unsupported: damaged'])
    expect(s.asked).toEqual([])
  })

  it('known only by its name asks what it is first', async () => {
    const { h, s } = await shop()
    await h.mount('file', { bucket: 'acme-media', key: 'postcards/kyoto.png' })
    expect(s.asked.map((a) => a.fn)).toContain('headObject')
    expect(h.find('picture')).toBeTruthy()
  })

  it('that went away says so', async () => {
    const { h } = await shop({ fails: { headObject: { code: 'PROVIDER_ERROR', message: 'It isn’t there' } } })
    await h.mount('file', { bucket: 'acme-media', key: 'gone.png' })
    expect(h.prop('problem', 'title')).toBe('Couldn’t open this file')
  })
})

describe('the bucket editor', () => {
  it('makes a bucket on the engine’s disk', async () => {
    const { h, s } = await shop()
    await h.mount('editor', {})
    await h.press('system-local')
    expect(h.prop('save', 'enabled')).toBe(false)
    await h.type('name', 'Acme Media')
    expect(h.prop('name', 'error')).toContain('lowercase letters')
    await h.type('name', 'reports')
    expect(h.prop('name', 'error')).toBe('There’s already a bucket called “reports”.')
    await h.type('name', 'prints')
    await h.press('save')
    expect(s.asked.find((a) => a.fn === 'saveBucket')?.ask).toEqual({ name: 'prints', bucket: { provider: 'local' } })
  })

  it('sends back the keys it can’t see as they came', async () => {
    const { h, s } = await shop()
    await h.mount('editor', { name: 'reports' })
    expect(h.prop('bucket-id', 'value')).toBe('media')
    await h.type('bucket-id', 'media-2')
    await h.press('save')
    expect(s.asked.find((a) => a.fn === 'saveBucket')?.ask).toEqual({
      name: 'reports',
      previous_name: 'reports',
      bucket: {
        provider: 'r2',
        account_id: 'acme',
        secret_access_key: '__redacted__',
        access_key_id: 'secret://ACME_R2',
        bucket: 'media-2',
      },
    })
  })

  it('never lets a new one of a cloud be saved without the keys it can’t take', async () => {
    const { h } = await shop()
    await h.mount('editor', {})
    await h.press('system-r2')
    await h.type('name', 'prints')
    await h.type('account', 'acme')
    expect(h.prop('lacks', 'text')).toBe('It needs its keys, which this page can’t take yet.')
    expect(h.prop('save', 'enabled')).toBe(false)
    expect(h.find('keys')).toBeTruthy()
  })

  it('tests before it saves, and says what the worker said', async () => {
    const { h, s } = await shop()
    await h.mount('editor', { name: 'reports' })
    await h.press('test')
    expect(h.prop('tried', 'headline')).toBe('It works')
    s.fails = { testBucket: { code: 'PROVIDER_ERROR', message: 'No route' } }
    await h.press('test')
    expect(h.find('tried').props).toMatchObject({ headline: 'It didn’t work', detail: 'No route' })
  })
})

describe('a name', () => {
  const free = () => false
  it.each([
    ['a/b', 'A name can’t contain “/”.'],
    ['a\\b', 'A name can’t contain “\\” or control characters.'],
    ['..', 'A name can’t be “.” or “..”.'],
    ['%2E%2e', 'A name can’t be “.” or “..”.'],
    [' ', 'Give it a name.'],
    ['.iii-storage', '“.iii-storage” at the top of a bucket is kept for the engine’s storage.'],
    ['é'.repeat(512), 'This name is too long for the bucket.'],
    ['são paulo.png', null],
  ])('%s', (name, wrong) => {
    expect(wrongWith(name, '', free)).toBe(wrong)
  })

  it('of a copy keeps its ending', () => {
    expect(copyName('a.tar.gz', free)).toBe('a-copy.tar.gz')
    expect(copyName('.env', (n) => n === '.env-copy')).toBe('.env-copy-2')
  })
})
