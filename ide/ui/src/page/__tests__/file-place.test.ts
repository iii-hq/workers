import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { splitFilePlace } from '../file-place'
import { registerShellPalette } from '../palette'

describe('splitFilePlace', () => {
  it.each([
    ['src/pty.rs:1234', { path: 'src/pty.rs', place: { line: 1234 } }],
    [' src/pty.rs:12:5: ', { path: 'src/pty.rs', place: { line: 12, column: 5 } }],
    ['src/pty.rs:12-40', { path: 'src/pty.rs', place: { line: 12, endLine: 40 } }],
    ['src/pty.rs:40-12', { path: 'src/pty.rs', place: { line: 12, endLine: 40 } }],
    ['src/pty.rs#L12', { path: 'src/pty.rs', place: { line: 12 } }],
    ['src/pty.rs#L12-L40', { path: 'src/pty.rs', place: { line: 12, endLine: 40 } }],
    ['src/pty.rs:12:5-20', { path: 'src/pty.rs', place: { line: 12, column: 5 } }],
    ['src/pty.rs#L12C5-L14C8', { path: 'src/pty.rs', place: { line: 12, column: 5, endLine: 14 } }],
    ['src/a.ts(12,5): error', { path: 'src/a.ts(12,5): error' }],
    ['src/a.ts(12,5):', { path: 'src/a.ts', place: { line: 12, column: 5 } }],
    ['/repo/src/pty.rs:12', { path: 'src/pty.rs', place: { line: 12 } }],
    ['/repository/a.rs:12', { path: '/repository/a.rs', place: { line: 12 } }],
    ['./src/pty.rs', { path: 'src/pty.rs' }],
    // On the way to a line, and no line at all.
    ['pty.rs:', { path: 'pty.rs' }],
    ['pty.rs:0', { path: 'pty.rs' }],
    [`pty.rs:${'9'.repeat(20)}`, { path: 'pty.rs' }],
    // Nothing but a name.
    ['page index', { path: 'page index' }],
    ['Invoice (12)', { path: 'Invoice (12)' }],
    ['report(1,2)', { path: 'report(1,2)' }],
    ['v1.2', { path: 'v1.2' }],
    ['/repo/:12', { path: '/repo/:12' }],
    [':12', { path: ':12' }],
    ['', { path: '' }],
  ])('reads %j', (query, wanted) => {
    expect(splitFilePlace(query, '/repo')).toEqual(wanted)
  })

  it('takes a folder that ends in a slash, and none', () => {
    expect(splitFilePlace('/etc/hosts:3', '/')).toEqual({ path: 'etc/hosts', place: { line: 3 } })
    expect(splitFilePlace('/etc/hosts:3', null)).toEqual({ path: '/etc/hosts', place: { line: 3 } })
  })
})

describe('the palette’s # search', () => {
  it('finds the file of a pasted place and opens it there', async () => {
    type Source = Parameters<NonNullable<Host['palette']>['registerSource']>[0]
    let source: Source | undefined
    const call = vi.fn(async () => ({ path_matches: [{ path: '/repo/src/pty.rs', kind: 'file' }] }))
    const open = vi.fn()
    registerShellPalette({
      iii: { call },
      palette: { registerSource: (given: Source) => (source = given) },
      panels: { open },
    } as unknown as Host)

    const search = { workingDir: '/repo', conversationId: null, signal: new AbortController().signal }
    const rows = await source?.search('src/pty.rs:12:5', search)
    expect(call).toHaveBeenCalledWith('coder::search', expect.objectContaining({ query: 'src/pty.rs' }))
    rows?.[0].run()
    expect(open).toHaveBeenCalledWith({
      pageId: 'ide',
      context: { type: 'file', path: '/repo/src/pty.rs', line: 12, column: 5 },
    })
  })
})
