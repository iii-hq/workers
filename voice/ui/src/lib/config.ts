/**
 * The worker's configuration as the page reads and writes it: one
 * `configuration::get` / `configuration::set` round trip on the `voice`
 * entry, with typed accessors over the nested JSON so page controls and the
 * Settings form edit the same fields.
 */

import type { ExtensionIii, JsonValue } from '@iii-dev/console-ui'
import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'

export const NONE = '__none__'

export type JsonObject = { [key: string]: JsonValue }

/** Copy an object-shaped config value; arrays, scalars and missing values become an empty object. */
export function asObject(value: JsonValue | undefined | null): JsonObject {
  return value && typeof value === 'object' && !Array.isArray(value) ? { ...value } : {}
}

/** Follow object keys only; return undefined if any intermediate value is missing or not an object. */
export function getPath(value: JsonValue | undefined, path: readonly string[]): JsonValue | undefined {
  let cursor: JsonValue | undefined = value
  for (const key of path) {
    if (!cursor || typeof cursor !== 'object' || Array.isArray(cursor)) return undefined
    cursor = (cursor as JsonObject)[key]
  }
  return cursor
}

/** A copy of `value` with `path` set to `next` (`undefined` removes the key). */
export function setPath(
  value: JsonValue | undefined,
  path: readonly string[],
  next: JsonValue | undefined,
): JsonObject {
  const root = asObject(value)
  if (path.length === 0) return root
  let cursor = root
  for (const key of path.slice(0, -1)) {
    const child = asObject(cursor[key])
    cursor[key] = child
    cursor = child
  }
  const last = path[path.length - 1]
  if (next === undefined) delete cursor[last]
  else cursor[last] = next
  return root
}

/** Keep invalid lines visible for validation. An empty list clears the setting. */
export function folderLines(raw: string): string[] | undefined {
  const folders = raw.split('\n').map((line) => line.trim()).filter(Boolean)
  return folders.length ? folders : undefined
}

/** Blank opts out. Null signals an invalid worker name that must never be saved. */
export function dictionarySetting(raw: string): { worker: string } | undefined | null {
  const worker = raw.trim()
  if (!worker) return undefined
  if (worker.startsWith('iii-cli:') || worker.includes('::') || /[\s\p{Cc}]/u.test(worker)) return null
  return { worker }
}

/** Read a string setting without coercing numeric or boolean values from the configuration. */
export function stringAt(value: JsonValue | undefined, path: readonly string[], fallback = ''): string {
  const found = getPath(value, path)
  return typeof found === 'string' ? found : fallback
}

/** Read a boolean setting; anything that is not a boolean uses the caller's fallback. */
export function booleanAt(value: JsonValue | undefined, path: readonly string[], fallback: boolean): boolean {
  const found = getPath(value, path)
  return typeof found === 'boolean' ? found : fallback
}

/** Read a finite numeric setting; malformed and non-finite values use the caller's fallback. */
export function numberAt(value: JsonValue | undefined, path: readonly string[], fallback: number): number {
  const found = getPath(value, path)
  return typeof found === 'number' && Number.isFinite(found) ? found : fallback
}

/** Resolve the addressed Voice worker before reading its live configuration. */
export async function readConfig(iii: ExtensionIii): Promise<JsonObject> {
  const res = await iii.call<{ value?: JsonValue }>('configuration::get', {
    id: await resolveConfigurationId(iii, 'voice'),
  })
  return asObject(res?.value)
}

const pendingConfigWrites = new Map<string, Promise<JsonObject>>()

/** Serialize Voice page edits so each patch reads the result of the preceding write. `entry`: another worker's. */
export async function patchConfig(
  iii: ExtensionIii,
  patch: (current: JsonObject) => JsonObject,
  entry?: string,
): Promise<JsonObject> {
  const id = entry ?? (await resolveConfigurationId(iii, 'voice'))
  const applyPatch = async () => {
    const response = await iii.call<{ value?: JsonValue }>('configuration::get', { id, raw: true })
    const next = patch(asObject(response?.value))
    await iii.call('configuration::set', { id, value: next })
    return next
  }

  // Coordinate same-origin Voice tabs where Web Locks are available.
  const locks = globalThis.navigator?.locks
  if (locks) return locks.request(`iii:voice:configuration:${id}`, applyPatch)

  const previous = pendingConfigWrites.get(id)
  const write = previous ? previous.then(applyPatch, applyPatch) : applyPatch()
  pendingConfigWrites.set(id, write)
  try {
    return await write
  } finally {
    if (pendingConfigWrites.get(id) === write) pendingConfigWrites.delete(id)
  }
}

export const DEFAULTS = {
  sttBackend: 'local',
  model: 'zipformer-en-20m',
  finalModel: 'parakeet-tdt-0.6b-v2',
  numThreads: 2,
  silenceAfterSpeech: 0.8,
  silenceWithoutSpeech: 2.4,
  maxUtterance: 20,
  cleanupEnabled: true,
  cleanupTimeoutMs: 12000,
  chatControls: false,
  whisperCppCommand: '',
  whisperCppDevice: 'auto',
  whisperCppModel: 'whisper-large-v3-turbo',
  whisperCppLanguage: 'auto',
  whisperCppTimeoutSecs: 300,
  openaiBaseUrl: 'https://api.openai.com/v1',
  openaiSttModel: 'whisper-1',
  ttsBackend: 'host',
  piperCommand: 'piper',
  piperDevice: 'auto',
  piperModel: 'piper-pt-br-faber-medium',
  maxSpeakChars: 4000,
  openaiTtsModel: 'tts-1',
  openaiTtsVoice: 'alloy',
  routerFormat: 'mp3',
  modelsDir: 'data/voice/models',
  maxAudioBytes: 10 * 1024 * 1024,
  maxSessions: 8,
  sessionIdleSecs: 120,
  unloadAfterMinutes: 5,
} as const
