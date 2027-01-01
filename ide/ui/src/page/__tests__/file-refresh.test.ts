import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import type { EditorCache, EditorCacheEntry } from '../EditorPane'
import { createFileRefresher } from '../file-refresh'

const POINTER = 'version https://git-lfs.github.com/spec/v1\n'
const REAL = '\x89PNG\r\n\x1a\n\0\0'

type Disk = Record<string, string | Error>

function setup(disk: Disk, entries: Record<string, Partial<EditorCacheEntry>>) {
  const cache: EditorCache = new Map()
  const blank = { savedContent: '', draft: '', readOnly: null, mode: null, size: 1 }
  for (const [path, entry] of Object.entries(entries)) cache.set(path, { ...blank, ...entry })
  const gates: (() => void)[] = []
  const state = { slow: false, here: true }
  const call = vi.fn(async (id: string, { path }: { path: string }) => {
    const body = disk[path.slice(3)]
    if (state.slow) await new Promise<void>((done) => gates.push(done))
    if (body instanceof Error) throw body
    if (id === 'coder::read-file') return { content: body.replace(/[\x80-\xff]/g, '\ufffd'), revision: 'new', is_utf8: !/[\x80-\xff]/.test(body), size: body.length }
    return { size: body.length, offset: 0, length: body.length, content: btoa(body), mtime: 1, eof: true }
  })
  const released: string[] = []
  let made = 0
  const refresh = createFileRefresher({
    host: { iii: { call } } as unknown as Host,
    cache,
    createObjectUrl: () => `blob:new${++made}`,
    releaseUrl: (url) => {
      if (url) released.push(url)
    },
  })
  let shown = 0
  /** Whether the pane had to look again. */
  const once = async (path: string) => {
    const before = shown
    await refresh(path, `/w/${path}`, () => state.here, () => shown++)
    return shown > before
  }
  /** Lets every read that waits go on. */
  const step = async () => {
    for (const go of gates.splice(0)) go()
    await new Promise((done) => setTimeout(done, 0))
  }
  return { cache, call, released, gates, state, disk, step, made: () => made, shown: () => shown, refresh: once }
}

const text = (content: string, more: Partial<EditorCacheEntry> = {}) => ({ savedContent: content, draft: content, revision: 'old', ...more })
const picture = (more: Partial<EditorCacheEntry> = {}) => ({ readOnly: 'binary' as const, file: { kind: 'image' as const, url: 'blob:old', blob: new Blob() }, ...more })

