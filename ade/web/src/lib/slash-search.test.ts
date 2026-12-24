import { describe, expect, it } from 'vitest'
import type { SlashCommand } from './slash-commands'
import { searchSlash } from './slash-search'

const list = (...rows: [command: string, description?: string][]) =>
  rows.map(
    ([command, description = '']): SlashCommand => ({ command, description }),
  )
const found = (query: string, entries: SlashCommand[]) =>
  searchSlash(query, entries).map((entry) => entry.command)

describe('searchSlash', () => {
  it('ranks the exact name, a start, a word inside, a part, then a description', () => {
    const entries = list(
      ['/notes', 'write a plan first'],
      ['/explanation'],
      ['/skill:team/plan-week'],
      ['/planning'],
      ['/plan'],
    )
    expect(found('plan', entries)).toEqual([
      '/plan',
      '/planning',
      '/skill:team/plan-week',
      '/explanation',
      '/notes',
    ])
  })

  it('finds a close spelling, after every real match', () => {
    const entries = list(['/review'], ['/rvw'])
    expect(found('rvw', entries)).toEqual(['/rvw', '/review'])
    expect(found('zzz', entries)).toEqual([])
  })

  it('takes a name typed without its accents, and puts the exact one first', () => {
    const entries = list(['/resume'], ['/résumé'])
    expect(found('résumé', entries)).toEqual(['/résumé', '/resume'])
    expect(found('resume', entries)).toEqual(['/resume', '/résumé'])
    // The same letters, written as a letter and a mark.
    expect(found('re\u0301sume\u0301', entries)[0]).toBe('/résumé')
  })

  it('lists only the skills behind skill:', () => {
    const entries = list(
      ['/skills'],
      ['/skill:long'],
      ['/skill:b'],
      ['/compact'],
    )
    // In the order of the list, not the shorter first.
    expect(found('skill:', entries)).toEqual(['/skill:long', '/skill:b'])
    expect(found('skill:b', entries)).toEqual(['/skill:b'])
    expect(found('ski', entries)).toEqual([
      '/skills',
      '/skill:long',
      '/skill:b',
    ])
  })

  it('keeps the order of the list for no word', () => {
    const entries = list(['/b'], ['/a'])
    expect(found(' ', entries)).toEqual(['/b', '/a'])
  })
})
