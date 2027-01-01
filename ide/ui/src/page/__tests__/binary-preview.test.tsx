import type React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  ErrorBoundary: ({ children }: { children?: React.ReactNode }) => <>{children}</>,
  ImageThumbnailButton: undefined,
  ImageViewer: undefined,
}))

import type { Host } from '@iii-dev/console-ui'
import { readBinaryFile, refreshBinaryEntry } from '../binary-load'
import { BinaryPreview } from '../BinaryPreview'
import type { EditorCacheEntry } from '../EditorPane'
import { binaryFileOf } from '../file-kinds'
import { attachMedia, type MediaPlace } from '../MediaPreview'
import { hasLatin, loadPreviewFont } from '../FontPreview'

const render = (kind: 'image' | 'audio' | 'video' | 'font') =>
  renderToStaticMarkup(<BinaryPreview host={{} as Host} file={{ kind, url: 'blob:x', blob: new Blob() }} name="a/b" size={2048} state={{}} />)

describe('binaryFileOf', () => {
  it('knows the files a browser can show or play by their name', () => {
    expect(binaryFileOf('a/Photo.PNG')).toEqual({ kind: 'image', mime: 'image/png' })
    expect(binaryFileOf('a/song.mp3')).toEqual({ kind: 'audio', mime: 'audio/mpeg' })
    expect(binaryFileOf('a/clip.webm')).toEqual({ kind: 'video', mime: 'video/webm' })
    for (const path of ['a/Plan.XLSX', 'b.doc', 'c.odp', 'd.epub']) expect(binaryFileOf(path)?.kind).toBe('document')
    expect(binaryFileOf('a/Inter.woff2')).toEqual({ kind: 'font', mime: 'font/woff2' })
    expect(binaryFileOf('a/Report.PDF')).toEqual({ kind: 'pdf', mime: 'application/pdf' })
  })

  it('leaves text alone, TypeScript and playlists included', () => {
    for (const path of ['a.rtf', 'locale/messages.pot', 'a.ts', 'a.mts', 'list.m3u8', 'logo.svg', 'mp3', 'constructor', 'a.constructor']) {
      expect(binaryFileOf(path)).toBeNull()
    }
  })
})

