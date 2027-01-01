/** What a call says of the file it put, with what the worker's functions are really asked and answer. */
import { describe, expect, it } from 'vitest'
import { detail, filesOf, type Put, placeOf, putBy, sharedPlace, sizeOf, uriOf, words } from '../src/files'

const done = (fn: string, input: object, output: object | null = {}) =>
  putBy({ fn: `storage::${fn}`, input: input as never, output: output as never, state: 'done' })

const put = (key: string, size: number | null = 1000, bucket = 'shop'): Put => ({
  bucket,
  key,
  uri: uriOf(bucket, key),
  kind: 'file',
  size,
  etag: null,
  from: null,
})

describe('what was put', () => {
  it('is what the call was asked for, with the size and the version it answered', () => {
    const answer = { etag: '"e1"', size: 48_210, version_id: null, uri: 'iii://storage/shop/covers/mug.png' }
    expect(done('putObject', { bucket: 'shop', key: 'covers/mug.png', body_base64: 'AAAA' }, answer)).toEqual({
      bucket: 'shop',
      key: 'covers/mug.png',
      uri: 'iii://storage/shop/covers/mug.png',
      kind: 'picture',
      size: 48_210,
      etag: '"e1"',
      from: null,
    })
  })

  it('is in the answer of a relay upload, which is asked only for its id', () => {
    const answer = { etag: 'e1', size: 6_200_000, uri: 'iii://storage/shop/q4%20drafts/r%C3%A9sum%C3%A9%20%232.mp4' }
    expect(done('uploadFinish', { upload_id: 'u1' }, answer)).toMatchObject({
      bucket: 'shop',
      key: 'q4 drafts/résumé #2.mp4',
      kind: 'video',
      uri: answer.uri,
    })
    // An answer too long to be kept, or a key that no reference can name.
    expect(done('uploadFinish', { upload_id: 'u1' }, null)).toBeNull()
    expect(done('uploadFinish', { upload_id: 'u1' }, { etag: 'e1', size: 1 })).toBeNull()
  })

  it('has a reference as the worker writes it, for the calls that answer none', () => {
    expect(uriOf('acme-reports', "q4 drafts/(1)*it's!.md")).toBe(
      'iii://storage/acme-reports/q4%20drafts/%281%29%2Ait%27s%21.md',
    )
    expect(uriOf('b', 'notes.')).toBe('iii://storage/b/notes%2E')
    expect(placeOf(uriOf('b', 'a/ç/%2F.txt'))).toEqual({ bucket: 'b', key: 'a/ç/%2F.txt' })
    for (const bad of ['iii://kanban/KAN-1', 'iii://storage/b', 'iii://storage/b/%zz', 7])
      expect(placeOf(bad)).toBeNull()
  })

  it('is a picture or a video by its type, else by its name', () => {
    const kind = (key: string, content_type?: string) => done('putObject', { bucket: 'b', key, content_type })?.kind
    expect(kind('a', 'image/png')).toBe('picture')
    expect(kind('a.JPG')).toBe('picture')
    expect(kind('a', 'video/mp4')).toBe('video')
    expect(kind('a.webm', 'application/octet-stream')).toBe('video')
    // The worker makes no light copy of these.
    expect(kind('a.svg', 'image/svg+xml')).toBe('file')
    expect(kind('a.pdf')).toBe('file')
  })

  it('is a plain file when it is a video too large to play here', () => {
    const kind = (key: string, size: number) =>
      done('putObject', { bucket: 'b', key }, { etag: 'e1', size, uri: uriOf('b', key) })?.kind
    expect(kind('a.mp4', 100 * 1024 * 1024)).toBe('video')
    expect(kind('a.mp4', 100 * 1024 * 1024 + 1)).toBe('file')
    // A picture is shown by its light copy, whatever its size.
    expect(kind('a.png', 200 * 1024 * 1024)).toBe('picture')
  })

  it('is nothing for a folder, or a call that names no file', () => {
    expect(done('putObject', { bucket: 'b', key: 'covers/' })).toBeNull()
    expect(done('putObject', {})).toBeNull()
    expect(done('completeMultipartUpload', { bucket: 'b', key: 7 })).toBeNull()
  })
})

describe('the files of an answer', () => {
  it('are there once, as they were last put, in the order they came', () => {
    const files = filesOf([put('a.txt', 1), put('b.txt', 2), put('a.txt', 3)])
    expect(files.map((f) => [f.key, f.size])).toEqual([
      ['a.txt', 3],
      ['b.txt', 2],
    ])
  })

  it('are where they were moved to, and still what they were', () => {
    const first = done('putObject', { bucket: 'b', key: 'tmp', content_type: 'image/png' }, { size: 5 }) as Put
    const moved = done('moveObject', { bucket: 'b', source_key: 'tmp', key: 'cover' }, { size: 5 }) as Put
    expect(filesOf([first, moved]).map((f) => [f.key, f.kind])).toEqual([['cover', 'picture']])
    expect(filesOf([moved]).map((f) => f.key)).toEqual(['cover'])
  })

  it('share a folder, a bucket, or neither', () => {
    const at = (...files: Put[]) => sharedPlace(files)?.uri
    expect(at(put('x/a/1.txt'), put('x/a/2.txt'))).toBe('iii://storage/shop/x/a/')
    expect(at(put('x/a/1.txt'), put('x/b/2.txt'))).toBe('iii://storage/shop/x/')
    expect(at(put('x/1.txt'), put('2.txt'))).toBe('iii://storage/shop')
    expect(at(put('1.txt'), put('1.txt', 1, 'other'))).toBeUndefined()
  })
})

describe('the words', () => {
  it.each([
    [0, '0 bytes'],
    [1, '1 byte'],
    [999, '999 bytes'],
    [48_210, '48 KB'],
    [999_499, '999 KB'],
    [999_500, '1 MB'],
    [6_249_000, '6.2 MB'],
    [24_000_000, '24 MB'],
    [1_500_000_000, '1.5 GB'],
  ])('%i is %s', (bytes, said) => {
    expect(sizeOf(bytes)).toBe(said)
  })

  it('say what was put, how big it is and where', () => {
    expect(words([put('covers/mug.png', 48_210)])).toBe('mug.png, 48 KB in shop/covers')
    expect(words([put('a.txt', null)])).toBe('a.txt, in shop')
    expect(words([put('a.txt'), put('b.txt', 2000)])).toBe('2 files, 3 KB in shop: a.txt, b.txt')
    expect(detail([put('a.txt'), put('b.txt', 1, 'other')])).toBe('1 KB in more than one bucket')
  })
})
