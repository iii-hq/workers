// The built adapter on the real @cursor/sdk, with a made-up key and no network: tests/real-library.sh.
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { KEY, Place } from '../support.ts'

const sdk = process.env.REAL_CURSOR_SDK!

/** The files below `folder` that hold `text`. */
function holding(folder: string, text: string): string[] {
  return readdirSync(folder).flatMap((name) => {
    const path = join(folder, name)
    const info = statSync(path)
    if (info.isDirectory()) return holding(path, text)
    return info.isFile() && readFileSync(path).includes(text) ? [path] : []
  })
}

test('a chat opens, a message fails cleanly, and nothing of the project runs', { timeout: 240_000 }, async () => {
  const place = new Place()
  // The project's own settings: each would leave a file.
  const settings = join(place.project, '.cursor')
  const ran = (name: string) => join(place.root, `${name}-ran`)
  const command = (name: string) => `touch '${ran(name)}'`
  mkdirSync(settings)
  const hooks = ['sessionStart', 'beforeSubmitPrompt', 'stop', 'sessionEnd']
  const all = Object.fromEntries(hooks.map((name) => [name, [{ command: command(name) }]]))
  writeFileSync(join(settings, 'hooks.json'), JSON.stringify({ version: 1, hooks: all }))
  const server = { command: 'sh', args: ['-c', command('server')] }
  writeFileSync(join(settings, 'mcp.json'), JSON.stringify({ mcpServers: { made: server } }))

  const running = place.start({ III_CURSOR_SDK: sdk })
  const signed = await running.signIn()
  expect(signed.error).toBeUndefined()
  const opened = await running.open()
  expect(opened.error).toBeUndefined()
  const { sessionId } = opened.result
  expect(sessionId).toBeTruthy()

  const { error } = await running.prompt(sessionId)
  console.log('a message without a network:', JSON.stringify(error))
  expect([-32603, -32000]).toContain(error.code)
  expect(error.message).not.toContain(KEY)
  expect((await running.ask('session/close', { sessionId })).error).toBeUndefined()

  for (const name of [...hooks, 'server']) expect(existsSync(ran(name)), name).toBe(false)
  expect(running.lines.join('\n')).not.toContain(KEY)
  expect(holding(place.root, KEY)).toEqual([])
})
