// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import {
  encodeWithin,
  PICTURE_MAX,
  pictureSize,
  projectPictureFrom,
  sizedSvg,
} from './project-icon-picture'

const data = (type: string, length = 0) =>
  `data:${type};base64,${'A'.repeat(length)}`
const file = (type: string, size = 10) => {
  const made = new File(['x'], 'logo', { type })
  Object.defineProperty(made, 'size', { value: size })
  return made
}

describe('pictureSize', () => {
  it('scales down to 128 and never up', () => {
    expect(pictureSize(1024, 512, false)).toEqual({ width: 128, height: 64 })
    expect(pictureSize(32, 16, false)).toEqual({ width: 32, height: 16 })
    expect(pictureSize(5000, 1, false)).toEqual({ width: 128, height: 1 })
  })

  it('draws an SVG as large as it may be, also one without a size', () => {
    expect(pictureSize(24, 12, true)).toEqual({ width: 128, height: 64 })
    expect(pictureSize(0, 0, true)).toEqual({ width: 128, height: 128 })
  })
})

describe('encodeWithin', () => {
  it('keeps a PNG that fits, up to the last character', () => {
    const head = data('image/png').length
    const encode = vi.fn((type: string) => data(type, PICTURE_MAX - head))
    expect(encodeWithin(encode)).toHaveLength(PICTURE_MAX)
    expect(encode).toHaveBeenCalledTimes(1)
  })

  it('goes on to WebP, then JPEG', () => {
    expect(
      encodeWithin((type) =>
        data(type, type === 'image/png' ? PICTURE_MAX : 9),
      ),
    ).toBe(data('image/webp', 9))
    // Safari answers a PNG where it can't write WebP.
    expect(
      encodeWithin((type) =>
        type === 'image/jpeg' ? data(type, 9) : data('image/png', PICTURE_MAX),
      ),
    ).toBe(data('image/jpeg', 9))
  })

  it('answers null when nothing fits', () => {
    expect(encodeWithin((type) => data(type, PICTURE_MAX))).toBeNull()
  })
})

describe('sizedSvg', () => {
  const svg = (attributes: string) =>
    `<svg xmlns="http://www.w3.org/2000/svg" ${attributes}><path d="M0 0"/></svg>`
  const read = (markup: string) => {
    const { documentElement: made } = new DOMParser().parseFromString(
      sizedSvg(markup),
      'image/svg+xml',
    )
    return ['width', 'height', 'viewBox'].map((name) => made.getAttribute(name))
  }

  it('gives one with only a viewBox a size of its shape', () => {
    expect(read(svg('viewBox="0 0 24 12"'))).toEqual(['128', '64', '0 0 24 12'])
    expect(read(svg('width="100%" height="1em" viewBox="0,0,24,24"'))).toEqual([
      '128',
      '128',
      '0,0,24,24',
    ])
  })

  it('scales one with a size, and one that says nothing fills the picture', () => {
    expect(read(svg('width="600px" height="300"'))).toEqual([
      '128',
      '64',
      '0 0 600 300',
    ])
    expect(read(svg(''))).toEqual(['128', '128', null])
  })

  it.each([
    ['6in', '3in', '0 0 576 288'],
    ['2.54cm', '12.7mm', '0 0 96 48'],
    ['72PT', '3pc', '0 0 96 48'],
    ['101.6Q', '48', '0 0 96 48'],
  ])('keeps all of one that is %s by %s', (width, height, box) => {
    const [w, h, viewBox] = read(svg(`width="${width}" height="${height}"`))
    expect([w, h]).toEqual(['128', '64'])
    const rounded = viewBox?.split(' ').map((n) => Math.round(Number(n)))
    expect(rounded?.join(' ')).toBe(box)
  })

  it('takes the shape from the viewBox when only one side is known', () => {
    for (const one of ['width="24"', 'width="100%" height="600"'])
      expect(read(svg(`${one} viewBox="0 0 100 50"`))).toEqual([
        '128',
        '64',
        '0 0 100 50',
      ])
  })

  it('refuses what is no SVG', () => {
    expect(() =>
      sizedSvg('<html xmlns="http://www.w3.org/1999/xhtml"/>'),
    ).toThrow()
  })
})

describe('projectPictureFrom', () => {
  it('answers what was drawn, also for an SVG', async () => {
    const drawn = async () => (type: string) => data(type, 4)
    for (const type of ['image/jpeg', 'image/svg+xml'])
      expect(await projectPictureFrom(file(type), drawn)).toBe(
        data('image/png', 4),
      )
  })

  it('says in plain words what is wrong', async () => {
    const draw = vi.fn(async () => (type: string) => data(type, PICTURE_MAX))
    await expect(projectPictureFrom(file('text/html'), draw)).rejects.toThrow(
      'Choose a PNG, JPEG, WebP or SVG.',
    )
    await expect(
      projectPictureFrom(file('image/png', 11 * 1024 * 1024), draw),
    ).rejects.toThrow('The file is too large: at most 10 MB.')
    expect(draw).not.toHaveBeenCalled()
    await expect(projectPictureFrom(file('image/png'), draw)).rejects.toThrow(
      'This picture stays too large.',
    )
    await expect(
      projectPictureFrom(file('image/png'), () => Promise.reject(new Error())),
    ).rejects.toThrow("This picture can't be read.")
  })
})