describe('readBinaryFile', () => {
  it('knows a JPEG whose long comment looks like text', async () => {
    const jpeg = `\xff\xd8\xff\xfe\xff\xff${'comment '.repeat(9000)}`
    const read = await readBinaryFile(host(jpeg), '/a.jpg', { kind: 'image', mime: 'image/jpeg' }, {})
    expect(read?.blob.type).toBe('image/jpeg')
  })

  const host = (text: string, size = text.length) =>
    ({ iii: { call: async () => ({ size, offset: 0, length: text.length, content: btoa(text), mtime: 1, eof: true }) } }) as unknown as Host
  const video = { kind: 'video', mime: 'video/mp4' } as const

  it('leaves a file of plain text to the editor, whatever its name', async () => {
    const pointer = 'version https://git-lfs.github.com/spec/v1\noid sha256:4d7a\nsize 12345\n'
    const table = '<html><table><tr><td>\xc3\x84pfel</td></tr></table>\r\n'
    for (const text of [pointer, table, 'a\tb\n1\t2\n', '#EXTM3U\nhttps://example.com/a.ts\n']) {
      expect(await readBinaryFile(host(text), '/a.mp4', video, {})).toBeNull()
    }
    for (const bytes of ['\0\0ftyp', 'PK\x03\x04', 'ID3\x03\0', 'wOF2\0\x01']) {
      expect((await readBinaryFile(host(bytes), '/a.mp4', video, {}))?.blob.type).toBe('video/mp4')
    }
  })

  it('goes by what a document begins with, not by its name', async () => {
    const document = { kind: 'document', mime: 'x' } as const
    const read = (bytes: string) => readBinaryFile(host(bytes), '/a.xls', document, {})
    // A table whose first column is called PK is no ZIP.
    expect(await read('PK\tName\n1\tAlice\n')).toBeNull()
    // Rich text called .doc is a document, a table with one stray NUL is text.
    for (const bytes of ['{\\rtf1 Hi}', 'PK\x03\x04', '\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1', '\x09\x04\x06\0\0\0\x10\0']) expect((await read(bytes))?.size).toBe(bytes.length)
    expect(await read(`name\tcity\n${'Kim\tBern\n'.repeat(30)}\0`)).toBeNull()
    for (const bytes of ['\xff\xfen\0a\0', '\xfe\xff\0n\0a']) await expect(read(bytes)).rejects.toThrow('UTF-16')
  })

  it('knows a PDF by its beginning, also one that is all text', async () => {
    const pdf = { kind: 'pdf', mime: 'application/pdf' } as const
    for (const bytes of ['%PDF-1.4\n1 0 obj<<>>endobj\n%%EOF', '\0\0junk %PDF-1.7\n\0']) {
      expect((await readBinaryFile(host(bytes), '/a.pdf', pdf, {}))?.blob.type).toBe('application/pdf')
    }
    expect(await readBinaryFile(host('version https://git-lfs.github.com/spec/v1\n'), '/a.pdf', pdf, {})).toBeNull()
    await expect(readBinaryFile(host('PK\x03\x04'), '/a.pdf', pdf, {})).rejects.toThrow('It is no PDF')
    await expect(readBinaryFile(host(''), '/a.pdf', pdf, {})).rejects.toThrow('It is empty')
  })

  it('refuses a playlist that is not quite text, before a player sees it', async () => {
    await expect(readBinaryFile(host('#EXTM3U\nhttps://example.com/a.ts\n\0'), '/a.mp4', video, {})).rejects.toThrow('It is a playlist')
  })

  describe('of a film', () => {
    const number = (value: number) => String.fromCharCode(...[24, 16, 8, 0].map((shift) => (value >>> shift) & 255))
    const box = (type: string, ...inside: string[]) => number(inside.join('').length + 8) + type + inside.join('')
    const start = (brand: string) => box('ftyp', `${brand}\0\0\0\0${brand}`)
    const data = box('mdat', 'x'.repeat(5000))
    /** A track, and where it says that its data is: 1 stands for this file. */
    const track = (...places: string[]) => box('trak', box('tkhd', number(0)), box('mdia', box('mdhd', number(0)), box('minf', box('dinf', box('dref', number(0), number(places.length), ...places)), box('stbl'))))
    const own = box('url ', number(1))
    const address = 'https://example.com/film.mov\0'
    const film = (...inside: string[]) => box('moov', box('mvhd', number(0)), ...inside)
    const read = (bytes: string, kind: 'video' | 'audio' | 'font' = 'video') => readBinaryFile(host(bytes), '/a.mp4', { kind, mime: `${kind}/x` }, {})

    it('plays an ordinary one, wherever its header stands', async () => {
      for (const bytes of [
        start('isom') + film(track(own), track(own)) + data,
        start('isom') + data + film(track(own)),
        start('qt  ') + box('wide') + data + film(track(box('alis', number(1))), box('udta')),
        // A place without an address names nothing.
        start('qt  ') + film(track(box('url ', number(0)))) + data,
        start('iso5') + film(track(own)) + (box('moof', box('mfhd')) + box('mdat', 'x')).repeat(5000),
      ]) {
        expect((await read(bytes))?.size, JSON.stringify(bytes.slice(0, 80))).toBe(bytes.length)
      }
    })

    it('leaves one without a header, and what is no film, to the player', async () => {
      for (const bytes of [
        start('isom') + data,
        // Cut off before there is anything to look at.
        `${start('isom')}${number(0xffffffff)}moov`,
        `${start('isom')}${number(1)}mo`,
        // A list may end with a zero or a few bytes that are no box.
        start('qt  ') + film(track(own), box('udta', box('name', 'x'), number(0))) + data,
        start('qt  ') + film(track(own), number(0)) + data,
        `ID3\x03\0${'\0'.repeat(3000)}`,
      ]) {
        expect((await read(bytes))?.size, JSON.stringify(bytes.slice(0, 80))).toBe(bytes.length)
      }
    })

    const reference = box('rmra', box('rmda', box('rdrf', number(0), 'url ', number(address.length), address)))
    const outside = box('dinf', box('dref', number(0), number(1), box('url ', number(0), address)))

    it.each([
      ['nothing', number(0)],
      ['four bytes', number(4)],
      ['five bytes', number(5)],
      ['four bytes, with a type', `${number(4)}free`],
      ['less than its long size', `${number(1)}free${number(0)}${number(15)}`],
    ])('refuses one whose header has a box of %s: a player may go on behind it', async (_, broken) => {
      for (const inside of [film(broken, reference), film(track(own), broken, reference), film(box('trak', broken, box('mdia'))), film(broken + track(own))]) {
        await expect(read(start('qt  ') + inside)).rejects.toThrow('Its header is broken')
      }
    })

    it('refuses one whose header is broken in any other way', async () => {
      for (const bytes of [
        `${start('isom')}${number(2)}moov`,
        start('qt  ') + `${number(4)}free` + film(reference),
        // Cut off, and a box that is longer than what holds it.
        start('isom') + film(track(own)).slice(0, -30),
        start('isom') + film(`${number(3)}trak`, 'x'),
        start('isom') + film(`${number(5000)}free`, reference) + data,
      ]) {
        await expect(read(bytes), JSON.stringify(bytes.slice(0, 80))).rejects.toThrow('Its header is broken')
      }
    })

    it('looks at the places wherever they are named', async () => {
      // QuickTime writes `meta` without the four bytes that MP4 has in front.
      const metas = [box('meta', number(0), box('hdlr'), outside), box('meta', box('hdlr'), outside)]
      for (const meta of metas) {
        for (const bytes of [meta + film(track(own)), film(meta), film(track(own), box('udta', meta)), film(box('trak', meta)), film(outside)]) {
          await expect(read(start('isom') + bytes + data)).rejects.toThrow('sound or pictures are in another place')
        }
      }
      // One that can be read in two ways is not read at all.
      await expect(read(start('isom') + film(box('meta', number(1), box('hdlr'), outside)))).rejects.toThrow('Its header is broken')
      const names = box('meta', number(0), box('hdlr', number(0)), box('ilst', 'any bytes'))
      const fine = start('isom') + film(track(own), box('udta', names)) + data
      expect((await read(fine))?.size).toBe(fine.length)
    })

    it('refuses one that holds only the address of another', async () => {
      const elsewhere = reference
      const long = `${number(1)}moov${number(0)}${number(elsewhere.length + 16)}${elsewhere}`
      for (const bytes of [start('qt  ') + film(elsewhere), start('isom') + data + film(box('udta'), elsewhere), start('qt  ') + long, `${start('qt  ')}${number(0)}moov${elsewhere}`]) {
        await expect(read(bytes)).rejects.toThrow('only the address of another one')
        await expect(read(bytes, 'audio')).rejects.toThrow('only the address of another one')
      }
      expect((await read(start('qt  ') + film(elsewhere), 'font'))?.size).toBeGreaterThan(0)
    })

    it('refuses one whose tracks have their data elsewhere', async () => {
      for (const place of [box('url ', number(0), address), box('urn ', number(0), 'name\0', address), box('alis', number(0), 'x'.repeat(150))]) {
        for (const bytes of [start('isom') + film(track(place)) + data, start('qt  ') + data + film(track(own), track(own, place))]) {
          await expect(read(bytes)).rejects.toThrow('sound or pictures are in another place')
        }
      }
    })

    it('refuses one that cannot be looked through, and comes to an end', async () => {
      await expect(read(start('qt  ') + film(box('cmov', 'x')))).rejects.toThrow('packed in an old way')
      await expect(read(start('qt  ') + box('free').repeat(200_000) + film(track(own)))).rejects.toThrow('too many parts')
      let nested = ''
      for (let level = 0; level < 5000; level++) nested = box('moov', nested)
      await expect(read(start('qt  ') + nested)).rejects.toThrow('too many parts')
    })
  })

  it('says that an empty file is empty', async () => {
    await expect(readBinaryFile(host(''), '/a.mp4', video, {})).rejects.toThrow('It is empty')
  })

  it('refuses a file over the limit after its first piece', async () => {
    await expect(readBinaryFile(host('\0x', 65 * 1024 * 1024), '/a.mp4', video, {})).rejects.toThrow(/65\.0 .*64\.0 .* are shown here/)
  })
})

