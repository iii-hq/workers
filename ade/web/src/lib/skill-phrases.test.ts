import { describe, expect, it } from 'vitest'
import {
  findPhrases,
  heardAs,
  indexPhrases,
  type PhrasedSkill,
  usablePhrases,
} from './skill-phrases'

const skill = (id: string, phrases: string[], own = true): PhrasedSkill => ({
  id,
  phrases,
  own,
})

const usual = indexPhrases([
  skill('babysit-pr', ['babysit', 'keep an eye on']),
  skill('try-it', ['try', 'merge', 'watch']),
])
/** The words that light up in `text`. */
const lit = (text: string, index = usual, options = {}) =>
  findPhrases(text, index, options).map((m) => text.slice(m.start, m.end))

describe('which words are a phrase', () => {
  it('whatever the capitals, at any place of a sentence', () => {
    expect(lit('babysit this PR')).toEqual(['babysit'])
    expect(lit('Please BABYSIT it.')).toEqual(['BABYSIT'])
    for (const text of [
      'babysit.',
      '(babysit)',
      '(babysit.)',
      'babysit, then merge it later',
      'babysit: this one',
      'Well...babysit it',
      '**babysit** it',
      'babysit… please',
      'babysit — and stop',
    ]) {
      expect(lit(text)[0], text).toBe('babysit')
    }
  })

  it('in its other English forms, and no other word', () => {
    for (const word of [
      'babysits',
      'babysitting',
      'babysitted',
      'tries',
      'tried',
      'trying',
      'merges',
      'merged',
      'merging',
      'watches',
      'watching',
    ]) {
      expect(lit(`now ${word} it`), word).toEqual([word])
    }
    for (const word of [
      'babysat',
      'babysitter',
      "babysit's",
      'trial',
      'watchs',
      'submerged',
      'unbabysittable',
    ]) {
      expect(lit(`now ${word} it`), word).toEqual([])
    }
  })

  it('several words in their order, over one line break at most', () => {
    expect(lit('keep an eye on CI')).toEqual(['keep an eye on'])
    expect(lit('I am keeping an  eye\non CI')).toEqual(['keeping an  eye\non'])
    for (const text of [
      'keep your eye on CI',
      'keep an eye',
      'keep an eye\n\non',
      'keep an, eye on',
      'eye on keep an',
    ]) {
      expect(lit(text), text).toEqual([])
    }
  })

  // Prevents: a file or a branch in a message starts a skill.
  it('never a piece of a name, a path or an address', () => {
    for (const text of [
      'babysit-pr',
      'pr-babysit',
      'babysit.ts',
      'scripts/babysit',
      'babysit/now',
      'babysit_all',
      '@babysit',
      '#babysit',
      '$babysit',
      '/babysit',
      '/skill:babysit',
      'https://x.test/?q=babysit',
      'babysit@x.test',
      'C:\\babysit',
      'x::babysit',
    ]) {
      expect(lit(`look at ${text} now`), text).toEqual([])
    }
  })

  it('in any language', () => {
    const index = indexPhrases([
      skill('a', ['pass auf', 'überwache', 'следи за']),
      skill('b', ['見張って', '盯着']),
    ])
    expect(lit('Pass auf den Build auf', index)).toEqual(['Pass auf'])
    expect(lit('Uberwache CI, überwache alles', index)).toEqual([
      'Uberwache',
      'überwache',
    ])
    expect(lit('Следи за сборкой', index)).toEqual(['Следи за'])
    expect(lit('このPRを見張ってください', index)).toEqual(['見張って'])
    expect(lit('帮我盯着这个PR', index)).toEqual(['盯着'])
    expect(lit('このPRをbabysitして')).toEqual(['babysit'])
  })

  it('with the hyphen that the phrase itself has', () => {
    const index = indexPhrases([skill('f', ['follow-up'])])
    expect(lit('a follow-up and a follow up', index)).toEqual([
      'follow-up',
      'follow up',
    ])
    expect(lit('followup, follow-up-2', index)).toEqual([])
  })
})

