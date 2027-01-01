/** The message in the VM: what is drawn for one file and for several, narrow and wide, and what its buttons do. */
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, inject, it } from 'vitest'

const put = (key: string, size = 48_210, more: object = {}) => ({
  fn: 'storage::putObject',
  input: { bucket: 'shop', key },
  output: { etag: `"${key}"`, size, uri: `iii://storage/shop/${key}` },
  ...more,
})

type Asked = { offset: number; length: number } & Record<string, unknown>

const PICTURE = Buffer.from('a picture')

/** As the worker's own (src/handlers/read_for_message.rs). */
const part = ({ offset, length }: Asked) => ({
  data: PICTURE.subarray(offset, offset + length).toString('base64'),
  size: PICTURE.length,
  mime: 'image/png',
})

const host = (asked: Asked[] = []) =>
  createTestHost({
    bundle: inject('bundle'),
    ns: 'storage',
    calls: {
      'storage::readForMessage': (a: unknown) => {
        asked.push(a as Asked)
        return part(a as Asked)
      },
    },
  })

const text = (h: TestHost, tag: string) => h.prop(tag, 'text')
const types = (h: TestHost, type: string) => h.findAll({ type })

describe('a file', () => {
  it('is declared for every function that puts one', async () => {
    const h = await host()
    expect(h.ready.messages).toEqual([
      {
        id: 'file',
        of: ['putObject', 'uploadFinish', 'completeMultipartUpload', 'copyObject', 'moveObject'].map(
          (fn) => `storage::${fn}`,
        ),
        when: 'done',
        catalog: 10,
        reads: ['storage::readForMessage'],
      },
    ])
  })

  it('that is a picture is that picture, with its name, how big it is and where', async () => {
    const asked: Asked[] = []
    const h = await host(asked)
    const m = await h.mountMessage('file', [put('mug.png')])
    const [picture] = types(h, 'Image')
    expect(picture.props).toMatchObject({ height: 300, width: -1, fit: 'cover', a11yLabel: 'mug.png' })
    await h.readFile(picture.id)
    expect(asked[0]).toMatchObject({ bucket: 'shop', key: 'mug.png', etag: '"mug.png"', edge: 1280 })
    expect([text(h, 'name'), text(h, 'detail')]).toEqual(['mug.png', '48 KB in shop'])
    expect(h.messageShows(m)).toEqual({ shows: 'view', text: 'mug.png, 48 KB in shop', left: [] })
  })

  it('that is a video plays, whole and not a light copy', async () => {
    const h = await host()
    await h.mountMessage('file', [put('checkout.mp4', 6_200_000)])
    const [video] = types(h, 'Video')
    expect(video.props).toMatchObject({ height: 300, label: 'checkout.mp4' })
    expect(JSON.stringify(video.props?.src)).not.toContain('edge')
    expect(text(h, 'detail')).toBe('6.2 MB in shop')
  })

  it('of any other kind is its name', async () => {
    const h = await host()
    await h.mountMessage('file', [put('may.pdf')])
    expect([types(h, 'Image'), types(h, 'Video'), types(h, 'ListRow')]).toEqual([[], [], []])
    expect(text(h, 'name')).toBe('may.pdf')
  })

  it('opens in Storage, from its button and from the picture', async () => {
    const h = await host()
    await h.mountMessage('file', [put('mug.png')])
    await h.press('open')
    await h.press(types(h, 'Image')[0].id)
    expect(h.opened).toEqual(['iii://storage/shop/mug.png', 'iii://storage/shop/mug.png'])
    expect(h.errors).toEqual([])
  })

  it('has its link copied, and says so for a moment', async () => {
    const h = await host()
    await h.mountMessage('file', [put('mug.png')])
    await h.press('copy')
    expect(h.clipboard).toEqual(['iii://storage/shop/mug.png'])
    expect(text(h, 'copy')).toBe('Copied')
    await h.tick(2000)
    expect(text(h, 'copy')).toBe('Copy link')
  })

  it('is lower on a phone, with Open alone', async () => {
    const h = await host()
    const m = await h.mountMessage('file', [put('mug.png')], { w: 300 })
    expect(types(h, 'Image')[0].props?.height).toBe(188)
    expect(h.findAll('copy')).toEqual([])
    await h.resizeMessage(m, 660)
    expect(types(h, 'Image')[0].props?.height).toBe(300)
    expect(h.findAll('copy')).toHaveLength(1)
  })

  it('that was replaced or deleted says so, and keeps its name', async () => {
    const h = await host()
    await h.mountMessage('file', [put('mug.png')])
    const failed = async (why: string) => h.emit(types(h, 'Image')[0].id, 'error', [why])
    await failed('offline: no connection')
    expect(types(h, 'Image')).toHaveLength(1)
    await failed('handler: {"code":"SOURCE_CHANGED","bucket":"shop","key":"mug.png"}')
    expect(types(h, 'Image')).toEqual([])
    expect([text(h, 'name'), text(h, 'detail')]).toEqual(['mug.png', 'Changed or removed since'])
  })
})

