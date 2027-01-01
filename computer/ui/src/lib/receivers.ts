import type { ExtensionIii } from '@iii-dev/console-ui'

/**
 * Workers that take a SnapShot, such as one for bug reports. One says so in the
 * metadata of the function that takes it: `{ "snapshot_receiver": { "title":
 * "Bug reports" } }`. Which one gets a picture, if any, only the person says.
 */
export const RECEIVER_KEY = 'snapshot_receiver'
const LIST_FUNCTION_ID = 'engine::functions::list'
const TITLE_LENGTH = 40
/** Bytes of a call: in base64 they still fit a frame of the engine's socket. */
const PART = 512 * 1024

export interface Receiver {
  functionId: string
  namespace?: string
  title: string
  worker: string
}

export interface Picture {
  app: string
  title: string
  mime: string
  bytes: Uint8Array<ArrayBuffer>
  text: string | null
}

type Caller = Pick<ExtensionIii, 'call'>
const record = (value: unknown) =>
  typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : undefined
const words = (value: unknown) =>
  typeof value === 'string'
    ? value
        .replace(/[\p{Cc}\p{Cf}\s]+/gu, ' ')
        .trim()
        .slice(0, TITLE_LENGTH)
    : ''

/** Who takes one now, by title. None when iii can't say, or takes too long: the SnapShot is this page's for a minute. */
export async function findReceivers(iii: Caller): Promise<Receiver[]> {
  const listed = await iii
    .call(LIST_FUNCTION_ID, { include_internal: true }, { timeoutMs: 5_000 })
    .catch(() => undefined)
  const rows = record(listed)?.functions
  const found: Receiver[] = []
  for (const row of Array.isArray(rows) ? rows.map(record) : []) {
    const title = words(record(record(row?.metadata)?.[RECEIVER_KEY])?.title)
    if (!row || typeof row.function_id !== 'string' || !title) continue
    found.push({
      functionId: row.function_id,
      ...(typeof row.namespace === 'string' ? { namespace: row.namespace } : {}),
      title,
      worker: words(row.worker_name) || row.function_id,
    })
  }
  return found.sort((a, b) => a.title.localeCompare(b.title) || a.functionId.localeCompare(b.functionId))
}

function base64(bytes: Uint8Array): string {
  let text = ''
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(text)
}

/** Hand it over, in parts. The receiver has all of it when `offset` and the part reach `size`. */
export async function sendTo(iii: Caller, receiver: Receiver, id: string, picture: Picture): Promise<void> {
  const { bytes, app, title, mime, text } = picture
  for (let offset = 0; offset < bytes.length; offset += PART) {
    await iii.call(
      receiver.functionId,
      {
        id,
        app,
        title,
        mime,
        size: bytes.length,
        offset,
        data: base64(bytes.subarray(offset, offset + PART)),
        ...(text === null ? {} : { text }),
      },
      { timeoutMs: 30_000, ...(receiver.namespace ? { namespace: receiver.namespace } : {}) },
    )
  }
}