describe('what is nobody’s instruction', () => {
  it('quotes and code', () => {
    for (const text of [
      'he said "babysit it" again',
      'er sagte „babysit“ dazu',
      'er sagte „babysit" dazu',
      'il a dit «babysit» hier',
      'er sagte »babysit« dazu',
      "the word 'babysit' is odd",
      'the word ‘babysit’ is odd',
      'run `babysit now` first',
      'run ``a ` babysit`` first',
      '> babysit this',
      '```\nbabysit\n```',
      '~~~sh\nbabysit\n~~~',
      '```\nbabysit still being typed',
      'an open "quote, babysit',
    ]) {
      expect(lit(text), text).toEqual([])
    }
  })

  it('and what stands beside them still counts', () => {
    for (const text of [
      "Don't stop, babysit it, don't wait",
      "'til it is green babysit it",
      '"done" babysit it',
      'a 5" screen, babysit it',
      '`x` babysit `y`',
      '```\ncode\n```\nbabysit',
      'an open "quote\nbabysit',
      '> quoted\nbabysit',
      "the dogs' owners babysit",
    ]) {
      expect(lit(text), text).toEqual(['babysit'])
    }
  })

  it('and what the composer leaves out: pasted, cited, a chip', () => {
    const text = 'babysit this and babysit that'
    const leaveOut = [{ start: 0, end: 12 }]
    expect(findPhrases(text, usual, { leaveOut })).toMatchObject([
      { start: 17, end: 24 },
    ])
    // Half pasted is not the person's word.
    expect(lit('babysit', usual, { leaveOut: [{ start: 3, end: 5 }] })).toEqual(
      [],
    )
  })
})

describe('dictated words', () => {
  const said = (text: string, heard = text, index = usual) =>
    lit(text, index, {
      dictated: [{ start: 0, end: text.length, heard: heardAs(heard) }],
    })

  // Prevents: a recogniser writes "baby sit", and the skill stays behind.
  it('count however they are parted', () => {
    for (const text of ['baby sit', 'Baby-sit', 'baby sitting', 'babysit']) {
      expect(said(`${text} this PR`), text).toEqual([text])
    }
    expect(said('keep an eye on it')).toEqual(['keep an eye on'])
    expect(said('baby. Sit down')).toEqual([])
    expect(said('a baby sitter')).toEqual([])
    // Typed, two words are two words.
    expect(lit('baby sit this PR')).toEqual([])
    expect(lit('a part', indexPhrases([skill('a', ['apart'])]))).toEqual([])
  })

  // Prevents: a phrase that begins with a single letter is only found as written.
  it('count when their first word is a single letter, or was parted', () => {
    const index = indexPhrases([skill('a', ['a part of'])])
    for (const text of ['apart of', 'ap art of', 'a part of']) {
      expect(said(`${text} it`, undefined, index), text).toEqual([text])
    }
  })

  // Prevents: the clean-up writes a phrase nobody said, and a skill starts.
  it('count only when they were heard', () => {
    expect(said('babysit this PR', 'baby sit this peer')).toEqual(['babysit'])
    expect(said('babysit this PR', 'maybe sit with this PR')).toEqual([])
    const index = indexPhrases([skill('b', ['見張って'])])
    expect(said('CIを見張ってね', 'CIを 見張 ってね', index)).toEqual([
      '見張って',
    ])
    expect(said('CIを見張ってね', 'CIを見てね', index)).toEqual([])
  })

  // Prevents: "ship its config" starts the skill of "ship it".
  it('have an ending only where a typed word may have it', () => {
    const index = indexPhrases([
      skill('a', ['ship it', 'fix it', 'check it']),
      skill('b', ['tidy branch']),
    ])
    for (const text of ['ship its config', 'fix its test', 'Check its log']) {
      expect(said(text, undefined, index), text).toEqual([])
    }
    // The clean-up made "it" of it.
    expect(said('ship it', 'ship its config', index)).toEqual([])
    expect(said('ship it', 'ship it', index)).toEqual(['ship it'])
    expect(said('ti dy branches', undefined, index)).toEqual(['ti dy branches'])
  })

  // Prevents: two halves of a sentence are read as one word.
  it('are not joined over a dash', () => {
    for (const text of ['the baby - sit with her', 'baby -sit', 'baby--sit']) {
      expect(said(text), text).toEqual([])
      expect(said('babysit', text), text).toEqual([])
    }
  })

  // Prevents: half a phrase typed and half dictated is lost, or taken unheard.
  it('make a phrase together with typed ones, when their part was heard', () => {
    const text = 'keep an eye on it'
    const heard = (words: string) =>
      lit(text, usual, {
        dictated: [{ start: 0, end: 8, heard: heardAs(words) }],
      })
    expect(heard('keep an aye on it')).toEqual(['keep an eye on'])
    expect(heard('kept in')).toEqual([])
  })

  // Prevents: one dictated sentence loosens the rule for the whole message.
  it('leave the typed ones beside them as they are', () => {
    const text = 'babysit it, baby sit that, baby sit this'
    const dictated = [{ start: 12, end: 25, heard: heardAs('baby sit that') }]
    expect(lit(text, usual, { dictated })).toEqual(['babysit', 'baby sit'])
  })

  // Prevents: spoken alike, one of two skills is taken without asking.
  it('ask when two skills have phrases that sound the same', () => {
    const index = indexPhrases([skill('a', ['apart']), skill('b', ['a part'])])
    const dictated = [{ start: 0, end: 6, heard: heardAs('a part') }]
    expect(findPhrases('a part', index, { dictated })).toEqual([
      { start: 0, end: 6, skills: ['b', 'a'], sure: false },
    ])
  })
})

