/** Builds what is published and the pages in work once per run (with the SDK's size check and smoke run) for every test file. */
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { buildNativeUi } from '@iii-dev/native-ui/build'
import type { TestProject } from 'vitest/node'

declare module 'vitest' {
  export interface ProvidedContext {
    bundle: string
    bundleBytes: number
    screens: string
    screensBytes: number
  }
}

export default async function setup(project: TestProject) {
  const dir = mkdtempSync(join(tmpdir(), 'storage-native-ui-'))
  try {
    const build = async (entry: string) => {
      const outfile = join(dir, `${entry}.js`)
      const { bytes } = await buildNativeUi({
        entry: join(import.meta.dirname, `../src/${entry}.tsx`),
        outfile,
        ns: 'storage',
        // As build.mjs has them.
        dropUnusedTypes: entry === 'screens',
        log: { info() {}, warn() {}, error() {} } as unknown as Console,
      })
      return { source: readFileSync(outfile, 'utf8'), bytes }
    }
    const app = await build('app')
    project.provide('bundle', app.source)
    project.provide('bundleBytes', app.bytes)
    const screens = await build('screens')
    project.provide('screens', screens.source)
    project.provide('screensBytes', screens.bytes)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}
