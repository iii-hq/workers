import type { Host } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { openFileInIde, terminalFiles } from '../terminal-files'

const worker = (success = true) => vi.fn(async (_id: string, _input: unknown) => ({ results: [{ success }] }))
const hostWith = (call: ReturnType<typeof worker>, open?: () => void) =>
  ({ iii: { call }, ...(open ? { panels: { open } } : {}) }) as unknown as Host

it('asks the function that also reads the file, for its facts only', async () => {
  const call = worker()
  const files = terminalFiles(hostWith(call), () => '/repo', () => vi.fn())
  expect(files.folder).toBe('/repo')
  expect(await files.exists('/repo/a.ts')).toBe(true)
  expect(call).toHaveBeenCalledExactlyOnceWith('coder::read-file', { paths: [{ path: '/repo/a.ts', stat: true }] })
  expect(await terminalFiles(hostWith(worker(false)), () => '/repo', () => vi.fn()).exists('/repo/gone.ts')).toBe(false)
})

it('has links only for files in its own folder, and doesn\'t even ask for others', async () => {
  const call = worker()
  const files = terminalFiles(hostWith(call), () => '/repo', () => vi.fn())
  for (const path of ['/repository/a.ts', '/etc/hosts', '/repo', 'C:\\repo\\a.ts']) expect(await files.exists(path), path).toBe(false)
  expect(call).not.toHaveBeenCalled()
})

it('has no links where nothing can show a file', async () => {
  const call = worker()
  const files = terminalFiles(hostWith(call), () => '/repo', () => undefined)
  expect(await files.exists('/repo/a.ts')).toBe(false)
  expect(call).not.toHaveBeenCalled()
  expect(openFileInIde(hostWith(call))).toBeUndefined()
})

it('opens the IDE beside its own chat, at the line', () => {
  const open = vi.fn()
  openFileInIde(hostWith(worker(), open), 'chat-a')?.({ path: '/repo/a.ts', line: 4, column: 2 })
  expect(open).toHaveBeenCalledExactlyOnceWith({
    pageId: 'ide',
    conversationId: 'chat-a',
    context: { type: 'file', path: '/repo/a.ts', line: 4, column: 2 },
  })
})
