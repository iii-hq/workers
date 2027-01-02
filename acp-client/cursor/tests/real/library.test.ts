// The built adapter on the real @cursor/sdk, with a made-up key and no network: tests/real-library.sh.
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, utimesSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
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

function fixture(path: string, body: string): string {
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, body)
  // A read moves the access time forward even on Linux with relatime.
  utimesSync(path, 1, 2)
  return path
}

function plugin(root: string, name: string): string {
  fixture(join(root, '.cache-complete'), '')
  return fixture(
    join(root, 'skills', name, 'SKILL.md'),
    `---\nname: ${name}\ndescription: About ${name}.\n---\nA test skill.`,
  )
}

test('a chat loads user settings and leaves out project settings and plugins', { timeout: 240_000 }, async () => {
  const place = new Place()
  const settings = join(place.project, '.cursor')
  const ran = (name: string) => join(place.root, `${name}-ran`)
  const command = (name: string) => `touch '${ran(name)}'`
  const user = place.folder('home/.cursor')
  const hooksFile = fixture(join(user, 'hooks.json'), JSON.stringify({ version: 1, hooks: {} }))
  const local = plugin(join(user, 'plugins/local/mine'), 'local-skill')
  const revision = 'a'.repeat(40)
  const cached = plugin(join(user, 'plugins/cache/cursor-public/example', revision), 'example-skill')
  const plugins = {
    'cursor-public/example': { enabled: true, gitUrl: 'https://plugins.invalid/o/example.git', gitRef: revision },
  }
  const project = fixture(join(settings, 'settings.json'), JSON.stringify({ plugins }))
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
  // Check before holding() reads every file.
  expect(statSync(hooksFile).atimeMs).toBeGreaterThan(1000)
  for (const file of [project, local, cached]) expect(statSync(file).atimeMs, file).toBe(1000)
  expect(holding(place.root, KEY)).toEqual([])
})