describe('refreshBinaryEntry', () => {
  it('shows the new bytes at the same place and lets go of the old ones', () => {
    const place = { time: 12 }
    const entry = { savedContent: '', draft: '', readOnly: 'binary', mode: null, size: 1, file: { kind: 'audio', url: 'blob:old' }, previewState: { place, model: 'old' } } as unknown as EditorCacheEntry
    const old = refreshBinaryEntry(entry, { blob: new Blob(['abc']), size: 3, mtime: 2 }, () => 'blob:new')
    expect(old).toBe('blob:old')
    expect(entry).toMatchObject({ size: 3, file: { kind: 'audio', url: 'blob:new' } })
    expect(entry.previewState?.place).toBe(place)
    expect(entry.previewState?.model).toBeUndefined()
  })
})

describe('sound and video', () => {
  it('has controls and never starts by itself', () => {
    for (const kind of ['audio', 'video'] as const) {
      const html = render(kind)
      expect(html).toContain(`<${kind}`)
      expect(html).toContain('controls')
      expect(html.toLowerCase()).not.toContain('autoplay')
    }
  })

  function player() {
    const heard = new Map<string, () => void>()
    const media = {
      src: '',
      currentTime: 0,
      duration: 60,
      play: vi.fn(),
      pause: vi.fn(),
      load: vi.fn(),
      removeAttribute: vi.fn(() => { media.src = '' }),
      addEventListener: (name: string, run: () => void) => heard.set(name, run),
      removeEventListener: (name: string) => heard.delete(name),
    }
    return { media, element: media as unknown as HTMLMediaElement, heard }
  }

  it('lets go of the file when the tab goes, and comes back paused at the same place', () => {
    const place: Partial<MediaPlace> = {}
    const first = player()
    const release = attachMedia(first.element, 'blob:x', place)
    expect(first.media.src).toBe('blob:x')
    first.heard.get('loadedmetadata')?.()
    first.media.currentTime = 12.5
    release()
    expect(first.media.pause).toHaveBeenCalled()
    expect(first.media.src).toBe('')
    expect(first.media.load).toHaveBeenCalled()
    expect(first.heard.size).toBe(0)

    const second = player()
    attachMedia(second.element, 'blob:x', place)
    second.heard.get('loadedmetadata')?.()
    expect(second.media.currentTime).toBe(12.5)
    expect(second.media.play).not.toHaveBeenCalled()
  })

  it('knows whether it plays, for whoever would replace the file', () => {
    const place: Partial<MediaPlace> = {}
    const { element, heard } = player()
    const release = attachMedia(element, 'blob:x', place)
    expect(place.playing).toBeFalsy()
    heard.get('play')?.()
    expect(place.playing).toBe(true)
    heard.get('pause')?.()
    expect(place.playing).toBe(false)
    heard.get('play')?.()
    release()
    expect(place.playing).toBe(false)
  })

  it('keeps the place when the tab goes before the file was ready', () => {
    const place: Partial<MediaPlace> = { time: 30 }
    attachMedia(player().element, 'blob:x', place)()
    expect(place.time).toBe(30)
  })

  it('starts over when the file has become shorter', () => {
    const { media, element, heard } = player()
    media.duration = 5
    attachMedia(element, 'blob:x', { time: 30 })
    heard.get('loadedmetadata')?.()
    expect(media.currentTime).toBe(0)
  })
})

