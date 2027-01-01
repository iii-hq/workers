/* The text of a PDF, for a browser that does not draw one here. The `pdf`
   worker reads it, or else the `document` worker, when one of them is there.
   They get the bytes this page has read and never a path: a call from the
   console carries no scope, so by path they would open any file. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { DOCUMENT_MAX_BYTES, isMissingFunction, toBase64 } from './document/read'

export type PdfText = { kind: 'text'; text: string; cut: boolean } | { kind: 'absent' | 'locked' | 'empty' | 'large' | 'failed' }

const TEXT_CHARS = 100_000
const TIMEOUT_MS = 120_000
const READERS = ['pdf::extract-text', 'document::to-markdown']

export async function readPdfText(host: Host, blob: Blob): Promise<PdfText> {
  if (blob.size > DOCUMENT_MAX_BYTES) return { kind: 'large' }
  try {
    const source = { bytes_base64: await toBase64(blob), max_chars: TEXT_CHARS }
    for (const id of READERS) {
      try {
        // Only the second one goes by a name, and only by its ending.
        const more = id === READERS[1] ? { file_name: 'file.pdf' } : {}
        const answer = await host.iii.call<{ body?: { text?: unknown; truncated?: unknown } }>(id, { ...source, ...more }, { timeoutMs: TIMEOUT_MS })
        const read = answer?.body?.text
        if (typeof read !== 'string') return { kind: 'failed' }
        // The second one marks headings as Markdown does, and this is shown as it is.
        const text = id === READERS[1] ? read.replace(/^#{1,6} /gm, '') : read
        return text.trim() === '' ? { kind: 'empty' } : { kind: 'text', text: text.slice(0, TEXT_CHARS), cut: answer.body?.truncated === true }
      } catch (error) {
        if (!isMissingFunction(error)) throw error
      }
    }
    return { kind: 'absent' }
  } catch (error) {
    return { kind: /encrypted/i.test(errorMessage(error)) ? 'locked' : 'failed' }
  }
}