describe('an open file that changed on disk', () => {
  it('is never taken into the editor as text once it is none, whatever its name', async () => {
    for (const path of ['photo.png', 'film.mp4', 'notes.txt']) {
      const { cache, refresh } = setup({ [path]: REAL }, { [path]: text(POINTER) })
      expect(await refresh(path)).toBe(true)
      // Gone from the cache: the pane reads it as what it is now.
      expect(cache.has(path)).toBe(false)
    }
  })

  it('is read anew when it became too large for the editor', async () => {
    const { cache, refresh } = setup({ 'notes.txt': new Error('C218 exceeds max_output_bytes') }, { 'notes.txt': text('a') })
    expect(await refresh('notes.txt')).toBe(true)
    expect(cache.has('notes.txt')).toBe(false)
  })

  it('keeps unsaved edits and the revision that guards the new file, also when they are typed meanwhile', async () => {
    const dirty = setup({ 'photo.png': REAL }, { 'photo.png': text(POINTER, { draft: 'mine' }) })
    expect(await dirty.refresh('photo.png')).toBe(false)
    expect(dirty.cache.get('photo.png')).toMatchObject({ draft: 'mine', savedContent: POINTER, revision: 'old' })
    const typing = setup({ 'photo.png': REAL }, { 'photo.png': text(POINTER) })
    typing.state.slow = true
    const done = typing.refresh('photo.png')
    const entry = typing.cache.get('photo.png')
    if (entry) entry.draft = 'mine'
    typing.gates.splice(0).forEach((go) => go())
    expect(await done).toBe(false)
    expect(typing.cache.get('photo.png')).toMatchObject({ draft: 'mine', revision: 'old' })
  })

  it('follows text that is still text, and a picture that became text', async () => {
    const still = setup({ 'photo.png': `${POINTER}size 2\n` }, { 'photo.png': text(POINTER) })
    expect(await still.refresh('photo.png')).toBe(true)
    expect(still.cache.get('photo.png')).toMatchObject({ draft: `${POINTER}size 2\n`, revision: 'new' })
    const back = setup({ 'photo.png': POINTER }, { 'photo.png': picture() })
    expect(await back.refresh('photo.png')).toBe(true)
    expect(back.cache.has('photo.png')).toBe(false)
    expect(back.released).toEqual(['blob:old'])
  })

  it('shows new bytes, and says so when it is empty now', async () => {
    const { cache, released, refresh, disk } = setup({ 'photo.png': REAL }, { 'photo.png': picture() })
    expect(await refresh('photo.png')).toBe(true)
    expect(cache.get('photo.png')?.file?.url).toBe('blob:new1')
    expect(released).toEqual(['blob:old'])
    disk['photo.png'] = ''
    expect(await refresh('photo.png')).toBe(true)
    expect(cache.has('photo.png')).toBe(false)
  })

  it('lets go of a picture that was renamed to another kind and written again', async () => {
    for (const path of ['photo.bak', 'photo.mp3']) {
      const { cache, released, refresh } = setup({ [path]: REAL }, { [path]: picture() })
      expect(await refresh(path)).toBe(true)
      expect(cache.has(path)).toBe(false)
      expect(released).toEqual(['blob:old'])
    }
  })

  it('keeps what it shows when the file cannot be read just now', async () => {
    const { cache, refresh } = setup({ 'photo.png': new Error('timeout') }, { 'photo.png': picture() })
    expect(await refresh('photo.png')).toBe(false)
    expect(cache.get('photo.png')?.file?.url).toBe('blob:old')
  })

  it('is tried again when it did not open before', async () => {
    const { call, refresh } = setup({ 'plan.png': REAL }, {})
    expect(await refresh('plan.png')).toBe(true)
    expect(call).not.toHaveBeenCalled()
  })

  it('is not taken away while it plays, and is read anew later', async () => {
    const film = { ...picture(), file: { kind: 'video' as const, url: 'blob:old', blob: new Blob() } }
    const { cache, call, refresh } = setup({ 'a.mp4': REAL }, { 'a.mp4': { ...film, previewState: { place: { playing: true } } } })
    expect(await refresh('a.mp4')).toBe(false)
    expect(call).not.toHaveBeenCalled()
    expect(cache.get('a.mp4')).toMatchObject({ stale: true, file: { url: 'blob:old' } })
    const paused = setup({ 'a.mp4': REAL }, { 'a.mp4': film })
    expect(await paused.refresh('a.mp4')).toBe(true)
    expect(paused.cache.get('a.mp4')?.file?.url).toBe('blob:new1')
  })

  it('shows every state it has read of a file that is written faster than that, and ends with the last', async () => {
    const { cache, call, state, disk, step, refresh, shown } = setup({ 'app.log': 'line 0' }, { 'app.log': text('') })
    state.slow = true
    for (let line = 1; line <= 5; line++) {
      void refresh('app.log')
      disk['app.log'] = `line ${line}`
      void refresh('app.log')
      await step()
      expect(shown()).toBe(line)
    }
    await step()
    await step()
    expect(cache.get('app.log')?.draft).toBe('line 5')
    // One at a time, and one more for what came meanwhile.
    expect(call).toHaveBeenCalledTimes(6)
  })

  it('reads two files side by side', async () => {
    const { state, step, refresh, made } = setup({ 'a.png': REAL, 'b.png': REAL }, { 'a.png': picture(), 'b.png': picture() })
    state.slow = true
    const both = Promise.all([refresh('a.png'), refresh('b.png')])
    await step()
    expect(await both).toEqual([true, true])
    expect(made()).toBe(2)
  })

  it('keeps the editor of a text that is not UTF-8, and reads it anew once it is', async () => {
    const { cache, refresh, disk } = setup({ 'app.log': 'caf\xe9 1' }, { 'app.log': text('caf\ufffd 1', { readOnly: 'binary' }) })
    const entry = cache.get('app.log')
    expect(await refresh('app.log')).toBe(false)
    disk['app.log'] = 'caf\xe9 2'
    expect(await refresh('app.log')).toBe(true)
    expect(cache.get('app.log')).toBe(entry)
    expect(entry).toMatchObject({ draft: 'caf\ufffd 2', readOnly: 'binary' })
    disk['app.log'] = 'cafe'
    expect(await refresh('app.log')).toBe(true)
    expect(cache.has('app.log')).toBe(false)
  })

  it('forgets that it was written while it played, once it is read again', async () => {
    const { cache, refresh } = setup({ 'a.mp4': REAL }, { 'a.mp4': picture({ stale: true, previewState: { place: { playing: false } } }) })
    expect(await refresh('a.mp4')).toBe(true)
    expect(cache.get('a.mp4')?.stale).toBeFalsy()
  })

  it('remembers a change that it read while the reader pressed play', async () => {
    const { cache, state, step, refresh } = setup({ 'a.mp4': REAL }, { 'a.mp4': picture({ previewState: { place: {} } }) })
    state.slow = true
    const done = refresh('a.mp4')
    const entry = cache.get('a.mp4')
    if (entry) entry.previewState = { place: { playing: true } }
    await step()
    expect(await done).toBe(false)
    expect(entry).toMatchObject({ stale: true, file: { url: 'blob:old' } })
  })

  it('stops reading when its tab is closed', async () => {
    const { cache, call, gates, step, refresh } = setup({}, { 'a.mp4': picture() })
    call.mockImplementation(async (_id: string, { offset }: { path: string; offset?: number }) => {
      await new Promise<void>((go) => gates.push(go))
      return { size: 20 * 1024 * 1024, offset: offset ?? 0, length: 1024 * 1024, content: btoa(REAL), mtime: 1, eof: false }
    })
    const done = refresh('a.mp4')
    await step()
    cache.delete('a.mp4')
    for (let turn = 0; turn < 20; turn++) await step()
    expect(await done).toBe(false)
    expect(call.mock.calls.length).toBeLessThan(6)
  })

  it('makes no address once the page is gone', async () => {
    const { gates, state, refresh, made } = setup({ 'a.png': REAL }, { 'a.png': picture() })
    state.slow = true
    const done = refresh('a.png')
    state.here = false
    gates.splice(0).forEach((go) => go())
    expect(await done).toBe(false)
    expect(made()).toBe(0)
  })
})
