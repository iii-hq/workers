import { describe, expect, it } from 'vitest'
import type { Message } from '@/types/chat'
import { readMarks, writeMarks } from './attachments/marks'
import {
  asksIfSent,
  type DraftFacts,
  draftAfterBreak,
  isDraftSent,
  joinTexts,
} from './draft-after-break'

const words = (text: string, ...files: string[]) => ({ text, files })
const none = words('')
const beds = words('water the beds')
const step = (
  {
    attempts = [],
    ...facts
  }: Partial<DraftFacts> & Omit<DraftFacts, 'attempts'>,
  sent = false,
) => draftAfterBreak({ attempts, ...facts }, sent)

describe('only the session changed', () => {
  const facts = { here: beds, confirmed: beds }

  it('takes another device’s words, or its files', () => {
    expect(step({ ...facts, there: words('water the beds now') })).toBe('take')
    expect(step({ ...facts, there: words('water the beds', 'plan') })).toBe(
      'take',
    )
  })

  it('lets go of a draft that was sent', () => {
    expect(step({ ...facts, there: none }, true)).toBe('take')
  })

  it('keeps words that were only emptied over there, or where nobody knows', () => {
    expect(step({ ...facts, there: none })).toBe('keep')
  })
})

describe('only this tab changed', () => {
  it('saves what is here, also when that is nothing', () => {
    expect(step({ here: beds, confirmed: none, there: none })).toBe('save')
    expect(
      step({ here: beds, confirmed: words('water'), there: words('water') }),
    ).toBe('save')
    // Sent from here, and the save that empties the session's was lost.
    expect(
      step({ here: none, confirmed: beds, attempts: [none], there: beds }),
    ).toBe('save')
    // Shortened here: not two drafts.
    expect(step({ here: words('water'), confirmed: beds, there: beds })).toBe(
      'save',
    )
  })

  it('knows its own save again whose answer was lost', () => {
    const attempts = [words('water the')]
    expect(
      step({
        here: beds,
        confirmed: words('water'),
        attempts,
        there: words('water the'),
      }),
    ).toBe('save')
  })
})

describe('both changed', () => {
  it('joins them', () => {
    const facts = { here: beds, confirmed: none }
    expect(step({ ...facts, there: words('buy seeds') })).toBe('join')
    expect(step({ ...facts, there: words('', 'photo') })).toBe('join')
  })

  it('saves nothing that stayed after an earlier break', () => {
    for (const kept of ['copy', 'own'] as const) {
      const facts = { here: beds, confirmed: none, attempts: [], kept }
      const gone = { ...facts, there: none }
      expect(asksIfSent(gone)).toBe(true)
      expect(draftAfterBreak(gone, false)).toBe('keep')
      expect(draftAfterBreak(gone, true)).toBe('take')
      const newer = { ...facts, there: { text: 'cut the hedge', files: [] } }
      // A copy gives way in any case; own words only when they were sent.
      expect(asksIfSent(newer)).toBe(kept === 'own')
      expect(draftAfterBreak(newer, true)).toBe('take')
      expect(draftAfterBreak(newer, false)).toBe(
        kept === 'copy' ? 'take' : 'join',
      )
    }
  })

  it('lets go of what arrived after all, and was sent', () => {
    const facts = { here: beds, confirmed: none, attempts: [beds], there: none }
    expect(step(facts, true)).toBe('take')
    expect(step(facts, false)).toBe('save')
    expect(step(facts, undefined)).toBe('save')
  })

  it('lets go of what was sent, also where another draft is there', () => {
    const there = words('buy seeds')
    const facts = { here: beds, confirmed: none, attempts: [beds], there }
    expect(asksIfSent(facts)).toBe(true)
    expect(step(facts, true)).toBe('take')
    expect(step(facts, false)).toBe('join')
  })

  it('takes theirs over an empty composer', () => {
    expect(
      step({ here: none, confirmed: beds, there: words('buy seeds') }),
    ).toBe('take')
  })
})

it('has nothing to do where both hold the same', () => {
  expect(step({ here: beds, confirmed: none, there: beds })).toBe('done')
  expect(step({ here: none, confirmed: beds, there: none })).toBe('done')
})

