/** A file that is no longer there, or no longer the same: nothing of a page goes on showing it. */
import { describe, expect, it } from 'vitest'
import { file, type Shop, shop } from './shop'

const files = () => [
  file('acme-media', 'scans/page-1.jpg', 30),
  file('acme-media', 'scans/page-2.jpg', 50),
  file('acme-media', 'scans/page-10.md', 5),
]
const FOLDER = { bucket: 'acme-media', prefix: 'scans/' }
/** Its menu's "Delete…", and a yes. */
const DELETES = {
  ui: { actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Delete…'), confirm: () => true },
}
const gone = (s: Shop, key: string) => {
  s.files = s.files.filter((f) => f.key !== key)
}

describe('a file deleted on its page', () => {
  it('leaves the details beside its folder', async () => {
    const { h } = await shop({ files: files() }, DELETES)
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-2.jpg')
    await h.press('open')
    await h.press('more')
    expect(h.deck.map((c) => c.name)).toEqual(['folder'])
    expect(h.items('entries').map((r: any) => r.name)).toEqual(['page-1.jpg', 'page-10.md'])
    expect(h.prop('folder', 'showDetail')).toBe(false)
  })

  it('leaves the details after the columns', async () => {
    const { h } = await shop({ files: files() }, { ...DELETES, storage: { folders: 'columns' } })
    await h.mount('folder', FOLDER)
    await h.itemPress('column-scans/', 'scans/page-2.jpg')
    await h.press('open')
    await h.press('more')
    expect(h.deck.map((c) => c.name)).toEqual(['folder'])
    expect(h.items('column-scans/').map((r: any) => r.name)).toEqual(['page-1.jpg', 'page-10.md'])
    expect(h.findAll({}).some((n) => n.props?.testTag === 'beside')).toBe(false)
  })

  it('is the one the arrows went to, and the one picked stays picked', async () => {
    const { h } = await shop({ files: files() }, DELETES)
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-1.jpg')
    await h.press('open')
    await h.shortcut('arrowright')
    await h.press('more')
    expect(h.items('entries').map((r: any) => [r.name, r.selected])).toEqual([
      ['page-1.jpg', true],
      ['page-10.md', false],
    ])
    expect(h.prop('beside', 'title')).toBe('page-1.jpg')
  })

  it('leaves the wall, also from further down than what a change reads again', async () => {
    const many = Array.from({ length: 450 }, (_, i) => file('acme-media', `a/${i}.png`, i))
    const { h, s } = await shop({ files: many }, DELETES)
    await h.mount('root')
    await h.emit('wall', 'endReached')
    await h.emit('wall', 'open', ['acme-media/a/300.png'])
    await h.press('more')
    // As the worker says it too.
    await h.emitObserved('storage::on-latest-changed', { event_id: '1', bucket: 'acme-media' })
    expect(s.files).toHaveLength(449)
    expect(h.items('wall').some((p: any) => p.id === 'acme-media/a/300.png')).toBe(false)
  })

  it('leaves what "Find a file" found', async () => {
    const { h } = await shop({ files: files() }, DELETES)
    await h.mount('find', { bucket: 'acme-media' })
    await h.type('find-text', 'page')
    await h.tick(300)
    await h.itemPress('found', 'acme-media/scans/page-2.jpg')
    await h.press('more')
    expect(h.deck.map((c) => c.name)).toEqual(['find'])
    await h.tick(300)
    expect(h.items('found').map((r: any) => r.key)).toEqual(['scans/page-10.md', 'scans/page-1.jpg'])
  })
})

describe('a file that something else deleted', () => {
  const changed = { event_id: '1', bucket: 'acme-media' }

  it('leaves the details beside its folder', async () => {
    const { h, s } = await shop({ files: files() })
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-2.jpg')
    gone(s, 'scans/page-1.jpg')
    await h.emitObserved('storage::on-latest-changed', changed)
    await h.tick(1000)
    expect(h.prop('beside', 'title')).toBe('page-2.jpg')
    gone(s, 'scans/page-2.jpg')
    await h.emitObserved('storage::on-latest-changed', { ...changed, event_id: '2' })
    await h.tick(1000)
    expect(h.items('entries').map((r: any) => r.name)).toEqual(['page-10.md'])
    expect(h.prop('folder', 'showDetail')).toBe(false)
  })

  it('leaves the details after the columns', async () => {
    const { h, s } = await shop({ files: files() }, { storage: { folders: 'columns' } })
    await h.mount('folder', FOLDER)
    await h.itemPress('column-scans/', 'scans/page-2.jpg')
    gone(s, 'scans/page-2.jpg')
    await h.emitObserved('storage::on-latest-changed', changed)
    await h.tick(1000)
    expect(h.items('column-scans/').map((r: any) => r.name)).toEqual(['page-1.jpg', 'page-10.md'])
    expect(h.findAll({}).some((n) => n.props?.testTag === 'beside')).toBe(false)
  })

  it('is shown beside its folder as it is now when it was only written again', async () => {
    const { h, s } = await shop({ files: files() })
    const writes = (etag: string, size: number) => {
      s.files = [...files().slice(0, 2), file('acme-media', 'scans/page-10.md', 1, { etag, size })]
    }
    await h.mount('folder', FOLDER)
    await h.itemPress('entries', 'scans/page-10.md')
    // First the viewer hears of it, as it reads; then the folder is read again.
    writes('"second"', 2)
    await h.emit('beside-file', 'error', ['invocation_failed: {"code":"SOURCE_CHANGED"}'])
    expect(h.prop('beside-file', 'file')).toMatchObject({ key: '"second"' })
    writes('"third"', 3)
    await h.emitObserved('storage::on-latest-changed', changed)
    await h.tick(1000)
    expect(h.find('beside-file').props).toMatchObject({ size: 3, file: { key: '"third"' } })
  })
})
