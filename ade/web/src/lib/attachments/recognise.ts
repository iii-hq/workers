/**
 * Whether a file nobody knows by name or type is text.
 *
 * `main.tf`, `schema.prisma`, `Makefile`: no list of endings is ever complete,
 * and the browser gives most of them no type. The bytes say it.
 */

/** Bytes looked at: enough to meet a zero byte in any common binary format. */
const LOOKED_AT = 64 * 1024

/** Text is UTF-8 with no zero byte. A file that can't be read is not text. */
export async function isTextFile(file: Blob): Promise<boolean> {
  try {
    const bytes = new Uint8Array(await file.slice(0, LOOKED_AT).arrayBuffer())
    if (bytes.includes(0)) return false
    // `stream` forgives a character cut in half where the look ends.
    new TextDecoder('utf-8', { fatal: true }).decode(bytes, {
      stream: file.size > LOOKED_AT,
    })
    return true
  } catch {
    return false
  }
}
