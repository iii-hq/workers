// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  createPartKind,
  hasPartRow,
  type PartOffer,
  standsIn,
} from './part-kind'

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
const kind = () => {
  const part = createPartKind<PartOffer>({
    entry: 'console-test',
    standard: 'ade:new',
    standIn: 'ade:old',
  })
  // The console's own come in like everybody's.
  for (const look of own) part.offer(look)
  return part
}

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
    part.receive('ade:old')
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
    part.receive('worker/mine')
    part.receive('ade:new')
    expect(part.view().wanted).toBe('ade:new')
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
      // The engine has it; then somebody switches.
      part.receive('worker/mine')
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

  it('gives the engine a choice made while it was away, whatever it has', async () => {
    const before = kind()
    before.receive('ade:new')
    before.choose('ade:old')
    // The next visit: still not stored.
    const part = kind()
    const save = vi.fn(async () => undefined)
    part.storeWith(save)
    part.receive('ade:new')
    expect(part.view().wanted).toBe('ade:old')
    expect(save.mock.calls).toEqual([['ade:old']])
    await vi.waitFor(() => {
      // Stored: from now on the engine's word counts.
      part.receive('ade:new')
      expect(part.view().wanted).toBe('ade:new')
    })
    expect(save).toHaveBeenCalledTimes(1)
  })

  it('hands its choice over once, to an engine that has none yet', () => {
    const save = vi.fn(async () => undefined)
    const first = kind()
    first.choose('ade:old')
    first.storeWith(save)
    first.receive(null)
    expect(save.mock.calls).toEqual([['ade:old']])
    // Another browser with a choice of its own comes later: it follows.
    localStorage.clear()
    kind().choose('ade:new')
    const second = kind()
    second.storeWith(save)
    second.receive('ade:old')
    expect(second.view().wanted).toBe('ade:old')
    expect(save).toHaveBeenCalledTimes(1)
  })

  it('keeps what was chosen before the first answer came', () => {
    const save = vi.fn(async () => undefined)
    const part = kind()
    part.choose('ade:old')
    part.storeWith(save)
    part.receive('ade:new')
    expect(part.view().wanted).toBe('ade:old')
    expect(save.mock.calls).toEqual([['ade:old']])
  })

  it("puts another tab's later choice up again when its own save ends last", async () => {
    const one = kind()
    let done = () => {}
    const save = vi.fn(
      (_: string | null) =>
        new Promise<void>((resolve) => {
          done = resolve
        }),
    )
    one.storeWith(save)
    one.choose('ade:old')
    const two = kind()
    two.storeWith(async () => undefined)
    two.choose('ade:new')
    await vi.waitFor(() =>
      expect(
        JSON.parse(localStorage.getItem('iii-part:console-test') ?? '').sent,
      ).toBe(true),
    )
    done()
    await vi.waitFor(() =>
      expect(save.mock.calls).toEqual([['ade:old'], ['ade:new']]),
    )
  })

  it('writes nothing when another tab wrote, so two never answer each other', () => {
    const part = kind()
    const heard = vi.fn()
    const off = part.subscribe(heard)
    part.offer(theirs('1'))
    part.choose('worker/mine')
    // The other tab has newer code of it already.
    const other = kind()
    other.offer(theirs('2'))
    const write = vi.spyOn(Storage.prototype, 'setItem')
    heard.mockClear()
    window.dispatchEvent(
      new StorageEvent('storage', { key: 'iii-part:console-test' }),
    )
    expect(heard).toHaveBeenCalledTimes(1)
    expect(write).not.toHaveBeenCalled()
    expect(part.view()).toMatchObject({ wanted: 'worker/mine' })
    write.mockRestore()
    off()
  })

  it('has something to choose, or to take back, when Settings shows it', () => {
    const one = createPartKind<PartOffer>({
      entry: 'console-one',
      standard: 'ade:new',
    })
    one.offer(own[0])
    expect(hasPartRow(one.view())).toBe(false)
    one.receive('worker/mine')
    expect(standsIn(one.view())).toBe(true)
    expect(hasPartRow(one.view())).toBe(true)
    one.choose('ade:new')
    expect(hasPartRow(one.view())).toBe(false)
    const off = one.offer(theirs())
    one.choose('worker/mine')
    off()
    // Agreed to here, and its worker is away.
    expect(standsIn(one.view())).toBe(false)
    expect(hasPartRow(one.view())).toBe(true)
  })

  it('follows the style until the person chooses here, and again after', async () => {
    const part = kind()
    const save = vi.fn(async (_: string | null) => undefined)
    part.receive(null)
    part.storeWith(save)
    part.followStyle('ade:old')
    expect(part.view()).toMatchObject({
      choice: null,
      fromStyle: 'ade:old',
      wanted: 'ade:old',
    })
    // The style's word is the style's: it isn't stored as a choice.
    expect(save).not.toHaveBeenCalled()
    part.choose('ade:new')
    expect(part.view().wanted).toBe('ade:new')
    part.choose(null)
    expect(part.view()).toMatchObject({ choice: null, wanted: 'ade:old' })
    await vi.waitFor(() =>
      expect(save.mock.calls).toEqual([['ade:new'], [null]]),
    )
    part.followStyle(null)
    expect(part.view().wanted).toBe('ade:new')
  })

  it('takes a choice back that was made while the engine was away', () => {
    const part = kind()
    part.receive('ade:old')
    part.choose(null)
    const save = vi.fn(async (_: string | null) => undefined)
    part.storeWith(save)
    part.receive('ade:old')
    expect(part.view()).toMatchObject({ choice: null, wanted: 'ade:new' })
    expect(save.mock.calls).toEqual([[null]])
  })

  it("says so when it can't draw what the style wants", () => {
    const part = kind()
    part.followStyle('ade:gone')
    expect(part.view()).toMatchObject({ asked: 'ade:gone', wanted: 'ade:old' })
    expect(standsIn(part.view())).toBe(true)
    expect(hasPartRow(part.view())).toBe(true)
    // A worker's look has code: that a style names it is no yes to it.
    part.offer(theirs())
    part.followStyle('worker/mine')
    expect(standsIn(part.view())).toBe(true)
    expect(part.view().question?.key).toBe('worker/mine')
    part.answer(true)
    expect(part.view()).toMatchObject({ choice: null, wanted: 'worker/mine' })
  })

  it('stores one choice at a time, the last one last', async () => {
    const part = kind()
    const done: (() => void)[] = []
    const save = vi.fn(
      (_: string | null) => new Promise<void>((resolve) => done.push(resolve)),
    )
    part.storeWith(save)
    part.choose('ade:old')
    part.choose('ade:new')
    part.choose('ade:old')
    part.choose('ade:new')
    expect(save.mock.calls).toEqual([['ade:old']])
    // An answer on its way changes nothing meanwhile.
    part.receive('ade:old')
    expect(part.view().wanted).toBe('ade:new')
    done[0]()
    await vi.waitFor(() =>
      expect(save.mock.calls).toEqual([['ade:old'], ['ade:new']]),
    )
  })

  it('tries again with the next answer when it could not store', async () => {
    const said = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const part = kind()
    const save = vi.fn(async (_: string | null) => undefined)
    save.mockRejectedValueOnce(new Error('away'))
    part.receive(null)
    part.storeWith(save)
    part.choose('ade:old')
    await vi.waitFor(() => expect(said).toHaveBeenCalled())
    await vi.waitFor(() => {
      part.receive('ade:new')
      expect(save).toHaveBeenCalledTimes(2)
    })
    expect(part.view().wanted).toBe('ade:old')
    said.mockRestore()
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
