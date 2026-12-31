/** Files of the person’s: where a place says they go, and the button that asks for them. */
import { describe, expect, it } from 'vitest'
import { bucket, file, NARROW, shop, WIDE } from './shop'

const COMPUTER = { env: { ...WIDE, sendsFiles: true } }
const buckets = [
  bucket('acme-media'),
  bucket('reports', { read_only: true }),
  bucket('old', { error: 'gone', error_stage: 'reach' }),
]

describe('files of the person’s', () => {
  it('go into the bucket or the folder they are held over, and nowhere that takes none', async () => {
    const { h } = await shop(
      { buckets, files: [file('acme-media', 'scans/a.jpg', 1), file('reports', 'x/b.pdf', 2)] },
      COMPUTER,
    )
    await h.mount('root', {})
    expect(h.prop('storage', 'filesTo')).toBe('iii://storage/')
    await h.select('reading', 1)
    const covers = h.findAll({ type: 'Box' }).map((b) => b.props?.filesTo)
    expect(covers.filter(Boolean)).toEqual(['iii://storage/acme-media/'])
    await h.mount('bucket', { bucket: 'acme-media' })
    expect(h.prop('bucket', 'filesTo')).toBe('iii://storage/acme-media/')
  })

  it('go into the folder of a column, or into the one whose row they are over', async () => {
    const { h } = await shop(
      { buckets, files: [file('acme-media', 'scans/a.jpg', 1), file('reports', 'x/b.pdf', 2)] },
      { ...COMPUTER, storage: { folders: 'columns' } },
    )
    await h.mount('folder', { bucket: 'acme-media', prefix: '' })
    const column = () => h.findAll({ type: 'Column' }).find((c) => c.props?.filesTo)?.props?.filesTo
    expect(column()).toBe('iii://storage/acme-media/')
    expect(h.items('column-')).toMatchObject([{ name: 'scans', to: 'iii://storage/acme-media/scans/' }])
  })

  it('go nowhere in a bucket that is only read', async () => {
    const { h } = await shop({ buckets, files: [file('reports', 'x/b.pdf', 2)] }, COMPUTER)
    await h.mount('folder', { bucket: 'reports', prefix: '' })
    expect(h.items('entries')).toMatchObject([{ name: 'x', to: null }])
    expect(h.findAll({ testTag: 'bring' })).toEqual([])
    expect(h.findAll({ type: 'Page' })[0].props?.filesTo ?? null).toBeNull()
  })

  it('go nowhere in a folder that no address leads to', async () => {
    const odd = ['a//', 'a/../', './', '/', 'a/%2E%2e/b/', 'a\u0007/']
    const { h } = await shop(
      { buckets, files: [...odd, '..a/...b/ c/'].map((p, i) => file('acme-media', `${p}f.jpg`, i)) },
      COMPUTER,
    )
    for (const prefix of odd) {
      await h.mount('folder', { bucket: 'acme-media', prefix })
      expect(h.findAll({ testTag: 'bring' }), prefix).toEqual([])
      expect(h.findAll({ type: 'Page' }).at(-1)?.props?.filesTo ?? null, prefix).toBeNull()
    }
    await h.mount('folder', { bucket: 'acme-media', prefix: '..a/...b/ c/' })
    expect(h.findAll({ testTag: 'bring' })).toHaveLength(1)
  })

  it('are asked for by the app, which sends them', async () => {
    const { h, s } = await shop(
      { buckets, files: [file('acme-media', 'q 4/a.jpg', 1)] },
      { ...COMPUTER, ui: { actionMenu: () => 1 } },
    )
    await h.mount('folder', { bucket: 'acme-media', prefix: 'q 4/' })
    const before = s.asked.length
    await h.press('bring')
    expect(h.opened).toEqual(['iii://storage/acme-media/q%204/?upload=folder'])
    expect(s.asked).toHaveLength(before)
  })

  it('are nobody’s to ask for where the app doesn’t send them', async () => {
    const { h } = await shop({ buckets }, { env: NARROW })
    await h.mount('root', {})
    expect(h.findAll({ testTag: 'bring' })).toEqual([])
    expect(h.prop('storage', 'filesTo') ?? null).toBeNull()
  })
})
