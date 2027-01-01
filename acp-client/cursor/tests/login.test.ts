import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { FULL, KEY, Place, type Running } from './support.ts'

const LINKS = { protocolVersion: 1, clientCapabilities: { elicitation: { form: {}, url: {} } } }
const WAITS = 'export const login = () => new Promise(() => {})'
const GIVES = `
  export const login = async () => {
    console.log('noise before')
    setTimeout(() => console.log('noise after', ${JSON.stringify(KEY)}))
    return { apiKey: ${JSON.stringify(KEY)}, email: 'a@b.example', apiKeyExpiresAtMs: 1 }
  }`

/** Begins a sign-in, up to the link. */
async function begun(
  script: string,
): Promise<{ place: Place; running: Running; answer: Promise<Record<string, any>> }> {
  const place = new Place(script)
  const running = place.start()
  await running.ask('initialize', LINKS)
  const answer = running.ask('authenticate', { methodId: 'cursor' })
  await running.until(() => running.questions().length === 1)
  return { place, running, answer }
}
const accept = (running: Running, action = 'accept') =>
  running.send({ id: running.questions()[0]!.id, result: { action } })

test("a sign-in shows Cursor's link and gives the key back, once", async () => {
  const { place, running, answer } = await begun(GIVES)
  const [question] = running.questions()
  expect(question).toMatchObject({
    method: 'elicitation/create',
    params: { mode: 'url', url: 'https://cursor.example/login?one=time', elicitationId: expect.any(String) },
  })
  expect(question!.params.message).toContain('"iii" in your dashboard')
  accept(running)
  expect((await answer).result).toEqual({ _meta: { 'api-key': { apiKey: KEY } } })
  // The SDK keeps nothing, and opens no browser of its own.
  const options = { openBrowser: false, store: null, apiKeyName: 'iii' }
  expect(place.calls()).toEqual([{ call: 'login', options }])

  await running.until(() => running.stderr.includes('noise after'))
  expect(running.stderr).toBe('noise before\nnoise after [key]\n')
  expect(running.lines.filter((line) => line.includes(JSON.stringify(KEY).slice(1, -1)))).toHaveLength(1)
  const files = readdirSync(place.root, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile())
  for (const { parentPath, name } of files) {
    if (name !== 'script.mjs') expect(readFileSync(join(parentPath, name), 'utf8')).not.toContain('crsr_made_up')
  }
})

test('the process that signed in runs no agent', async () => {
  const { place, running, answer } = await begun(GIVES)
  accept(running)
  await answer
  expect((await running.open({ _meta: FULL })).error.code).toBe(-32000)
  const again = { methodId: 'api-key', _meta: { 'api-key': { apiKey: KEY } } }
  expect((await running.ask('authenticate', again)).error.message).toContain('already has a key')
  expect(place.calls('create')).toEqual([])
})

test('a sign-in Cursor refuses says why', async () => {
  const { running, answer } = await begun(
    "export const login = async ({ errors }) => { throw new errors.AuthenticationError('Login timed out') }",
  )
  accept(running)
  expect((await answer).error).toEqual({ code: -32000, message: 'Login timed out' })
})

test('an answer without a usable key is no sign-in', async () => {
  const { running, answer } = await begun("export const login = async () => ({ apiKey: '' })")
  accept(running)
  expect((await answer).error).toEqual({ code: -32603, message: 'Cursor gave no usable key.' })
})

test('a link that is not taken ends the sign-in', async () => {
  const { place, running, answer } = await begun(WAITS)
  accept(running, 'decline')
  expect((await answer).error.message).toBe("The link to Cursor's sign-in could not be shown.")
  expect(place.calls('login stopped')).toHaveLength(1)
})

test.each(['the end of input', 'SIGTERM'])('%s ends a sign-in that waits', async (how) => {
  const { place, running } = await begun(WAITS)
  accept(running)
  if (how === 'SIGTERM') running.child.kill('SIGTERM')
  else running.child.stdin!.end()
  expect(await running.exit).toBe(0)
  expect(place.calls('login stopped')).toHaveLength(1)
})

test('a client that cannot show a link gets no sign-in', async () => {
  const place = new Place(WAITS)
  const running = place.start()
  await running.ask('initialize', { protocolVersion: 1, clientCapabilities: { elicitation: { form: {} } } })
  expect((await running.ask('authenticate', { methodId: 'cursor' })).error.message).toContain("can't show one")
  expect(place.calls()).toEqual([])
})
