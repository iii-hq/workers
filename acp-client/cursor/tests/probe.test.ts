import { existsSync, readdirSync } from 'node:fs'
import { expect, test } from 'vitest'
import { FULL, Place } from './support.ts'

const PROBE = { iii: { probe: true } }
const REFUSED = {
  code: -32602,
  message: "This session only tells what Grok Build (Cursor) offers. It takes no messages and can't be opened again.",
}
const LIST = [{ id: 'auto', displayName: 'Auto', parameters: [{ id: 'effort', values: [{ value: 'low' }] }] }]

/** A process with a temporary folder of its own, signed in. */
async function started(script = '') {
  const place = new Place(
    `export const models = () => (${JSON.stringify(LIST)}); export const turn = () => {}; ${script}`,
  )
  const tmp = place.folder('tmp')
  const running = place.start({ TMPDIR: tmp })
  await running.signIn()
  return { place, tmp, running }
}

test('a probe lists what a chat lists, with none of the settings of Cursor', async () => {
  const { place, running } = await started()
  const probe = (await running.open({ _meta: PROBE })).result
  const chat = (await running.open()).result
  expect(probe.configOptions).toHaveLength(2)
  expect(probe.configOptions).toEqual(chat.configOptions)
  const [first, second] = place.calls('create').map(({ options }) => options)
  expect(first.local.settingSources).toEqual([])
  expect(second.local.settingSources).toEqual(['project', 'user', 'team', 'mdm', 'plugins'])
  const { store: _, settingSources: __, ...rest } = second.local
  expect(first).toMatchObject({ ...second, local: rest })
})

test.each(['the end of input', 'SIGTERM', 'a close that hangs'])('a probe leaves nothing behind: %s', async (how) => {
  const hangs = how === 'a close that hangs'
  const { place, tmp, running } = await started(hangs ? 'export const dispose = () => new Promise(() => {})' : '')
  await running.open({ _meta: PROBE })
  expect(existsSync(place.state)).toBe(false)
  expect(place.calls('create')[0]!.options.local.store.stateRoot.startsWith(tmp)).toBe(true)
  expect(readdirSync(tmp)).toHaveLength(1)
  if (how === 'SIGTERM') running.child.kill('SIGTERM')
  else running.child.stdin!.end()
  expect(await running.exit).toBe(0)
  expect(readdirSync(tmp)).toEqual([])
})

test('a probe takes no message', async () => {
  const { place, running } = await started()
  const { sessionId } = (await running.open({ _meta: PROBE })).result
  expect((await running.prompt(sessionId)).error).toEqual(REFUSED)
  expect(place.calls('send')).toEqual([])
})

test('a probe is not opened again, and no chat is opened as one', async () => {
  const { place, running } = await started()
  const { sessionId } = (await running.open({ _meta: PROBE })).result
  expect((await running.resume(sessionId, { _meta: FULL })).error).toEqual(REFUSED)
  expect((await running.resume(sessionId, { _meta: PROBE })).error).toEqual(REFUSED)
  expect((await running.resume('agent-7', { _meta: PROBE })).error).toEqual(REFUSED)
  // Once closed it is not among the chats either.
  await running.ask('session/close', { sessionId })
  expect((await running.resume(sessionId)).error.code).toBe(-32002)
  expect(place.calls('resume')).toHaveLength(1)
})

test('only a clear yes makes a probe, and it needs the key too', async () => {
  const { place, running } = await started()
  expect((await running.open({ _meta: { iii: { probe: 'true' } } })).error.message).toContain('runs on Full only')
  expect(place.calls('create')).toEqual([])
  const signedOut = place.start()
  await signedOut.ask('initialize', { protocolVersion: 1 })
  expect((await signedOut.open({ _meta: PROBE })).error.code).toBe(-32000)
})
