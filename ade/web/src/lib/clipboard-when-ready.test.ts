// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { copyTextWhenReady } from './clipboard'

afterEach(() => vi.unstubAllGlobals())

const withClipboard = (clipboard: Partial<Clipboard>) =>
  vi.stubGlobal('navigator', { clipboard })

it('hands the browser the promise, before the text is there', async () => {
  const items: Record<string, Promise<Blob>>[] = []
  vi.stubGlobal(
    'ClipboardItem',
    class {
      constructor(item: Record<string, Promise<Blob>>) {
        items.push(item)
      }
    },
  )
  const write = vi.fn(async () => {
    await items[0]['text/plain']
  })
  withClipboard({ write })
  let ready = (_: string) => {}
  const copied = copyTextWhenReady(new Promise((resolve) => (ready = resolve)))
  expect(write).toHaveBeenCalledTimes(1)
  ready('all of it')
  expect(await copied).toBe(true)
  expect((await items[0]['text/plain']).size).toBe('all of it'.length)
})

it('writes the text itself where a promise is not taken', async () => {
  const writeText = vi.fn(async () => {})
  vi.stubGlobal('ClipboardItem', undefined)
  withClipboard({ writeText })
  expect(await copyTextWhenReady(Promise.resolve('all'))).toBe(true)
  expect(writeText).toHaveBeenCalledWith('all')
})

it('fails when the text can’t be had', async () => {
  const writeText = vi.fn(async () => {})
  withClipboard({ writeText })
  await expect(
    copyTextWhenReady(Promise.reject(new Error('offline'))),
  ).rejects.toThrow('offline')
  expect(writeText).not.toHaveBeenCalled()
})

it('leaves no failure unheard when the browser refuses before the text fails', async () => {
  vi.stubGlobal('ClipboardItem', class {})
  withClipboard({ write: async () => Promise.reject(new Error('denied')) })
  let fail = () => {}
  const copied = copyTextWhenReady(
    new Promise((_, reject) => {
      fail = () => reject(new Error('offline'))
    }),
  )
  const settled = expect(copied).rejects.toThrow('offline')
  await new Promise((resolve) => setTimeout(resolve, 0))
  fail()
  await settled
  // Vitest fails the run on a rejection nobody listens to.
  await new Promise((resolve) => setTimeout(resolve, 0))
})
