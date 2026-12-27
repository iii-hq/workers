import { describe, expect, it } from 'vitest'

import { withOwnNames } from './names'

const named = (arriving: string[], present: string[] = []) =>
  withOwnNames(
    arriving.map((name) => ({ name })),
    present.map((name) => ({ name })),
  ).map(({ name }) => name)

describe('withOwnNames', () => {
  it('keeps a free name and gives a taken one the next free number', () => {
    expect(named(['shot.png'], ['image.png'])).toEqual(['shot.png'])
    expect(named(['image.png'], ['image.png', 'image-2.png'])).toEqual([
      'image-3.png',
    ])
  })

  it('tells files that arrive together apart', () => {
    expect(named(['image.png', 'image.png', 'image-2.png'])).toEqual([
      'image.png',
      'image-2.png',
      'image-2-2.png',
    ])
  })

  it.each([
    ['backup.tar.gz', 'backup-2.tar.gz'],
    ['.tar.gz', '.tar-2.gz'],
    ['v1.2.txt', 'v1.2-2.txt'],
    ['notes', 'notes-2'],
    ['.env', '.env-2'],
    ['ends.', 'ends.-2'],
    ['Report v1. final', 'Report v1. final-2'],
    ['a.averylongending', 'a.averylongending-2'],
  ])('puts the number before the extension: %s', (name, second) => {
    expect(named([name], [name])).toEqual([second])
  })

  it('compares names whatever their case and spelling', () => {
    expect(named(['Image.PNG'], ['image.png'])).toEqual(['Image-2.PNG'])
    expect(named(['Zu\u0308rich.pdf'], ['Z\u00fcrich.pdf'])).toEqual([
      'Z\u00fcrich-2.pdf',
    ])
  })

  it('leaves the files themselves alone', () => {
    const file = { name: 'image.png' }
    const [first, second] = withOwnNames([file, file])
    expect(first).toBe(file)
    expect(second).not.toBe(file)
    expect(file.name).toBe('image.png')
  })
})