describe('fonts', () => {
  function world(load: () => Promise<unknown> = async () => undefined) {
    const made: string[] = []
    const fonts = new Set<unknown>()
    class Face {
      constructor(readonly family: string, readonly source: string) { made.push(`${family} ${source}`) }
      load = load
    }
    return { made, fonts, Face: Face as unknown as typeof FontFace, set: fonts as unknown as FontFaceSet }
  }

  it('loads each font under a name of its own and takes it away again', async () => {
    const { made, fonts, Face, set } = world()
    const ready = vi.fn()
    const release = loadPreviewFont('blob:x', ready, Face, set)
    loadPreviewFont('blob:y', ready, Face, set)
    await vi.waitFor(() => expect(ready).toHaveBeenCalledTimes(2))
    const [one, two] = ready.mock.calls.map(([family]) => family as string)
    expect(one).toMatch(/^iii-preview-font-\d+$/)
    expect(two).not.toBe(one)
    expect(made[0]).toBe(`${one} url("blob:x")`)
    expect(fonts.size).toBe(2)
    release()
    expect(fonts.size).toBe(1)
  })

  it('does not add a font whose tab has gone, and says when one is broken', async () => {
    const gone = world()
    const ready = vi.fn()
    loadPreviewFont('blob:x', ready, gone.Face, gone.set)()
    await Promise.resolve()
    await Promise.resolve()
    expect(gone.fonts.size).toBe(0)
    expect(ready).not.toHaveBeenCalled()
    const broken = world(() => Promise.reject(new Error('bad')))
    loadPreviewFont('blob:x', ready, broken.Face, broken.set)
    await vi.waitFor(() => expect(ready).toHaveBeenCalledWith(null))
    expect(broken.fonts.size).toBe(0)
  })

  it('notices when the letters come from another font', () => {
    const pen = (own: boolean) => ({ font: '', measureText() { return { width: own ? 10 : this.font.endsWith('serif') ? 8 : 9 } } })
    expect(hasLatin('f', pen(true))).toBe(true)
    expect(hasLatin('f', pen(false))).toBe(false)
  })
})
