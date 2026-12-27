import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { canAskForSecrets, KEPT_KEYS_EVENT, SECRET_CARD_EVENT } from './card'
import {
  detectPastedSecret,
  detectPastedSecrets,
  pastedNameProblem,
  splitAssignment,
} from './detect'

/** Made up, in the shape of the real thing. */
const RANDOM = 'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'
const GITHUB = `ghp_${RANDOM}`
const NPM = `npm_${RANDOM}`

describe('detectPastedSecret', () => {
  // harness/ui/src/ask/secret.test.tsx has the same table: the two pages can't
  // import one another, so this is what keeps them alike.
  it.each([
    [GITHUB, 'GITHUB_TOKEN'],
    [NPM, 'NPM_TOKEN'],
    [`sk-or-v1-${'0123456789abcdef'.repeat(4)}`, 'OPENROUTER_API_KEY'],
    [`gsk_${RANDOM}${RANDOM.slice(0, 16)}`, 'GROQ_API_KEY'],
    [`export MY_KEY="${NPM}" # ci`, 'MY_KEY'],
    [`VITE_KEY=${NPM}`, null],
    [`see ${NPM}`, null],
    [`ghp_${'a'.repeat(36)}`, null],
    ['npm publish', null],
  ])('%s', (text, name) => {
    expect(detectPastedSecret(text)?.name ?? null).toBe(name)
  })
})

describe('detectPastedSecrets', () => {
  it('takes the keys out line by line and leaves the others as they are', () => {
    const paste = detectPastedSecrets(
      `use these\r\nnpm_token=${NPM}\r\n  indented\n${GITHUB}`,
    )
    expect(paste?.secrets).toEqual([
      { name: 'NPM_TOKEN', value: NPM, text: `npm_token=${NPM}` },
      { name: 'GITHUB_TOKEN', value: GITHUB, text: GITHUB },
    ])
    expect(paste?.text).toBe('use these\r\n  indented\n')
  })

  it('leaves nothing of a paste that is only keys, and is null without one', () => {
    expect(detectPastedSecrets(`${NPM}\n\n${GITHUB}\n`)?.text).toBe('')
    expect(detectPastedSecrets('one\ntwo')).toBeNull()
  })

  it('names a key by its kind when a card could not take its own name', () => {
    const long = 'A'.repeat(33)
    expect(detectPastedSecrets(`${long}=${NPM}`)?.secrets[0].name).toBe(
      'NPM_TOKEN',
    )
  })
})

it('says why a name does not work', () => {
  expect(pastedNameProblem('DEPLOY_KEY', ['NPM_TOKEN'])).toBeNull()
  expect(pastedNameProblem('NPM_TOKEN', ['NPM_TOKEN'])).toBe('taken')
  for (const name of ['', '1ST', 'A-B', 'A'.repeat(33)]) {
    expect(pastedNameProblem(name, [])).toBe('invalid')
  }
})

it('meets the card of the harness under the same names', () => {
  const card = readFileSync(
    new URL(
      '../../../../../harness/ui/src/ask/secret/kept-keys.ts',
      import.meta.url,
    ),
    'utf8',
  )
  for (const name of [SECRET_CARD_EVENT, KEPT_KEYS_EVENT]) {
    expect(card).toContain(`= '${name}'`)
  }
})

it('knows which chats can ask for a secret, and when that is not known yet', () => {
  const functions = [
    { id: 'harness::ask::secret' },
    { id: 'secrets::once::set' },
  ]
  const chat = { ownHarness: true, side: false, onlyReads: false, functions }
  expect(canAskForSecrets(chat)).toBe(true)
  for (const one of functions) {
    expect(canAskForSecrets({ ...chat, functions: [one] })).toBe(false)
  }
  expect(canAskForSecrets({ ...chat, functions: [] })).toBeNull()
  for (const not of [
    { ownHarness: false },
    { side: true },
    { onlyReads: true },
  ]) {
    expect(canAskForSecrets({ ...chat, functions: [], ...not })).toBe(false)
  }
})

it.each([
  ['DB_PASSWORD=hunter2', 'DB_PASSWORD', 'hunter2'],
  ['export db_password = hunter 2 ', 'db_password', 'hunter 2'],
  ['TOKEN="a # b" # prod', 'TOKEN', 'a # b'],
  ["TOKEN='a=b'", 'TOKEN', 'a=b'],
  ['TOKEN=a#b # prod', 'TOKEN', 'a#b'],
  ['password=hunter2', 'password', 'hunter2'],
  ['set apiKey=x', 'apiKey', 'x'],
  ['DB_PASSWORD=x;', 'DB_PASSWORD', 'x;'],
  ['TOKEN="a b";', 'TOKEN', 'a b'],
])('splits %s', (text, name, value) => {
  const comment = text.includes(' # prod')
  expect(splitAssignment(text)).toEqual({ name, value, comment })
})

it.each([
  'QUJD==',
  'hunter=2x',
  'two words=x',
  'TOKEN=',
  'TOKEN="open',
  String.raw`TOKEN="a\"b"`,
  'x',
])('leaves %s whole', (text) => {
  expect(splitAssignment(text)).toBeNull()
})
