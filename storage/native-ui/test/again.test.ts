/** A file that somebody writes again while it is shown, and the ones beside it as their folder changes. */
import { describe, expect, it } from 'vitest'
import { file, type Shop, shop } from './shop'

const CHANGED = ['invocation_failed: {"code":"SOURCE_CHANGED"}']
const files = () => [file('reports', 'x/b.md', 1), file('reports', 'x/c.md', 2)]
const FOLDER = { bucket: 'reports', prefix: 'x/' }
/** The menu's "Save as…". */
const SAVES = { ui: { actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Save as…') } }
const writes = (s: Shop, key: string, etag: string, size = 9) => {
  s.files = s.files.map((f) => (f.key === key ? { ...f, etag, size } : f))
}
const told = { event_id: '1', bucket: 'reports' }

describe('a file written again while it is shown', () => {
  it.each([
    ['a list', 'list', 'entries'],
    ['the columns', 'columns', 'column-x/'],
  ])('is the one that the menu beside %s takes', async (_, folders, rows) => {
    const { h, s } = await shop({ files: files() }, { ...SAVES, storage: { folders } })
    await h.mount('folder', FOLDER)
    await h.itemPress(rows, 'x/b.md')
    writes(s, 'x/b.md', '"new"')
    await h.emit('beside-file', 'error', CHANGED)
    await h.press('file-more')
    await h.press('download')
    expect(h.saved.map((it: any) => it.file.payload.etag)).toEqual(['"new"', '"new"'])
  })

  it('is the one of its whole page: the viewer, the details and the menu', async () => {
    const { h, s } = await shop({ files: files() }, SAVES)
    await h.mount('file', { bucket: 'reports', key: 'x/b.md', etag: '"old"', size: 40, at: '2026-12-30T18:00:00Z' })
    writes(s, 'x/b.md', '"new"')
    await h.emit('viewer', 'error', CHANGED)
    expect(h.prop('viewer', 'size')).toBe(9)
    await h.press('info')
    const said = h.findAll({ type: 'Text' }).map((t) => t.props?.text)
    expect(said).toContain('9 B')
    expect(said).toContain('new')
    await h.press('more')
    expect(h.saved.map((it: any) => it.file.payload.etag)).toEqual(['"new"'])
  })

  it('stays as it is now when the answer about the one before it comes late', async () => {
    let answer = () => {}
    const { h, s } = await shop({
      files: files(),
      heads: {
        'x/b.md': new Promise<void>((done) => {
          answer = done
        }),
      },
    })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'x/b.md')
    await h.press('open')
    writes(s, 'x/b.md', '"new b"', 7)
    writes(s, 'x/c.md', '"new c"', 9)
    await h.emit('viewer', 'error', CHANGED)
    await h.shortcut('arrowright')
    await h.emit('viewer', 'error', CHANGED)
    expect(h.find('viewer').props).toMatchObject({ name: 'c.md', size: 9, file: { key: '"new c"' } })
    answer()
    await h.tick(0)
    expect(h.find('viewer').props).toMatchObject({ name: 'c.md', size: 9, file: { key: '"new c"' } })
  })

  it('stays as its folder has it when the answer about the version before comes late', async () => {
    let answer = () => {}
    const { h, s } = await shop({
      files: files(),
      heads: {
        'x/b.md': new Promise<void>((done) => {
          answer = done
        }),
      },
    })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'x/b.md')
    writes(s, 'x/b.md', '"second"', 2)
    await h.emit('beside-file', 'error', CHANGED)
    writes(s, 'x/b.md', '"third"', 3)
    await h.emitObserved('storage::on-latest-changed', told)
    await h.tick(1000)
    answer()
    await h.tick(0)
    expect(h.find('beside-file').props).toMatchObject({ size: 3, file: { key: '"third"' } })
  })
})

describe.each([
  ['a picture', 'a.png', 'picture', 'file'],
  ['a film', 'a.mp4', 'video', 'src'],
])('%s written again', (_, key, piece, prop) => {
  it('is shown as it is now', async () => {
    const { h } = await shop({ files: [file('reports', key, 1, { etag: '"new"' })] })
    await h.mount('file', { bucket: 'reports', key, etag: '"old"', size: 40, at: '2026-12-30T18:00:00Z' })
    await h.emit(piece, 'error', CHANGED)
    expect(h.find(piece).props?.[prop]).toMatchObject({ key: '"new"', payload: { etag: '"new"' } })
  })
})

describe('the arrows of a file whose folder has a new one before it', () => {
  const before = async () => {
    const { h, s } = await shop({ files: files() })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'x/b.md')
    await h.press('open')
    expect(h.prop('viewer', 'more')).toEqual({ before: false, after: true })
    s.files = [file('reports', 'x/a.md', 0), ...files()]
    await h.emitObserved('storage::on-latest-changed', told)
    await h.tick(1000)
    return h
  }

  it('go on from where it is now', async () => {
    const h = await before()
    await h.shortcut('arrowright')
    expect(h.prop('file', 'title')).toBe('c.md')
    for (const title of ['b.md', 'a.md', 'a.md']) {
      await h.shortcut('arrowleft')
      expect(h.prop('file', 'title')).toBe(title)
    }
  })

  it('are said to go there', async () => {
    const h = await before()
    expect(h.prop('viewer', 'more')).toEqual({ before: true, after: true })
    expect(h.prop('before', 'enabled')).toBe(true)
  })
})

describe('a picture that can’t be drawn', () => {
  it('says nothing of the one with its name in another bucket', async () => {
    const { h } = await shop({ files: [file('acme-media', 'image.png', 1), file('reports', 'image.png', 2)] })
    await h.mount('root')
    await h.emit('wall', 'open', ['acme-media/image.png'])
    await h.emit('picture', 'error', ['damaged'])
    expect(h.prop('no-preview', 'title')).toBe('No preview')
    await h.shortcut('arrowright')
    expect(h.prop('file', 'subtitle')).toBe('reports')
    expect(h.find('picture').props?.file).toMatchObject({ payload: { bucket: 'reports', key: 'image.png' } })
    // The one that failed still does.
    await h.shortcut('arrowleft')
    expect(h.prop('no-preview', 'title')).toBe('No preview')
  })
})