describe('whose skill it is', () => {
  const find = (text: string, skills: PhrasedSkill[], options = {}) =>
    findPhrases(text, indexPhrases(skills), options).map(({ skills, sure }) => [
      skills,
      sure,
    ])

  // Prevents: a wrong guess between two skills.
  it('asks when two of the person’s have the phrase', () => {
    const two = [skill('a', ['watch']), skill('b', ['watching', 'watch'])]
    expect(find('watch it', two)).toEqual([[['a', 'b'], false]])
  })

  // Prevents: a skill from a cloned repository listens for "fix" and is in
  // every message, or stands in for one of the person's with a longer phrase.
  it('only offers what somebody else wrote, and never over the person’s', () => {
    const own = skill('mine', ['babysit'])
    expect(find('babysit it', [skill('kit', ['babysit'], false)])).toEqual([
      [['kit'], false],
    ])
    const greedy = skill('kit', ['please babysit this', 'this'], false)
    expect(find('please babysit this', [greedy, own])).toEqual([
      [['mine'], true],
      [['kit'], false],
    ])
  })

  it('takes the longest phrase of a place', () => {
    const both = [
      skill('long', ['keep an eye on']),
      skill('short', ['eye on', 'keep']),
    ]
    expect(find('keep an eye on it', both)).toEqual([[['long'], true]])
  })

  // Prevents: the other of two skills with the phrase starts by itself, because
  // the first is in the message or was taken back.
  it('stays unsure when one of several is in the message or taken back', () => {
    const two = [skill('a', ['ship it']), skill('b', ['ship it'])]
    const a = new Set(['a'])
    expect(find('ship it', two, { present: a })).toEqual([])
    expect(find('ship it', two, { takenBack: a })).toEqual([[['b'], false]])
    const both = new Set(['a', 'b'])
    expect(find('ship it', two, { takenBack: both })).toEqual([])
  })

  it('leaves out a skill the message already has', () => {
    const present = new Set(['babysit-pr'])
    expect(lit('babysit and merge', usual, { present })).toEqual(['merge'])
  })
})

it('takes only usable phrases from a list, whatever is in it', () => {
  expect(
    usablePhrases([
      'babysit',
      ' Babysit ',
      'keep  an eye',
      'ab',
      '見る',
      '…',
      '',
      7,
      null,
      { webhook: true },
      'x'.repeat(61),
      'a b c d e f g h i',
      'c++',
      '@me too',
      '/goal',
    ]),
  ).toEqual(['babysit', 'keep an eye', '見る'])
  expect(usablePhrases('babysit')).toEqual([])
  const many = Array.from({ length: 30 }, (_, i) => `phrase ${i}`)
  expect(usablePhrases(many)).toHaveLength(20)
  expect(lit('anything', indexPhrases([skill('x', [])]))).toEqual([])
})

// Typing must stay smooth in a long message with many skills.
it('reads 100,000 characters for 120 skills in a moment', () => {
  const skills = Array.from({ length: 120 }, (_, i) =>
    skill(
      `s${i}`,
      Array.from({ length: 20 }, (_, n) => `keep word${i} and ${n}`),
    ),
  )
  const index = indexPhrases([...skills, skill('b', ['babysit', '見張って'])])
  const texts = [
    'keep word7 near the "thing" and `code`, don’t stop. '.repeat(2_000),
    '"\'` '.repeat(25_000),
    '見張って'.repeat(2_000),
    '‘ ‚ '.repeat(25_000),
  ]
  const from = performance.now()
  for (const text of texts) findPhrases(`${text}\nbabysit`, index)
  expect(performance.now() - from).toBeLessThan(2_000)
})

// Prevents: typing behind a long dictation stutters. It took minutes without the
// remembered answers; the limit leaves room for a busy machine.
it('reads a long dictation for 120 skills in a moment', () => {
  const skills = Array.from({ length: 120 }, (_, i) =>
    skill(
      `s${i}`,
      Array.from({ length: 20 }, (_, n) => `keep word${i} and ${n}`),
    ),
  )
  const index = indexPhrases([...skills, skill('b', ['babysit'])])
  const other = 'keep the other word near this thing and go on '.repeat(1_000)
  const hits = 'baby sit this and babysit that '.repeat(1_000)
  const read = (text: string, heard: string) =>
    lit(text, index, {
      dictated: [{ start: 0, end: text.length, heard: heardAs(heard) }],
    })
  const from = performance.now()
  expect(read(other, other)).toEqual([])
  expect(read(hits, other + hits)).toHaveLength(2_000)
  expect(read(hits, other)).toEqual([])
  expect(performance.now() - from).toBeLessThan(10_000)
})
