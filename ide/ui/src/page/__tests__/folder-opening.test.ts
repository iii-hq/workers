import { describe, expect, it } from 'vitest'
import { folderOpening } from '../folder-opening'

describe('folderOpening', () => {
  it('unfolds a folder of the workspace', () => {
    expect(folderOpening({ path: '/repo/src/hooks' }, '/repo', false)).toEqual({ open: 'tree', rel: 'src/hooks', showHidden: false })
  })

  it('shows hidden files for a dotfolder that would stay out of sight', () => {
    expect(folderOpening({ path: '/repo/.github/workflows' }, '/repo', false)).toMatchObject({ open: 'tree', showHidden: true })
    expect(folderOpening({ path: '/repo/.github' }, '/repo', true)).toMatchObject({ open: 'tree', showHidden: false })
  })

  it('browses a folder outside it, and the workspace itself', () => {
    expect(folderOpening({ path: '/other' }, '/repo', false)).toEqual({ open: 'root', path: '/other' })
    expect(folderOpening({ path: '/repo-2' }, '/repo', false)).toEqual({ open: 'root', path: '/repo-2' })
    expect(folderOpening({ path: '/repo' }, '/repo', false)).toEqual({ open: 'root', path: '/repo' })
  })

  it('opens a file only when the worker says it is one', () => {
    expect(folderOpening({ problem: 'not a directory', code: 'S212' }, '/repo', false)).toEqual({ open: 'file' })
    // Moving to the parent of a folder that is gone, or not to be read, is no answer.
    expect(folderOpening({ problem: '/repo/S212/a: not found', code: 'S211' }, '/repo', false)).toEqual({
      open: 'nothing',
      why: 'It is not there, or the IDE may not read it.',
    })
    for (const [problem, code] of [['Not a directory (os error 20)', 'S216'], ['timed out']]) {
      expect(folderOpening({ problem, code }, '/repo', false)).toEqual({ open: 'nothing', why: problem })
    }
  })
})
