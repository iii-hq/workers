import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { Plugin } from 'vite'

const read = (path: string) =>
  readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')

/**
 * Third-party drawings and code are in the bundle, so their notice goes with it:
 * `NOTICE.txt`, `ade/NOTICE` and the Apache License it names, then the
 * shared terminal's engine and font. The ADE worker
 * embeds it with the rest of `dist/` and serves it at `/NOTICE.txt`.
 */
export function notice(): Plugin {
  return {
    name: 'iii-notice',
    apply: 'build',
    generateBundle() {
      this.emitFile({
        type: 'asset',
        fileName: 'NOTICE.txt',
        source: [
          '../NOTICE',
          '../../LICENSE',
          './src/components/ui/terminal/NOTICE',
          './src/components/ui/terminal/vendor/SymbolsNerdFont-LICENSE',
        ]
          .map(read)
          .join('\n'),
      })
    },
  }
}
