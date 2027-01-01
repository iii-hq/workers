/**
 * Standard output belongs to ACP. Everything else this process prints goes to
 * standard error, and the key is taken out of both.
 */

const HIDDEN = '[key]'
let forms: string[] = []
/** Whether it is taken out of ACP's lines as well. */
let answersToo = true

/**
 * From now on `key` is in nothing this process prints, as it is or inside
 * JSON. `answers: false` leaves ACP's lines alone, for the process that signs
 * in: it says the key once, and runs no agent.
 */
export function hideKey(key: string, { answers }: { answers: boolean }): void {
  forms = [JSON.stringify(key).slice(1, -1), key]
  answersToo = answers
}

function withoutKey(text: string): string {
  return forms.reduce((text, form) => text.replaceAll(form, HIDDEN), text)
}

type Write = typeof process.stdout.write

/** Takes standard output away from everybody else and returns the way to write ACP's lines to it. */
export function claimOutput(): WritableStream<Uint8Array> {
  const out = process.stdout.write.bind(process.stdout)
  const err = process.stderr.write.bind(process.stderr)
  const toStderr = ((chunk: string | Uint8Array, encoding?: unknown, done?: unknown) => {
    const text = typeof chunk === 'string' ? chunk : Buffer.from(chunk).toString()
    const callback = typeof encoding === 'function' ? encoding : done
    return err(withoutKey(text), callback as () => void)
  }) as Write
  process.stdout.write = toStderr
  process.stderr.write = toStderr
  // The reader went away: the end of standard input ends the process.
  process.stdout.on('error', () => {})
  process.stderr.on('error', () => {})
  const decoder = new TextDecoder()
  return new WritableStream({
    write: (line) =>
      new Promise((resolve, reject) => {
        const text = decoder.decode(line)
        out(answersToo ? withoutKey(text) : text, (error) => (error ? reject(error) : resolve()))
      }),
  })
}
