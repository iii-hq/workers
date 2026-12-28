import { describe, expect, it } from 'vitest'
import { parseShellPanelContext, shownFileContext } from '../panel-context'

describe('parseShellPanelContext', () => {
  it('accepts file and exact-diff events', () => {
    expect(parseShellPanelContext({ type: 'file', path: '/repo/a.ts' })).toEqual(
      { type: 'file', path: '/repo/a.ts' },
    )
    expect(
      parseShellPanelContext({
        type: 'change-diff',
        changeId: 'snapshot-1',
        path: '/repo/a.ts',
        canViewFile: true,
      }),
    ).toEqual({
      type: 'change-diff',
      changeId: 'snapshot-1',
      path: '/repo/a.ts',
      canViewFile: true,
    })
  })

  it('carries a line window when the reference names one', () => {
    expect(parseShellPanelContext({ type: 'file', path: '/repo/a.ts', line: 12, endLine: 40 })).toEqual({
      type: 'file',
      path: '/repo/a.ts',
      line: 12,
      endLine: 40,
    })
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 7 })).toEqual({ type: 'file', path: 'a.ts', line: 7 })
    // An end before the start, a zero, or a stray end without a start is dropped, not fatal.
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 9, endLine: 3 })).toEqual({ type: 'file', path: 'a.ts', line: 9 })
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 0 })).toEqual({ type: 'file', path: 'a.ts' })
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', endLine: 3 })).toEqual({ type: 'file', path: 'a.ts' })
  })

  it('rejects malformed or worker-foreign context', () => {
    expect(parseShellPanelContext(null)).toBeNull()
    expect(parseShellPanelContext({ type: 'file', path: '' })).toBeNull()
    expect(
      parseShellPanelContext({ type: 'change-diff', path: '/repo/a.ts' }),
    ).toBeNull()
    expect(parseShellPanelContext({ type: 'screenshot', path: '/x' })).toBeNull()
  })
  it('accepts columns only with a valid safe line number', () => {
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 2, column: 3 })).toEqual({ type: 'file', path: 'a.ts', line: 2, column: 3 })
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 1e30, column: 3 })).toEqual({ type: 'file', path: 'a.ts' })
    expect(parseShellPanelContext({ type: 'file', path: 'a.ts', line: 2, column: 0 })).toEqual({ type: 'file', path: 'a.ts', line: 2 })
  })
  it('opens the New worker dialog on request', () => {
    expect(parseShellPanelContext({ type: 'new-worker' })).toEqual({ type: 'new-worker' })
  })
  it('opens source control on a folder, and only with one', () => {
    expect(parseShellPanelContext({ type: 'source-control', cwd: '/repo' })).toEqual({ type: 'source-control', cwd: '/repo' })
    expect(parseShellPanelContext({ type: 'source-control', cwd: '' })).toBeNull()
    expect(parseShellPanelContext({ type: 'source-control' })).toBeNull()
  })
  it('opens a commit on a folder and a sha, and only with both', () => {
    expect(parseShellPanelContext({ type: 'commit', cwd: '/repo', sha: 'abc1234' })).toEqual({ type: 'commit', cwd: '/repo', sha: 'abc1234' })
    expect(parseShellPanelContext({ type: 'commit', cwd: '/repo', sha: '--oops' })).toBeNull()
    expect(parseShellPanelContext({ type: 'commit', cwd: '', sha: 'abc1234' })).toBeNull()
    expect(parseShellPanelContext({ type: 'commit', cwd: '/repo' })).toBeNull()
  })
})

describe('shownFileContext', () => {
  it('names the file by its absolute path, as a context that opens it', () => {
    const context = shownFileContext('/repo', 'src/a.ts')
    expect(context).toEqual({ type: 'file', path: '/repo/src/a.ts' })
    expect(parseShellPanelContext(context)).toEqual(context)
    expect(shownFileContext('/repo', '/elsewhere/b.ts')).toEqual({ type: 'file', path: '/elsewhere/b.ts' })
  })
})
