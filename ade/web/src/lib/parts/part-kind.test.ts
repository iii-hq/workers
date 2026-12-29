// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPartKind, type PartOffer } from './part-kind'

const own = [
  { key: 'ade:new', title: 'New' },
  { key: 'ade:old', title: 'Old' },
]
const theirs = (revision = '1', id = 'mine') => ({
  key: `worker/${id}`,
  title: id,
  path: 'worker/page.js',
  revision,
})
const kind = () =>
  createPartKind<PartOffer>({
    entry: 'console-test',
    own,
    standard: 'ade:new',
    standIn: 'ade:old',
  })

beforeEach(() => localStorage.clear())

describe('a part with more than one look', () => {
  it('draws its standard one until something is chosen', () => {
    const part = kind()
    expect(part.view()).toMatchObject({ choice: null, wanted: 'ade:new' })
    part.choose('ade:old')
    expect(part.view()).toMatchObject({ choice: 'ade:old', wanted: 'ade:old' })
    // The next visit, before the engine has answered.
    expect(kind().view().wanted).toBe('ade:old')
  })

  it("follows the engine with the console's own looks, without a question", () => {
    const part = kind()
    expect(part.receive('ade:old')).toBeNull()
    expect(part.view()).toMatchObject({ wanted: 'ade:old' })
    expect(part.view().question).toBeUndefined()
    part.receive(null)
    expect(part.view().wanted).toBe('ade:new')
  })

  it('takes what it cannot read, or has not got, for nothing chosen', () => {
    const part = kind()
    for (const value of [7, 'new', 'a/b/c', { key: 'ade:old' }]) {
      part.receive(value)
      expect(part.view()).toMatchObject({ choice: null, wanted: 'ade:new' })
    }
    part.receive('ade:gone')
    expect(part.view()).toMatchObject({ choice: 'ade:gone', wanted: 'ade:old' })
  })

  it("asks before it draws a worker's look that was chosen elsewhere", () => {
    const part = kind()
    part.receive('worker/mine')
    // Not running here: nothing to ask about yet.
    expect(part.view()).toMatchObject({ wanted: 'ade:old' })
    expect(part.view().question).toBeUndefined()
    part.offer(theirs())
    expect(part.view().question?.key).toBe('worker/mine')
    expect(part.view().wanted).toBe('ade:old')
    part.answer(true)
    expect(part.view()).toMatchObject({ wanted: 'worker/mine' })
    expect(part.view().question).toBeUndefined()
  })

  it('keeps a no until the person chooses the look here', () => {
    const part = kind()
    part.offer(theirs())
    part.receive('worker/mine')
    part.answer(false)
    for (const value of ['ade:new', 'worker/mine', null, 'worker/mine']) {
      part.receive(value)
      expect(part.view().question).toBeUndefined()
      expect(part.view().wanted).not.toBe('worker/mine')
    }
    part.choose('worker/mine')
    expect(part.view().wanted).toBe('worker/mine')
  })

  it('loads new code of a look in use, also on the next visit', () => {
    const part = kind()
    const off = part.offer(theirs('1'))
    part.choose('worker/mine')
    part.offer(theirs('2'))
    off()
    expect(part.view()).toMatchObject({ wanted: 'worker/mine' })
    const next = kind()
    // Its worker isn't there yet: the place says so and waits for it.
    expect(next.view().wanted).toBe('worker/mine')
    next.offer(theirs('3'))
    expect(next.view()).toMatchObject({ wanted: 'worker/mine' })
    expect(next.view().question).toBeUndefined()
  })

  it('asks again when it is switched to code the person never agreed to', () => {
    const part = kind()
    const off = part.offer(theirs('1'))
    part.choose('worker/mine')
    part.receive('ade:new')
    part.receive('worker/mine')
    expect(part.view().wanted).toBe('worker/mine')
    part.receive('ade:new')
    part.offer(theirs('2'))
    off()
    part.receive('worker/mine')
    expect(part.view().question?.revision).toBe('2')
    expect(part.view().wanted).toBe('ade:old')
  })

  it.each([
    ['one the person never agreed to here', false, true],
    ['one the person agreed to that is away', true, false],
    ["the console's own", false, false],
  ])(
    'asks for new code of a look left in between for %s',
    (to, agreed, runs) => {
      const part = kind()
      const own = to === "the console's own"
      const offOther = part.offer(theirs('1', 'other'))
      if (agreed) part.choose('worker/other')
      if (!runs) offOther()
      const off = part.offer(theirs('1'))
      part.choose('worker/mine')
      part.receive(own ? 'ade:old' : 'worker/other')
      expect(part.view().wanted).not.toBe('worker/mine')
      part.offer(theirs('2'))
      off()
      part.receive('worker/mine')
      expect(part.view()).toMatchObject({
        wanted: 'ade:old',
        question: { key: 'worker/mine', revision: '2' },
      })
      // The next visit asks too.
      const next = kind()
      next.offer(theirs('2'))
      expect(next.view().question?.key).toBe('worker/mine')
    },
  )

  it('gives the engine a choice made before it could keep one', async () => {
    const part = kind()
    part.choose('ade:old')
    expect(part.receive(null)).toBe('ade:old')
    const save = vi.fn(async () => undefined)
    part.storeWith(save)
    part.choose('ade:old')
    expect(save).toHaveBeenCalledWith('ade:old')
    // An older answer on its way changes nothing while it is stored.
    expect(part.receive('ade:new')).toBeNull()
    expect(part.view().wanted).toBe('ade:old')
    await vi.waitFor(() => {
      expect(part.receive(null)).toBeNull()
      expect(part.view().choice).toBeNull()
    })
  })

  it('lets the engine win over a choice it could not store', async () => {
    const said = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const part = kind()
    part.storeWith(async () => {
      throw new Error('away')
    })
    part.choose('ade:old')
    expect(part.view().wanted).toBe('ade:old')
    await vi.waitFor(() => expect(said).toHaveBeenCalled())
    await vi.waitFor(() => {
      part.receive('ade:new')
      expect(part.view().wanted).toBe('ade:new')
    })
  })

  it('works for this visit when the browser keeps nothing', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    const part = kind()
    part.offer(theirs())
    part.receive('worker/mine')
    part.answer(true)
    expect(part.view().wanted).toBe('worker/mine')
    vi.restoreAllMocks()
  })
})
