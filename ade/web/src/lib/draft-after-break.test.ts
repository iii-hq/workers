import { describe, expect, it } from 'vitest'
import { type DraftFacts, draftAfterBreak } from './draft-after-break'

const words = (text: string, ...files: string[]) => ({ text, files })
const none = words('')
const said = (id: string, text: string, ...files: string[]) => ({
  id,
  text,
  files,
})
const step = (facts: Partial<DraftFacts>) =>
  draftAfterBreak({
    here: words('water the beds'),
    there: none,
    unsaved: false,
    sent: [],
    hasMore: false,
    known: new Set(['old']),
    ...facts,
  })

describe('a draft that was saved', () => {
  it('goes when it was sent from another device', () => {
    const sent = [said('new', 'water the beds')]
    expect(step({ sent })).toBe('take')
    // Also as the first of two, and in a closed chat.
    expect(step({ sent: [...sent, said('newer', 'thanks')] })).toBe('take')
    expect(step({ sent, known: undefined })).toBe('take')
  })

  it('follows what another device made of it', () => {
    expect(step({ there: words('water the beds tomorrow') })).toBe('take')
  })

  it('stays when nobody sent it, or only an older message has its words', () => {
    expect(step({ sent: [said('new', 'something else')] })).toBe('leave')
    expect(step({ sent: [said('new', 'water the bedsheets')] })).toBe('leave')
    expect(
      step({
        here: words('continue'),
        sent: [said('old', 'please continue')],
      }),
    ).toBe('leave')
  })
})

describe('a draft whose save was lost', () => {
  const lost = (facts: Partial<DraftFacts>) => step({ unsaved: true, ...facts })

  it('is saved over nothing, or over its own beginning', () => {
    expect(lost({})).toBe('save')
    expect(lost({ there: words('water') })).toBe('save')
    expect(lost({ here: words('', 'plan') })).toBe('save')
  })

  it('is joined with words or files of another device', () => {
    expect(lost({ there: words('something else') })).toBe('join')
    expect(lost({ there: words('', 'photo') })).toBe('join')
  })

  it('goes when it was sent meanwhile, also where another was begun', () => {
    const sent = [said('new', 'water the beds')]
    expect(lost({ sent })).toBe('take')
    expect(lost({ sent, there: words('buy seeds') })).toBe('take')
  })

  it('is saved when it repeats what was sent before the break', () => {
    expect(
      lost({ here: words('continue'), sent: [said('old', 'continue')] }),
    ).toBe('save')
  })

  it('stays where it cannot be told whether it was sent', () => {
    const sent = [said('some', 'water the beds')]
    expect(lost({ sent, known: undefined })).toBe('leave')
    // It may stand further up.
    expect(lost({ hasMore: true })).toBe('leave')
    expect(lost({ hasMore: true, there: words('buy seeds') })).toBe('leave')
    // One from before the break is in view, so every later one is.
    expect(lost({ hasMore: true, sent: [said('old', 'thanks')] })).toBe('save')
  })
})

it('an emptied composer empties the session only of what was sent', () => {
  const emptied = { here: none, there: words('water the beds') }
  const sent = [said('mine', 'water the beds')]
  expect(step({ ...emptied, unsaved: true, sent })).toBe('save')
  expect(step({ ...emptied, unsaved: true })).toBe('take')
  expect(step(emptied)).toBe('take')
  expect(step({ here: none })).toBe('leave')
})
