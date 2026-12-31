import { expect, it } from 'vitest'
import { keptReference, keptReferences } from './store'

it('finds a reference where it stands, and its name', () => {
  const [npm, db] = ['NPM_TOKEN', 'DB_PASSWORD'].map(keptReference)
  const text = `Publish with ${npm}, then ask ${db}.`
  const found = keptReferences(text)
  expect(found.map(({ name }) => name)).toEqual(['NPM_TOKEN', 'DB_PASSWORD'])
  expect(found.map(({ from, to }) => text.slice(from, to))).toEqual([npm, db])
})

it('takes a sentence only as a whole, with one name', () => {
  const whole = keptReference('NPM_TOKEN')
  for (const text of [
    '',
    'NPM_TOKEN',
    whole.slice(0, -1),
    whole.replace('field NPM_TOKEN', 'field DB_PASSWORD'),
    keptReference('npm_token'),
    keptReference('A'.repeat(33)),
    `x${whole}`,
  ]) {
    expect(keptReferences(text), text).toEqual([])
  }
})
