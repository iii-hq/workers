/** Writes dist/, which the tests read and git doesn't keep: what the worker embeds, of these sources. */
import { execFileSync } from 'node:child_process'
import { join } from 'node:path'

export default function setup() {
  execFileSync(process.execPath, ['build.mjs'], { cwd: join(import.meta.dirname, '..'), stdio: 'inherit' })
}