describe('several files of one answer', () => {
  const rows = (h: TestHost) => types(h, 'ListRow').map((r) => [r.props?.title, r.props?.subtitle])

  it('are one message: pictures and videos drawn, the others by name', async () => {
    const h = await host()
    await h.mountMessage('file', [put('mug.png'), put('may.pdf', 900_000), put('checkout.mp4', 6_200_000)])
    expect([types(h, 'Image').length, types(h, 'Video').length]).toEqual([1, 1])
    expect(rows(h)).toEqual([['may.pdf', '900 KB']])
    expect([text(h, 'name'), text(h, 'detail')]).toEqual(['3 files', '7.1 MB in shop'])
    await h.press('open')
    expect(h.opened).toEqual(['iii://storage/shop'])
  })

  it('come one by one without drawing again what is there', async () => {
    const h = await host()
    const m = await h.mountMessage('file', [put('a.png'), put('b.png')])
    const before = types(h, 'Image').map((n) => n.id)
    await h.setMessageCalls(m, [put('a.png'), put('b.png'), put('may.pdf')])
    expect(types(h, 'Image').map((n) => n.id)).toEqual(before)
    expect(text(h, 'name')).toBe('3 files')
  })

  /** As tall as it can be: tiles, rows of 60 dp and the band. */
  it.each([
    ['one', ['a.png']],
    ['two', ['a.png', 'b.png']],
    ['three', ['a.png', 'b.png', 'c.png']],
    ['forty', Array.from({ length: 40 }, (_, i) => `${i}.png`)],
    ['forty of both kinds', Array.from({ length: 40 }, (_, i) => `${i}.${i % 2 ? 'png' : 'pdf'}`)],
    ['forty with no picture', Array.from({ length: 40 }, (_, i) => `${i}.pdf`)],
  ])('%s of them fit in a message, at any width', async (_, keys) => {
    for (const w of [300, 420, 660]) {
      const h = await host()
      await h.mountMessage(
        'file',
        keys.map((key) => put(key)),
        { w },
      )
      const heights = types(h, 'Image').map((n) => Number(n.props?.height))
      const lines: number[] = []
      if (heights.length % 2) lines.push(heights.shift() as number)
      for (let i = 0; i < heights.length; i += 2) lines.push(heights[i])
      const all = lines.reduce((sum, h) => sum + h + 2, 0) + rows(h).length * 60 + 80
      expect(all, `${w}`).toBeLessThanOrEqual(480)
    }
  })

  it('in more than one bucket have no one place to open', async () => {
    const h = await host()
    const other = { ...put('b.pdf'), input: { bucket: 'press', key: 'b.pdf' } }
    await h.mountMessage('file', [put('a.pdf'), other])
    expect(h.findAll('open')).toEqual([])
    await h.press({ type: 'ListRow', title: 'b.pdf' })
    expect(h.opened).toEqual(['iii://storage/press/b.pdf'])
  })
})

describe('in the bundle that has Storage’s pages', () => {
  const answers = (asked: Asked[] = []) => ({
    'storage::readForMessage': (a: unknown) => {
      asked.push(a as Asked)
      return part(a as Asked)
    },
    'storage::headObject': () => ({
      size: 9,
      etag: '"e"',
      last_modified: '2026-12-30T18:00:00Z',
      content_type: 'image/png',
    }),
    'storage::listObjects': () => ({ objects: [], common_prefixes: [], next_cursor: null }),
    'storage::latestObjects': () => ({ objects: [], next_cursor: null, buckets: [] }),
    'storage::listBuckets': () => ({ buckets: [] }),
  })
  const withPages = (more: object = {}) =>
    createTestHost({ bundle: inject('screens'), ns: 'storage', calls: answers(), ...more })
  const opens = async (h: TestHost, puts: ReturnType<typeof put>[], ...presses: (string | number)[]) => {
    await h.mountMessage('file', puts)
    for (const at of presses.length ? presses : ['open']) await h.press(at)
    // The root is under it, as when the person opens Storage first.
    return h.deck.slice(1).map(({ name, params }) => ({ name, params }))
  }

  it('is the same message', async () => {
    const [one, other] = [await host(), await withPages()]
    expect(other.ready.messages).toEqual(one.ready.messages)
  })

  it('stays small', () => {
    // The size at which the build warns.
    expect(inject('screensBytes')).toBeLessThan(128 * 1024)
  })

  it('opens the page of the file, the folder or the bucket', async () => {
    const h = await withPages()
    expect(await opens(h, [put('postcards/may #1.png')])).toEqual([
      { name: 'file', params: { bucket: 'shop', key: 'postcards/may #1.png' } },
    ])
    expect(h.find('picture')).toBeTruthy()
    expect(h.opened).toEqual([])
    expect(await opens(await withPages(), [put('a b/x.pdf'), put('a b/y.pdf')])).toEqual([
      { name: 'folder', params: { bucket: 'shop', prefix: 'a b/' } },
    ])
    expect(await opens(await withPages(), [put('x.pdf'), put('a/y.pdf')])).toEqual([
      { name: 'bucket', params: { bucket: 'shop' } },
    ])
  })

  it('goes to the app’s own Storage where the app doesn’t draw the pages', async () => {
    const h = await withPages({ autoInit: false })
    const app = h as unknown as { _enqueue(entry: unknown): void; initInfo(): object }
    app._enqueue([1, { ...app.initInfo(), catalog: 10 }])
    expect(await opens(h, [put('mug.png')])).toEqual([])
    expect(h.opened).toEqual(['iii://storage/shop/mug.png'])
  })
})
