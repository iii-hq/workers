import { describe, expect, it } from 'vitest'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { meaningQuestion, sentencesOf, skillMeant } from './skill-meaning'
import made from './skill-meaning.sentences.json'

const asked = (
  text: string,
  leaveOut = [] as { start: number; end: number }[],
) => sentencesOf(text, leaveOut).map(({ start, end }) => text.slice(start, end))

const skill = (id: string, over: Partial<SkillEntry> = {}): SkillEntry => ({
  id,
  title: id,
  description: `What ${id} does`,
  modified_at: '',
  disable_model_invocation: false,
  ...over,
})
const optionsOf = (sentence: string, skills: SkillEntry[], most?: number) =>
  Object.entries(
    meaningQuestion(sentence, skills, most)?.evaluations[0].questions.skill
      .criteria ?? {},
  )
const idsOf = (...args: Parameters<typeof optionsOf>) =>
  optionsOf(...args).map(([id]) => id)

describe('which sentences are asked about', () => {
  it('each one of four words and more, finished or not', () => {
    expect(
      asked('Fix it. Tell me when CI is done! And then merge the other one'),
    ).toEqual(['Tell me when CI is done!', 'And then merge the other one'])
    expect(asked('tell me when\nthe build of main is green')).toEqual([
      'the build of main is green',
    ])
    expect(asked('Look at main.ts and fix it.')).toHaveLength(1)
  })

  it('also in a script without spaces', () => {
    expect(asked('盯着这个请求直到合并。好')).toEqual([
      '盯着这个请求直到合并。',
    ])
  })

  // Prevents: an address alone, or a pasted page without a full stop, is sent.
  it('no address, and nothing endless', () => {
    expect(asked('https://example.com/a/b/c/d/e')).toEqual([])
    expect(asked('word '.repeat(200))).toEqual([])
  })

  // Prevents: words of somebody else leave the page inside the person's own.
  it('none with something in it that isn’t the person’s', () => {
    expect(asked('He said "tell me when CI is done" to me.')).toEqual([])
    expect(asked('please run `rm -rf dist` when done')).toEqual([])
    expect(asked('> tell me when CI is done')).toEqual([])
    expect(asked('tell me when \uFFFC is done today')).toEqual([])
    const text = 'Tell me when CI is done. Then merge it for me.'
    expect(asked(text, [{ start: 5, end: 7 }])).toEqual([
      'Then merge it for me.',
    ])
  })

  it('without the files that stand before it', () => {
    expect(asked('\uFFFC \uFFFC tell me when CI is done ')).toEqual([
      'tell me when CI is done',
    ])
  })
})

describe('what is asked', () => {
  it('the sentence alone, over the skills that are on, or none', () => {
    const question = meaningQuestion('tell me when CI is done', [
      skill('babysit-pr'),
      skill('mine-to-start', { disable_model_invocation: true }),
    ])
    const [{ state, questions }] = question?.evaluations ?? []
    expect(state).toEqual({ sentence: 'tell me when CI is done' })
    expect(questions.skill.type).toBe('choice')
    expect(Object.keys(questions.skill.criteria)).toEqual([
      'babysit-pr',
      'none of these',
    ])
    expect(meaningQuestion('tell me when CI is done', [])).toBeNull()
  })

  // Prevents: a judge that takes 16 options refuses every question of somebody
  // with 40 skills, or gets the manuals of workers in place of their own.
  it('at most as many as the judge takes, the likely ones first', () => {
    const skills = [
      skill('w/manual', {
        description: 'Tell when CI is done',
        source: { kind: 'worker', worker: 'w' },
      }),
      ...Array.from({ length: 40 }, (_, n) => skill(`other-${n}`)),
      skill('babysit-pr', { description: 'Waits for CI' }),
    ]
    const ids = idsOf('tell me when CI is done', skills, 16)
    expect(ids).toHaveLength(16)
    expect(ids[0]).toBe('babysit-pr')
    expect(ids).not.toContain('w/manual')
    expect(ids.at(-1)).toBe('none of these')
  })

  // Prevents: a long description pushes the others out, or half an emoji makes
  // the whole question invalid.
  it('with long descriptions cut, on one line', () => {
    const [[, about]] = optionsOf('tell me when CI is done', [
      skill('long', { description: `a\n\nb ${'🙂'.repeat(5000)}` }),
    ])
    expect(about).toMatch(/^long: a b 🙂/)
    expect([...about].length).toBeLessThan(260)
    expect(() => encodeURI(about)).not.toThrow()
    const many = Array.from({ length: 250 }, (_, n) =>
      skill(`s${n}`, { description: 'x'.repeat(5000) }),
    )
    const all = JSON.stringify(optionsOf('tell me when CI is done', many))
    expect(all.length).toBeLessThan(35_000)
  })
})

describe('what an answer means', () => {
  const answer = (choice: unknown, confidence: unknown) => ({
    status: 'ok',
    results: { sentence: { answers: { skill: { choice, confidence } } } },
  })
  it('a skill only when it is sure of it', () => {
    expect(skillMeant(answer('babysit-pr', 0.93))).toBe('babysit-pr')
    expect(skillMeant(answer('babysit-pr', 0.79))).toBeNull()
    expect(skillMeant(answer('none of these', 0.99))).toBeNull()
  })
  it('nothing when it is something else', () => {
    for (const other of [
      null,
      {},
      { results: {} },
      answer('babysit-pr', undefined),
      answer(7, 1),
    ]) {
      expect(skillMeant(other)).toBeNull()
    }
  })
})

// The sentences wait for a real judge; until then only their shape is held.
it('has 15 made-up sentences that mean a skill, and 15 that don’t', () => {
  const ids = made.skills.map(({ id }) => id)
  expect(new Set(ids).size).toBe(8)
  const meaning = made.sentences.filter(({ means }) => means !== null)
  expect(meaning).toHaveLength(15)
  expect(made.sentences).toHaveLength(30)
  expect(new Set(made.sentences.map(({ text }) => text)).size).toBe(30)
  expect(new Set(meaning.map(({ means }) => means))).toEqual(new Set(ids))
  for (const { text, means, near } of made.sentences) {
    expect(asked(text), text).toEqual([text])
    if (means !== null) expect(near, text).toBeUndefined()
    else if (near) expect(ids).toContain(near)
  }
})
