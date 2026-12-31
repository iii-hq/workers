import { describe, expect, it } from 'vitest'

import {
  attachmentsFromFiles,
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENT_IMAGE_BYTES,
  splitOversized,
} from './from-files'

const MB = 1024 * 1024
const file = (name: string, size: number, type = 'application/pdf') => ({
  name,
  size,
  type,
})

describe('attachmentsFromFiles', () => {
  it('knows a picture without a type by its name', async () => {
    const files = ['a.PNG', 'b.jpg', 'c.bin'].map((name) => new File([], name))
    const attachments = await attachmentsFromFiles(files)
    expect(attachments.map(({ type }) => type)).toEqual([
      'image/png',
      'image/jpeg',
      'application/octet-stream',
    ])
  })
})

describe('splitOversized', () => {
  it('keeps every file under the limit, with no notice', () => {
    const items = [file('a.pdf', 10 * MB), file('b.png', 5 * MB, 'image/png')]
    expect(splitOversized(items)).toEqual({ fit: items, notice: null })
  })

  it('turns away one file and says what the limit is', () => {
    const { fit, notice } = splitOversized([
      file('ok.md', 1_000, 'text/markdown'),
      file('video.mov', 72 * MB, 'video/quicktime'),
    ])
    expect(fit.map((f) => f.name)).toEqual(['ok.md'])
    expect(notice).toBe(
      'video.mov is 72 MB. Files can be up to 50 MB, so it was not attached.',
    )
  })

  it('holds pictures to the lower image limit', () => {
    const { fit, notice } = splitOversized([
      file('huge.png', MAX_ATTACHMENT_IMAGE_BYTES + 1, 'image/png'),
    ])
    expect(fit).toEqual([])
    expect(notice).toBe(
      'huge.png is 32 MB. Pictures can be up to 32 MB, so it was not attached.',
    )
  })

  it('knows a picture without a type by its name here, too', () => {
    const { fit, notice } = splitOversized([file('scan.png', 40 * MB, '')])
    expect(fit).toEqual([])
    expect(notice).toBe(
      'scan.png is 40 MB. Pictures can be up to 32 MB, so it was not attached.',
    )
  })

  it('names every file it turned away', () => {
    const { notice } = splitOversized([
      file('a.zip', MAX_ATTACHMENT_BYTES + MB),
      file('b.zip', 90 * MB),
    ])
    expect(notice).toBe(
      '2 files were not attached: a.zip, b.zip. Files can be up to 50 MB and pictures up to 32 MB.',
    )
  })
})

describe('formatMegabytes', () => {
  it('rounds big sizes and keeps one decimal under 10', () => {
    expect(formatMegabytes(72.4 * MB)).toBe('72 MB')
    expect(formatMegabytes(2.5 * MB)).toBe('2.5 MB')
    expect(formatMegabytes(3 * MB)).toBe('3 MB')
  })
})
