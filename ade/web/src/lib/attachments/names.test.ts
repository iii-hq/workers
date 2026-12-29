import { describe, expect, it } from 'vitest'

import { inNameOrder, nameToAsk, storedName, withOwnNames } from './names'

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

/** A chip and the name its file came with. */
const chip = (name: string, own = name) => ({ name, file: new File([], own) })

/** What a store that has `there` answers, asked in the order the chips go. */
function stored(chips: ReturnType<typeof chip>[], there: string[] = []) {
  const files = there.map((name) => ({ name }))
  const answered = new Map<string, string>()
  for (const each of inNameOrder(chips)) {
    const [file] = withOwnNames([{ name: nameToAsk(each, chips) }], files)
    files.push(file)
    answered.set(each.name, file.name)
  }
  return chips.map(({ name }) => answered.get(name))
}

describe('names in the store', () => {
  const first = chip('image.png')
  const second = chip('image-2.png', 'image.png')

  // Prevents: the names of two screenshots changed over when the message goes
  // out, because the second one stands first in the sentence.
  it('are the names on the chips, wherever they stand', () => {
    expect(stored([first, second])).toEqual(['image.png', 'image-2.png'])
    expect(stored([second, first])).toEqual(['image-2.png', 'image.png'])
    expect(stored([second])).toEqual(['image-2.png'])
  })

  it('go on counting in a chat that has the name', () => {
    expect(stored([second, first], ['image.png'])).toEqual([
      'image-3.png',
      'image-2.png',
    ])
  })

  // Prevents: `image-2-2.png`, asked for once the store called the first one
  // `image-2.png`.
  it('go on counting when the first one was renamed meanwhile', () => {
    const renamed = { ...chip('image-2.png', 'image.png'), attachmentId: 'a_1' }
    expect(nameToAsk(second, [renamed, second])).toBe('image.png')
  })

  it('leave a name alone that only looks numbered', () => {
    const own = chip('image-2.png')
    expect(nameToAsk(own, [first, own])).toBe('image-2.png')
    const plan = chip('plan.png', 'image.png')
    expect(nameToAsk(plan, [first, plan])).toBe('plan.png')
    const pasted = chip('pasted.png', '')
    expect(nameToAsk(pasted, [pasted])).toBe('pasted.png')
    expect(nameToAsk({ name: 'image-2.png' }, [first])).toBe('image-2.png')
  })

  it('stay apart with a store that does not number', () => {
    expect(storedName('image.png', second, [first, second])).toBe('image-2.png')
    expect(storedName('image-3.png', second, [first, second])).toBe(
      'image-3.png',
    )
    expect(storedName('image.png', first, [first])).toBe('image.png')
  })
})
