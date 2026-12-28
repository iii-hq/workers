import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  canAskForSecrets,
  isSecretCardDetail,
  KEPT_KEYS_EVENT,
  SECRET_CARD_EVENT,
} from './card'
import {
  detectPastedSecret,
  detectPastedSecrets,
  pastedNameProblem,
  splitAssignment,
} from './detect'

/** What the harness worker's card is tested against too. */
const AGREED: {
  events: { card: string; kept: string }
  taken: Record<string, unknown>[]
  refused: Record<string, unknown>[]
  keys: [string, string | null][]
} = JSON.parse(
  readFileSync(
    new URL(
      '../../../../../harness/ui/src/ask/secret/kept-keys.json',
      import.meta.url,
    ),
    'utf8',
  ),
)
/** Made up, in the shape of the real thing. */
const RANDOM = 'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'
const GITHUB = `ghp_${RANDOM}`
const NPM = `npm_${RANDOM}`

/** `{alnum:36}` and the like, made up. */
const MADE: Record<string, string> = {
  alnum: 'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd',
  letters: 'aBdEFgHjKmNpQrStUvWxYzAbCdGhJkLnPqRs',
  digits: '1234567890',
  hex: '0123456789abcdef',
}
const made = (text: string) =>
  text.replace(/\{(\w+):(\d+)\}/g, (_, kind, count) =>
    (MADE[kind] ?? '').repeat(16).slice(0, Number(count)),
  )

describe('detectPastedSecret', () => {
  it.each(AGREED.keys.map(([text, name]) => [made(text), name]))(
    '%s',
    (text, name) => {
      expect(detectPastedSecret(text ?? '')?.name ?? null).toBe(name)
    },
  )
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

it('meets the card of the harness as agreed', () => {
  expect(SECRET_CARD_EVENT).toBe(AGREED.events.card)
  expect(KEPT_KEYS_EVENT).toBe(AGREED.events.kept)
  const sent = (detail: Record<string, unknown>) =>
    detail.fill === 'function' ? { ...detail, fill: () => {} } : detail
  expect(AGREED.taken.map(sent).filter(isSecretCardDetail)).toHaveLength(
    AGREED.taken.length,
  )
  expect(AGREED.refused.map(sent).filter(isSecretCardDetail)).toEqual([])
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
