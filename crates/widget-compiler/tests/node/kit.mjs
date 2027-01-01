// What the scripts here share: the packages of the SDK's own build, and the
// compiler, which is the worker's binary.
import { spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'

export const native = createRequire(new URL('../../native-ui/package.json', import.meta.url))
const build = createRequire(native.resolve('@iii-dev/native-ui/build'))
export const babel = createRequire(build.resolve('@babel/core'))
export { build }
export const { createTestHost } = await import(native.resolve('@iii-dev/native-ui/testing'))
export const repository = fileURLToPath(new URL('../../../', import.meta.url))

/** What the Rust test gives: the compiler, or for `screen.mjs` a script. */
const [, , binary] = process.argv

/** `{ code, warnings }`, or a throw with what the compiler says. */
export function compile(source, options = {}) {
  const input = JSON.stringify({ source, options })
  const { status, stdout, signal } = spawnSync(binary, ['__compile'], { input, encoding: 'utf8' })
  if (status !== 0) throw new Error(`the compiler ended with ${status ?? signal}`)
  const { Ok, Err } = JSON.parse(stdout)
  if (Err) throw new Error(JSON.stringify(Err))
  return Ok
}

/** Says what came of it to the Rust test, and ends. */
export function finish(wrong, said) {
  for (const line of wrong) console.log(line)
  console.log(said)
  process.exit(wrong.length ? 1 : 0)
}
