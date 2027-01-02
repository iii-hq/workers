import { readFile } from 'node:fs/promises'

/** What the package's own sheet is scoped to, until a worker bundles it. */
const PLACEHOLDER = '[data-iii-ui="device-ui"]'

/**
 * esbuild plugin: the console wraps a worker's page in that worker's name, so
 * the shared sheet has to be scoped to the worker that bundles it.
 */
export function scopeDeviceSheet(worker) {
  return {
    name: 'scope-device-sheet',
    setup: (build) => {
      build.onLoad({ filter: /device-ui[\\/]src[\\/]styles\.css$/ }, async ({ path }) => ({
        contents: (await readFile(path, 'utf8')).replaceAll(PLACEHOLDER, `[data-iii-ui="${worker}"]`),
        loader: 'css',
      }))
    },
  }
}
