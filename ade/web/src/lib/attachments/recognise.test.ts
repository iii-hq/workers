import { describe, expect, it } from 'vitest'

import { isTextFile } from './recognise'

describe('isTextFile', () => {
  it.each([
    ['source of any kind', 'resource "aws_s3_bucket" "logs" {}\n'],
    ['text in any language', 'größer, 日本語, 🎨'],
    ['an empty file', ''],
  ])('takes %s', async (_, content) => {
    expect(await isTextFile(new Blob([content]))).toBe(true)
  })

  it('takes a long file whose look ends inside a character', async () => {
    expect(await isTextFile(new Blob([`a${'é'.repeat(40_000)}`]))).toBe(true)
  })

  it.each([
    ['a zero byte', [0x4d, 0x5a, 0x00, 0x01]],
    ['bytes that are not UTF-8', [0x1f, 0x8b, 0x08, 0xff]],
    ['a character cut at the end of the file', [0x61, 0xc3]],
  ])('refuses %s', async (_, bytes) => {
    expect(await isTextFile(new Blob([Uint8Array.from(bytes)]))).toBe(false)
  })

  it('refuses a file that is gone from the disk', async () => {
    const gone = new Blob(['x'])
    gone.slice = () => {
      throw new DOMException('gone', 'NotFoundError')
    }
    expect(await isTextFile(gone)).toBe(false)
  })
})
