import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { Plugin } from 'vite'

const read = (path: string) =>
  readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')

/**
 * Third-party drawings are in the bundle, so their notice goes with it:
 * `NOTICE.txt`, `ade/NOTICE`, the Apache License it names and the drawing
 * package's own notice. The ADE worker embeds it with the rest of `dist/` and
 * serves it at `/NOTICE.txt`.
 */
export function notice(): Plugin {
  return {
    name: 'iii-notice',
    apply: 'build',
    generateBundle() {
      this.emitFile({
        type: 'asset',
        fileName: 'NOTICE.txt',
        source: ['../NOTICE', '../../LICENSE', '../../packages/draw/NOTICE']
          .map(read)
          .join('\n'),
      })
    },
  }
}
