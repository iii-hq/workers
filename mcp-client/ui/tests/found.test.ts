import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { createApi } from '../src/api'
import { type FoundServer, type FoundServers, foundProblems, foundRows, lookedIn } from '../src/found'
import { finalEntry, rowBlockers, startValues } from '../src/importer'

const place = { agent: 'Codex', file: '~/.codex/config.toml', project: null }
const server = (over: Partial<FoundServer>): FoundServer => ({
  name: 'docs',
  places: [place],
  entry: { type: 'http', url: 'https://mcp.example.com/mcp' },
  target: 'https://mcp.example.com/mcp',
  needs: [],
  left_out: [],
  notes: [],
  skipped: null,
  ...over,
})
const found = (...servers: FoundServer[]): FoundServers => ({
  files: [],
  projects_skipped: 0,
  servers_skipped: 0,
  servers,
})
const local = server({
  name: 'Acme Files',
  entry: {
    type: 'stdio',
    command: 'npx',
    args: ['-y', '@acme/files', '--token', ''],
    env: { LOG_LEVEL: '', REGION: 'env://REGION' },
    cwd: '',
  },
  target: 'npx -y @acme/files --token …',
  needs: [
    { path: '/args/3', label: 'Argument 4, after --token', secret: true },
    { path: '/env/LOG_LEVEL', label: 'LOG_LEVEL', secret: true },
    { path: '/cwd', label: 'Working directory (absolute path)', secret: false },
  ],
  left_out: [{ field: 'headersHelper', note: 'not run' }, { field: 'timeout' }],
  notes: ['default for `REGION` dropped'],
})

describe('foundRows', () => {
  it('makes a row that asks for each value left in the file', () => {
    const [row] = foundRows(found(local), []).rows
    expect(row).toMatchObject({
      originalName: 'Acme Files',
      name: 'acme-files',
      status: 'new',
      transport: 'stdio',
      secrets: [],
      envRefs: ['REGION'],
      ignored: [{ field: 'headersHelper', note: 'not run' }, { field: 'timeout' }],
      notes: ['Codex: `~/.codex/config.toml`', 'default for `REGION` dropped'],
    })
    expect(startValues(row)).toEqual({ '/args/3': '', '/env/LOG_LEVEL': '', '/cwd': '' })
    expect(rowBlockers(row, startValues(row))).toHaveLength(3)
  })

  it('stores what is typed in the vault, a folder in the entry', () => {
    const [row] = foundRows(found(local), []).rows
    const { entry, toStore, toShare } = finalEntry(row, {
      '/args/3': 'typed-a',
      '/env/LOG_LEVEL': 'debug',
      '/cwd': '/w',
    })
    expect(entry).toMatchObject({
      args: ['-y', '@acme/files', '--token', 'secret://ACME_FILES_TOKEN'],
      env: { LOG_LEVEL: 'secret://ACME_FILES_LOG_LEVEL', REGION: 'env://REGION' },
      cwd: '/w',
    })
    expect(toStore).toEqual([
      { name: 'ACME_FILES_TOKEN', value: 'typed-a' },
      { name: 'ACME_FILES_LOG_LEVEL', value: 'debug' },
    ])
    expect(toShare).toEqual(['REGION'])
  })

  it('names each server once, and says what is already here or cannot be imported', () => {
    const old = server({ name: '', entry: {}, target: '', skipped: 'SSE is not supported' })
    const { rows, sourceLabel } = foundRows(found(server({}), server({}), old), ['docs'])
    expect(sourceLabel).toBe('Found on this computer')
    expect(rows.map((r) => [r.name, r.status, r.transport, r.skipReason])).toEqual([
      ['docs', 'replaces', 'http', undefined],
      ['docs-2', 'new', 'http', undefined],
      ['server', 'skipped', null, 'SSE is not supported'],
    ])
    expect(rows[2].originalName).toBe('unnamed')
  })

  it('says a field or a note once', () => {
    const [row] = foundRows(
      found(
        server({
          left_out: [{ field: 'another field' }, { field: 'env_vars', note: 'x' }, { field: 'another field' }],
          notes: ['default for `A` dropped', 'default for `A` dropped'],
        }),
      ),
      [],
    ).rows
    expect(row.ignored).toEqual([{ field: 'another field' }, { field: 'env_vars', note: 'x' }])
    expect(row.notes).toEqual(['Codex: `~/.codex/config.toml`', 'default for `A` dropped'])
  })

  it('lists every file that has the server', () => {
    const shop = { agent: 'Claude Code', file: '~/shop/.mcp.json', project: '~/shop' }
    const [row] = foundRows(found(server({ places: [place, shop] })), []).rows
    expect(row.notes).toEqual(['Codex: `~/.codex/config.toml`', 'Claude Code: `~/shop/.mcp.json` for `~/shop`'])
  })
})

it('says which files could not be used, and where it looked', () => {
  const files: FoundServers['files'] = [
    { agent: 'Claude Code', file: '~/.claude.json', state: 'invalid' },
    { agent: 'Codex', file: '~/.codex/config.toml', state: 'absent' },
  ]
  const nothing = { files, projects_skipped: 0, servers_skipped: 0, servers: [] }
  expect(foundProblems(nothing)).toEqual(['`~/.claude.json` is not valid, so its servers are not listed'])
  expect(lookedIn(nothing)).toBe('`~/.claude.json`, `~/.codex/config.toml`')
})

it('says when a file did not answer and when projects were left out', () => {
  const files: FoundServers['files'] = [{ agent: 'Claude Code', file: '~/shop/.mcp.json', state: 'timed_out' }]
  expect(foundProblems({ files, projects_skipped: 3, servers_skipped: 0, servers: [] })).toEqual([
    '`~/shop/.mcp.json` took too long, so servers in it may be missing',
    "3 project folders were not looked into. For a server missing here, choose its project's `.mcp.json` as a file",
  ])
  expect(foundProblems({ files: [], projects_skipped: 1, servers_skipped: 0, servers: [] })[0]).toContain(
    '1 project folder was',
  )
  expect(foundProblems({ files: [], projects_skipped: 0, servers_skipped: 10, servers: [] })).toEqual([
    '10 servers were left out: only the first 200 of a file are listed',
  ])
})

it('looks only when it is asked to', async () => {
  const calls: string[] = []
  const call = async (fn: string) => {
    calls.push(fn)
    return found()
  }
  const api = createApi({ call } as unknown as ExtensionIii)
  expect(calls).toEqual([])
  expect(await api.findServers()).toEqual(found())
  expect(calls).toEqual(['mcp-client::found::list'])
})
