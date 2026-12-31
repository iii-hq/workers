import { expect, it } from 'vitest'
import type { Attachment } from '@/types/chat'
import { joinFiles, joinTexts } from './join-drafts'

it.each([
  ['nothing written here', 'one', 'one', 'one, two', 'one, two'],
  ['sent here, they wrote on', 'one ', '', 'one and two', 'and two'],
  ['sent here, they wrote in front', 'one', '', 'two and one', 'two and'],
  ['sent here, they rewrote it', 'one', '', 'two', 'two'],
  ['sent here within a word of theirs', 'one', '', 'ones', 'ones'],
  ['within one, and at the end', 'one', '', 'ones and one', 'ones and'],
  // Prevents: their words cut in the middle, where only the spaces differ.
  ['sent here, one space more there', 'a b', '', 'a  b and more', 'and more'],
  ['the same behind theirs', 'a b', '', 'More. a\nb', 'More.'],
  ['no space at all here', 'これを直して', '', 'これ を直して。次', '。次'],
  ['signs of two units', 'ok 👍', '', 'Na 👍 ok  👍', 'Na 👍'],
  ['no words there, only a file', 'one', 'one', '', 'one'],
  ['nothing written there', 'one', 'one!', 'one', 'one!'],
  ['the same words on both sides', '', 'plums', 'plums', 'plums'],
  ['theirs goes on from ours', '', 'one', 'one, two', 'one, two'],
  ['ours goes on from theirs', '', 'one, two', 'one', 'one, two'],
  ['both went on', 'one', 'one!', 'one, two', 'one, two!'],
  ['both began', '', 'pears', 'plums', 'plums\n\npears'],
  ['both rewrote it', 'one', 'three', 'two', 'two\n\nthree'],
])('joins two texts: %s', (_, before, here, there, joined) => {
  expect(joinTexts(before, here, there)).toBe(joined)
})

it('joins the files, those not stored yet as well', () => {
  const file = (id: string, stored = true): Attachment => ({
    id,
    name: id,
    size: 1,
    type: 'text/plain',
    ...(stored ? { attachmentId: id } : {}),
  })
  const joined = joinFiles(
    ['both', 'removed here', 'removed there'],
    [file('both'), file('removed there'), file('new here'), file('up', false)],
    [file('both'), file('removed here'), file('new there')],
  )
  expect(joined.map((a) => a.id)).toEqual([
    'both',
    'new there',
    'new here',
    'up',
  ])
})
