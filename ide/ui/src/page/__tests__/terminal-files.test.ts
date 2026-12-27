import type { Host } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { openFileInIde, terminalFiles } from '../terminal-files'

const hostWith = (call: (id: string, input: unknown) => Promise<unknown>, open?: () => void) =>
  ({ iii: { call }, ...(open ? { panels: { open } } : {}) }) as unknown as Host

it('asks the function that also opens the file, for its facts only', async () => {
  const call = vi.fn(async () => ({ size: 3 }))
  const files = terminalFiles(hostWith(call), () => '/repo', () => vi.fn())
  expect(files.folder).toBe('/repo')
  expect(await files.exists('/repo/a.ts')).toBe(true)
  expect(call).toHaveBeenCalledExactlyOnceWith('coder::read-file', { path: '/repo/a.ts', stat: true })
})

it('has no links where nothing can show a file', async () => {
  const call = vi.fn(async () => ({}))
  const files = terminalFiles(hostWith(call), () => '/repo', () => undefined)
  expect(await files.exists('/repo/a.ts')).toBe(false)
  expect(call).not.toHaveBeenCalled()
  expect(openFileInIde(hostWith(call))).toBeUndefined()
})

it("opens the IDE beside the chat, at the line", () => {
  const open = vi.fn()
  openFileInIde(hostWith(vi.fn(), open))?.({ path: '/repo/a.ts', line: 4, column: 2 })
  expect(open).toHaveBeenCalledExactlyOnceWith({
    pageId: 'ide',
    context: { type: 'file', path: '/repo/a.ts', line: 4, column: 2 },
  })
})
