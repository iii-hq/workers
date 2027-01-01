import { readFileSync } from 'node:fs'
import { isAbsolute, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { failed } from './errors.ts'
import type { Sdk, SqliteModule } from './sdk.ts'

/** The only version this adapter was tried with. */
export const SDK_VERSION = '1.7.0'
/** The folder that holds `node_modules` with the SDK. */
const SDK_FOLDER = 'III_CURSOR_SDK'
/** The folder the SDK keeps iii's chats in. */
const STATE_FOLDER = 'III_CURSOR_STATE'

function folderOf(variable: string): string {
  const folder = process.env[variable]
  // A relative one would be looked up in the project.
  if (!folder || !isAbsolute(folder)) throw failed(`${variable} must name a folder by its full path.`)
  return folder
}

export const stateFolder = () => folderOf(STATE_FOLDER)

interface Package {
  folder: string
  exports: unknown
}

/** The SDK's own folder, once it is there in the right version. */
export function findLibrary(): Package {
  const root = folderOf(SDK_FOLDER)
  const folder = join(root, 'node_modules', '@cursor', 'sdk')
  let manifest: { version?: unknown; exports?: unknown }
  try {
    manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'))
  } catch {
    throw failed(`The Cursor SDK is not in ${root}. Install Grok Build (Cursor) again.`)
  }
  if (manifest.version !== SDK_VERSION) {
    throw failed(
      `The Cursor SDK in ${root} is version ${manifest.version}, and iii needs ${SDK_VERSION}. Install Grok Build (Cursor) again.`,
    )
  }
  return { folder, exports: manifest.exports }
}

/** The file Node would import for `entry`, without Node's search through the parent folders. */
function entryOf(library: Package, entry: string): string {
  let target = (library.exports as Record<string, unknown> | undefined)?.[entry]
  while (typeof target === 'object' && target !== null) {
    const conditions: [string, unknown][] = Object.entries(target)
    target = conditions.find(([condition]) => ['node', 'import', 'default'].includes(condition))?.[1]
  }
  if (typeof target !== 'string') throw failed(`The Cursor SDK in ${library.folder} has no entry "${entry}".`)
  return pathToFileURL(join(library.folder, target)).href
}

export async function loadLibrary(): Promise<Sdk & SqliteModule> {
  const library = findLibrary()
  const [sdk, sqlite] = await Promise.all([
    import(entryOf(library, '.')) as Promise<Sdk>,
    import(entryOf(library, './sqlite')) as Promise<SqliteModule>,
  ])
  return { Agent: sdk.Agent, Cursor: sdk.Cursor, SqliteLocalAgentStore: sqlite.SqliteLocalAgentStore }
}