describe('whether a draft was sent', () => {
  const said = (content: string, more: object = {}) =>
    ({ id: 'm', role: 'user', content, createdAt: 1, ...more }) as Message

  it('finds it whole, or written on', () => {
    expect(isDraftSent(beds, [said('water the beds')])).toBe(true)
    expect(isDraftSent(beds, [said('water the beds, please')])).toBe(true)
    expect(isDraftSent(beds, [said('water the bedsheets')])).toBe(false)
  })

  it('knows it again with a file in its words', () => {
    // As it is sent and read back: the file stands right behind a letter.
    const { prompt } = writeMarks('see this now', [
      { attachment_id: 'plan', offset: 8 } as Parameters<
        typeof writeMarks
      >[1][number],
    ])
    const plan = {
      id: 'a',
      attachmentId: 'plan',
      name: 'plan.png',
      type: 'image/png',
      size: 1,
    }
    const { text, attachments } = readMarks(prompt, [plan])
    expect(text).not.toBe('see this now')
    const sent = said(text, { attachments })
    expect(isDraftSent(words('see this now', 'plan'), [sent])).toBe(true)
    expect(isDraftSent(words('see this now!', 'plan'), [sent])).toBe(false)
    // Somebody else's file, and a space of the person's own.
    expect(isDraftSent(words('seethis now'), [sent])).toBe(false)
    expect(isDraftSent(words('see thisnow'), [sent])).toBe(false)
    const quoted = said(`> look\n\n${text}`, {
      attachments: [{ ...plan, offset: 17 }],
    })
    expect(isDraftSent(words('see this now', 'plan'), [quoted])).toBe(true)
  })

  it('knows it again with two files right behind a command', () => {
    const ids = ['plan', 'photo']
    const { prompt } = writeMarks(
      '/review these two',
      ids.map(
        (attachment_id) =>
          ({ attachment_id, offset: 7 }) as Parameters<
            typeof writeMarks
          >[1][number],
      ),
    )
    const { text, attachments } = readMarks(
      prompt,
      ids.map((id) => ({
        id,
        attachmentId: id,
        name: `${id}.png`,
        type: 'image/png',
        size: 1,
      })),
    )
    expect(text).toBe('/review   these two')
    const sent = said(text, { attachments })
    expect(isDraftSent(words('/review these two', ...ids), [sent])).toBe(true)
    // One of the spaces is somebody's own then.
    expect(isDraftSent(words('/review these two', 'plan'), [sent])).toBe(false)
  })

  it('does not take other words for it that differ in a space', () => {
    const draft = words('send now here')
    expect(isDraftSent(draft, [said('send nowhere')])).toBe(false)
    expect(isDraftSent(words('send nowhere'), [said('send now here')])).toBe(
      false,
    )
    expect(joinTexts('', 'send now here', 'send nowhere')).toBe(
      'send nowhere\n\nsend now here',
    )
  })

  it('wants its files, too', () => {
    const plan = { attachments: [{ id: 'a', attachmentId: 'plan' }] }
    expect(isDraftSent(words('', 'plan'), [said('look', plan)])).toBe(true)
    expect(isDraftSent(words('look', 'plan'), [said('look')])).toBe(false)
  })

  it('does not take a machine’s message for a person’s', () => {
    expect(isDraftSent(beds, [said('water the beds', { spawn: true })])).toBe(
      false,
    )
  })
})

it('joins two texts without saying anything twice', () => {
  expect(joinTexts('', 'mine', 'theirs')).toBe('theirs\n\nmine')
  expect(joinTexts('water', 'water now', 'please water')).toBe(
    'please water now',
  )
  expect(joinTexts('', 'water', 'water the beds')).toBe('water the beds')
})

it('ends no sentence of another device with words from here', () => {
  expect(joinTexts('Call Anna', 'Call Anna at 5', 'Email Bob')).toBe(
    'Email Bob\n\nCall Anna at 5',
  )
  expect(joinTexts('Call Anna', 'Call Anna at 5', 'Call Anna. Go home')).toBe(
    'Call Anna. Go home\n\nCall Anna at 5',
  )
  expect(joinTexts('s', 'send it', 'buy seeds')).toBe('buy seeds\n\nsend it')
})
