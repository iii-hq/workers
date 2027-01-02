import { describe, expect, it } from 'vitest'
import { canAskForSecrets } from './available'
import {
  detectPastedSecret,
  detectPastedSecrets,
  pastedNameProblem,
  splitAssignment,
} from './detect'

const shapes: [string, string | null][] = [
  ['sk-or-v1-{hex:64}', 'OPENROUTER_API_KEY'],
  ['sk-ant-api03-{alnum:93}AA', 'ANTHROPIC_API_KEY'],
  ['sk-ant-oat01-{alnum:95}', 'CLAUDE_CODE_OAUTH_TOKEN'],
  ['sk-proj-{alnum:74}T3BlbkFJ{alnum:74}', 'OPENAI_API_KEY'],
  ['sk-{alnum:20}T3BlbkFJ{alnum:20}', 'OPENAI_API_KEY'],
  ['ghp_{alnum:36}', 'GITHUB_TOKEN'],
  ['github_pat_{alnum:22}_{alnum:59}', 'GITHUB_TOKEN'],
  ['AIza{alnum:35}', 'GOOGLE_API_KEY'],
  ['gsk_{alnum:52}', 'GROQ_API_KEY'],
  ['xai-{alnum:80}', 'XAI_API_KEY'],
  ['hf_{letters:34}', 'HF_TOKEN'],
  ['pplx-{alnum:48}', 'PERPLEXITY_API_KEY'],
  ['r8_{alnum:37}', 'REPLICATE_API_TOKEN'],
  ['sk_live_{alnum:24}', 'STRIPE_SECRET_KEY'],
  ['npm_{alnum:36}', 'NPM_TOKEN'],
  ['lin_api_{alnum:40}', 'LINEAR_API_KEY'],
  ['SG.{alnum:22}.{alnum:43}', 'SENDGRID_API_KEY'],
  ['xoxb-{digits:12}-{digits:12}-{alnum:24}', 'SLACK_TOKEN'],
  ['export MY_KEY="npm_{alnum:36}" # ci', 'MY_KEY'],
  ['VITE_KEY=npm_{alnum:36}', null],
  ['see npm_{alnum:36}', null],
  ['ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', null],
  ['npm publish', null],
]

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
  it.each(shapes.map(([text, name]) => [made(text), name]))(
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

  it('leaves no copy of a caught key in the rest of the paste', () => {
    const paste = detectPastedSecrets(
      `Use ${NPM} to publish.\n${NPM}\nCI=${NPM}x ${NPM}`,
    )
    expect(paste?.secrets.map(({ name }) => name)).toEqual(['NPM_TOKEN'])
    expect(paste?.text).not.toContain(NPM)
    expect(paste?.text).toContain('Use NPM_TOKEN to publish.')
  })

  it('names a key by its kind when its own name is too long', () => {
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

it('knows which chats can ask for a secret, and when that is not known yet', () => {
  const functions = [{ id: 'secrets::form::ask' }]
  const chat = { ownHarness: true, side: false, onlyReads: false, functions }
  expect(canAskForSecrets(chat)).toBe(true)
  expect(
    canAskForSecrets({ ...chat, functions: [{ id: 'secrets::form::get' }] }),
  ).toBe(false)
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
