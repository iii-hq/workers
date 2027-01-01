import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { IMAGE_CHUNK_BYTES } from '../large-file'
import { SAVE_MAX_BYTES, useSaveFile } from '../save-file'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))

/** A worker whose answers wait until the test lets them go, one by one. */
function worker(size: number) {
  const waiting: (() => void)[] = []
  let asked = 0
  const call = (_id: string, { path, offset, length }: { path: string; offset: number; length: number }) =>
    new Promise((resolve, reject) => {
      asked += 1
      waiting.push(() => {
        if (path.endsWith('.env')) reject(new Error('protected'))
        const bytes = Math.min(length, size - offset)
        resolve({ path, size, offset, length: bytes, content: btoa('x'.repeat(bytes)), mtime: 1, eof: true })
      })
    })
  return {
    host: { iii: { call } } as unknown as Host,
    asked: () => asked,
    answer: async () => {
      for (const go of waiting.splice(0)) go()
      await new Promise((resolve) => setTimeout(resolve))
    },
  }
}

function open(size: number) {
  const { host, answer, asked } = worker(size)
  const deliver = vi.fn<(name: string, blob: Blob) => void>()
  const view = mount((props: { host: Host }) => useSaveFile(props.host, deliver), { host })
  return { answer, asked, deliver, view }
}

describe('downloading a file', () => {
  it('hands a small one over without a word', async () => {
    const { answer, deliver, view } = open(3)
    view.result.save(['/w/out/plan.pdf'])
    expect(view.result.state).toBeNull()
    await answer()
    expect(deliver).toHaveBeenCalledTimes(1)
    const [name, blob] = deliver.mock.calls[0]
    expect([name, await blob.text()]).toEqual(['plan.pdf', 'xxx'])
    expect(view.result.state).toBeNull()
  })

  it('shows how far a large one is, and can be cancelled', async () => {
    const { answer, deliver, view } = open(IMAGE_CHUNK_BYTES * 2)
    view.result.save(['/w/film.mp4'])
    await answer()
    expect(view.result.state).toEqual({
      name: 'film.mp4',
      phase: 'reading',
      received: IMAGE_CHUNK_BYTES,
      total: IMAGE_CHUNK_BYTES * 2,
    })
    view.result.dismiss()
    expect(view.result.state).toBeNull()
    await answer()
    expect(deliver).not.toHaveBeenCalled()
    expect(view.result.state).toBeNull()
  })

  it('says why there is none', async () => {
    const locked = open(3)
    locked.view.result.save(['/w/.env'])
    await locked.answer()
    expect(locked.view.result.state).toEqual({ name: '.env', phase: 'failed', message: 'protected' })
    const huge = open(SAVE_MAX_BYTES + 1)
    huge.view.result.save(['/w/disk.img'])
    await huge.answer()
    expect(huge.view.result.state).toMatchObject({ phase: 'failed', message: expect.stringContaining('over the limit') })
    expect(huge.deliver).not.toHaveBeenCalled()
  })

  it('leaves the first one when another is asked for', async () => {
    const { answer, deliver, view } = open(3)
    view.result.save(['/w/a.txt'])
    view.result.save(['/w/b.txt'])
    await answer()
    expect(deliver.mock.calls.map(([name]) => name)).toEqual(['b.txt'])
  })

  it('saves several one after the other, and goes on past one that fails', async () => {
    const { answer, deliver, view } = open(3)
    view.result.save(['/w/a.txt', '/w/.env', '/w/b/a.txt'])
    expect(view.result.state).toEqual({ name: 'a.txt (1 of 3)', phase: 'reading', received: 0, total: 0 })
    await answer()
    expect(view.result.state).toMatchObject({ name: '.env (2 of 3)' })
    await answer()
    await answer()
    expect(deliver.mock.calls.map(([name]) => name)).toEqual(['a.txt', 'a.txt'])
    expect(view.result.state).toEqual({ name: '1 of 3 files', phase: 'failed', message: 'w/.env: protected' })
  })

  it('reads no further file once the page is gone', async () => {
    const { answer, asked, view } = open(3)
    view.result.save(['/w/a.txt', '/w/b.txt'])
    view.unmount()
    await answer()
    await answer()
    expect(asked()).toBe(1)
  })

  it('stops the rest when it is cancelled', async () => {
    const { answer, deliver, view } = open(3)
    view.result.save(['/w/a.txt', '/w/b.txt', '/w/c.txt'])
    await answer()
    view.result.dismiss()
    await answer()
    await answer()
    expect(deliver.mock.calls.map(([name]) => name)).toEqual(['a.txt'])
    expect(view.result.state).toBeNull()
  })
})
