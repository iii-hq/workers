import { describe, expect, it, vi } from 'vitest'
import { signInsCopying } from './sign-ins-copying'

const ADDRESS = 'https://iii.example.com'
const offer = { ticket: 't-1', secret_code: 'made-up', seconds: 300, profile: 'p-1' }
const loaded = { profile: 'Work', sites: [], browser_ended: false, not_begun: [] }

/** A worker whose answers come when the test says so. */
function worker() {
  const waiting: { id: string; input: unknown; answer: (value: unknown) => void }[] = []
  const call = vi.fn(
    (id: string, input: unknown) =>
      new Promise((answer) => {
        waiting.push({ id: id.replace('browser::sign-ins::', ''), input, answer })
      }),
  )
  return {
    copying: signInsCopying({ call } as never),
    asked: () => waiting.map(({ id }) => id),
    input: (at: number) => waiting[at]?.input,
    answer: async (at: number, value: unknown) => {
      waiting[at]?.answer(value)
      // What waits for it goes on.
      await new Promise((done) => setTimeout(done, 0))
    },
  }
}

describe('one copying of sign-ins', () => {
  it('is cancelled when the dialog closes, and says so once that is done', async () => {
    const { copying, asked, input, answer } = worker()
    const started = copying.start({ profile: 'p-1' }, ADDRESS)
    await answer(0, offer)
    expect(await started).toEqual(offer)
    const after = vi.fn()
    copying.close(after)
    expect(asked()).toEqual(['offer', 'cancel'])
    expect(input(1)).toEqual({ ticket: 't-1' })
    expect(after).not.toHaveBeenCalled()
    await answer(1, { cancelled: true })
    expect(after).toHaveBeenCalledOnce()
    copying.close(after)
    expect(asked()).toHaveLength(2)
  })

  it('is cancelled when the dialog closed while the code was being made', async () => {
    const { copying, asked, input, answer } = worker()
    const started = copying.start({ newProfile: 'New profile' }, ADDRESS)
    expect(input(0)).toEqual({ profile: 'New profile', new_profile: true, address: ADDRESS })
    const after = vi.fn()
    copying.close(after)
    expect(asked()).toEqual(['offer'])
    await answer(0, offer)
    expect(await started).toBeNull()
    expect(asked()).toEqual(['offer', 'cancel'])
    await answer(1, { cancelled: true })
    expect(after).toHaveBeenCalledOnce()
  })

  it('goes on when React closed and opened the dialog again', async () => {
    const { copying, asked, answer } = worker()
    copying.close(() => {})
    copying.open()
    const started = copying.start({ profile: 'p-1' }, ADDRESS)
    await answer(0, offer)
    expect(await started).toEqual(offer)
    expect(asked()).toEqual(['offer'])
  })

  it('loads once, however often it is pressed', async () => {
    const { copying, asked, answer } = worker()
    const started = copying.start({ profile: 'p-1' }, ADDRESS)
    await answer(0, offer)
    await started
    const both = [copying.load(), copying.load()]
    expect(asked()).toEqual(['offer', 'load'])
    await answer(1, loaded)
    expect(await Promise.all(both)).toEqual([loaded, loaded])
  })

  it('has nothing to load without a code', async () => {
    const { copying, asked } = worker()
    await expect(copying.load()).rejects.toThrow('nothing to load')
    expect(asked()).toEqual([])
  })
})
