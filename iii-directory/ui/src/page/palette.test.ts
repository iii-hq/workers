import type { Host } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { registerDirectoryPalette } from './palette'
import { PAGE_TITLE } from './title'

interface Source {
  title: string
  search: (
    query: string,
    options: { signal: AbortSignal },
  ) => Promise<{ id: string; title: string; detail: string; run(): void }[]>
}
interface Command {
  id: string
  title: string
  keywords?: string[]
  run(): void
}

function setup(call: (functionId: string) => Promise<unknown>) {
  const registerSource = vi.fn()
  const register = vi.fn()
  const open = vi.fn()
  const host = {
    iii: { call: vi.fn(call) },
    palette: { registerSource },
    commands: { register },
    panels: { open },
  } as unknown as Host
  registerDirectoryPalette(host)
  return {
    host,
    open,
    source: registerSource.mock.calls[0][0] as Source,
    commands: register.mock.calls[0][1] as Command[],
  }
}

const lists = async (functionId: string) => {
  if (functionId === 'directory::skills::list') {
    return { skills: [{ id: 'one', title: 'One', description: '' }] }
  }
  if (functionId === 'directory::agents::list') {
    return { agents: [{ id: 'three', name: 'Three', description: '' }] }
  }
  if (functionId === 'directory::kits::list') {
    return { kits: [{ kit: 'iii/deepwork', version: '0.1.0' }] }
  }
  throw new Error(`unexpected function: ${functionId}`)
}

it('searches skills and agents without command prompts', async () => {
  const { host, source } = setup(lists)
  await expect(source.search('one', { signal: new AbortController().signal })).resolves.toHaveLength(1)
  expect(host.iii.call).not.toHaveBeenCalledWith('directory::system-prompts::list', {})
})

it('is named for what it holds, and finds a kit by name', async () => {
  const { source, open } = setup(lists)
  expect(source.title).toBe(PAGE_TITLE)
  const rows = await source.search('deepwork', {
    signal: new AbortController().signal,
  })
  expect(rows.map((row) => [row.title, row.detail])).toEqual([['iii/deepwork', 'Kit']])
  rows[0].run()
  expect(open).toHaveBeenCalledWith({
    pageId: 'directory',
    context: { collection: 'kits', kit: 'iii/deepwork' },
  })
})

it('still answers when one collection cannot (kits on an older worker)', async () => {
  const { source } = setup(async (functionId) => {
    if (functionId === 'directory::kits::list') throw new Error('not found')
    return lists(functionId)
  })
  const rows = await source.search('three', {
    signal: new AbortController().signal,
  })
  expect(rows.map((row) => row.detail)).toEqual(['Agent'])
})

it('opens each section by the word people look for', () => {
  const { commands, open } = setup(lists)
  expect(commands.map((command) => command.title)).toEqual([
    'Open Agents',
    'Open Skills',
    'Open Kits',
    'New agent',
    'New skill',
    'Install kit',
  ])
  commands[5].run()
  expect(open).toHaveBeenLastCalledWith({pageId: 'directory', context: {collection: 'kits', action: 'install'}})
  // Nobody types "directory", but the old name still finds it.
  for (const command of commands.slice(0, 3)) {
    expect(command.keywords).toContain('directory')
  }
  commands[2].run()
  expect(open).toHaveBeenLastCalledWith({
    pageId: 'directory',
    context: { collection: 'kits' },
  })
  commands[3].run()
  expect(open).toHaveBeenLastCalledWith({
    pageId: 'directory',
    context: { collection: 'agents', action: 'create' },
  })
})
