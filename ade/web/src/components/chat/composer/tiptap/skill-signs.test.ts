import { expect, it } from 'vitest'
import { findSkillSign } from './skill-signs'

it.each([
  ['$', 'skill', ''],
  ['Use $review', 'skill', 'review'],
  ['Nimm €review', 'skill', 'review'],
  [':', 'skill-text', ''],
  ['Use :review', 'skill-text', 'review'],
  [':2fa', 'skill-text', '2fa'],
  ['请用，$review', 'skill', 'review'],
  ['请用，:review', 'skill-text', 'review'],
])('finds the skill in %j', (line, kind, query) => {
  expect(findSkillSign(line)).toMatchObject({ kind, matchingString: query })
})

// Prevents: a menu over a price, a time or a smile.
it.each([
  'budget $9.99',
  'only $5-',
  '予算 ￥１００',
  '[budget $50]',
  '**Total: $5**',
  'it costs "around $5k"',
  'es kostet „rund €50“',
  'about $40mn',
  '£20+VAT/month',
  'costs $3/$15',
  'costs $3/$',
  '£1,200/$1,500',
  'at 12:30',
  'https://example.com',
  'smile :)',
  'pause :...',
  'kanban::ticket',
  'a$b',
  '\uFFFC:review',
  'Use $review now',
])('leaves %j alone', (line) => {
  expect(findSkillSign(line)).toBeNull()
})

it('takes no time over one long word', () => {
  const start = performance.now()
  expect(findSkillSign(`$${'1,'.repeat(50_000)}x`)).not.toBeNull()
  expect(findSkillSign('$:'.repeat(50_000))).not.toBeNull()
  expect(performance.now() - start).toBeLessThan(1_000)
})
