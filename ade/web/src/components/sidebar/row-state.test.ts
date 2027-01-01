import { describe, expect, it } from 'vitest'
import { rowPlace, rowState } from './row-state'

describe('rowState', () => {
  it('puts what a chat asks of the person before anything it is doing', () => {
    expect(
      rowState('functions', {}, { kind: 'approval', text: 'Run npm test?' }),
    ).toEqual({ tone: 'attention', glyph: 'hand', text: 'Run npm test?' })
  })

  it('shows the same spinner through the steps of a turn', () => {
    const quiet = { tone: 'quiet', glyph: 'spinner', text: null }
    expect(rowState('thinking', {})).toEqual(quiet)
    expect(rowState('functions', {})).toEqual(quiet)
    expect(rowState('preparing', {})).toEqual(quiet)
  })

  it('names the steps that hold', () => {
    expect(rowState('compacting', {}).text).toBe('Compacting context')
    expect(rowState('pending', {}).text).toBe('Waiting on function calls')
  })

  it('keeps amber for a person, red for a failure and green for news', () => {
    expect(rowState('question', {}).tone).toBe('attention')
    expect(rowState('error', { statusReason: 'overloaded' })).toEqual({
      tone: 'alert',
      glyph: 'alert',
      text: 'Error: overloaded',
    })
    expect(rowState('finished', {}).tone).toBe('ok')
    expect(rowState('observer', {}).tone).toBe('quiet')
    expect(rowState('stopped', {}).tone).toBe('quiet')
  })

  it('has nothing to say about a chat at rest', () => {
    expect(rowState('idle', {})).toEqual({
      tone: 'quiet',
      glyph: null,
      text: null,
    })
  })
})

describe('rowPlace', () => {
  const git = { folder: '/work/api', branch: 'feat/retry' }

  it('names the folder and the branch it was on', () => {
    expect(
      rowPlace({ workingDir: '/work/api/', sessionMetadata: { git } }),
    ).toEqual({ folder: 'api', branch: 'feat/retry' })
  })

  it('leaves out a branch read in another folder', () => {
    expect(
      rowPlace({ workingDir: '/work/web', sessionMetadata: { git } }),
    ).toEqual({ folder: 'web', branch: null })
  })

  it('has no place without a folder', () => {
    expect(rowPlace({ sessionMetadata: { git } })).toEqual({
      folder: null,
      branch: null,
    })
  })
})
