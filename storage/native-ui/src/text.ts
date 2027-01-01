/** The bytes of a text as characters. The VM has neither atob nor TextDecoder, so the script counts bits. */

const LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
const VALUE = new Uint8Array(128)
for (let i = 0; i < 64; i++) VALUE[LETTERS.charCodeAt(i)] = i

function bytesOf(base64: string): Uint8Array {
  const end = base64.length - (base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0)
  const out = new Uint8Array(Math.floor((end * 3) / 4))
  let at = 0
  for (let i = 0; i < end; i += 4) {
    const n =
      (VALUE[base64.charCodeAt(i)] << 18) |
      (VALUE[base64.charCodeAt(i + 1)] << 12) |
      ((i + 2 < end ? VALUE[base64.charCodeAt(i + 2)] : 0) << 6) |
      (i + 3 < end ? VALUE[base64.charCodeAt(i + 3)] : 0)
    out[at++] = n >> 16
    out[at++] = n >> 8
    out[at++] = n
  }
  return out
}

/** UTF-8, a broken byte as U+FFFD. A letter cut by the end of `base64` is left out. */
export function textOf(base64: string): string {
  const b = bytesOf(base64)
  const out: string[] = []
  let run: number[] = []
  for (let i = b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf ? 3 : 0; i < b.length; ) {
    const c = b[i]
    const more = c < 0x80 ? 0 : c < 0xc2 || c > 0xf4 ? -1 : c < 0xe0 ? 1 : c < 0xf0 ? 2 : 3
    if (more > 0 && i + more >= b.length) break
    let n = more <= 0 ? c : c & (0x3f >> more)
    let good = more >= 0
    for (let k = 1; good && k <= more; k++) {
      if ((b[i + k] & 0xc0) !== 0x80) good = false
      n = (n << 6) | (b[i + k] & 0x3f)
    }
    if (!good) n = 0xfffd
    i += good ? more + 1 : 1
    if (n > 0xffff) run.push(0xd800 + ((n - 0x10000) >> 10), 0xdc00 + (n & 0x3ff))
    else run.push(n)
    if (run.length >= 4096) {
      out.push(String.fromCharCode(...run))
      run = []
    }
  }
  out.push(String.fromCharCode(...run))
  return out.join('')
}
