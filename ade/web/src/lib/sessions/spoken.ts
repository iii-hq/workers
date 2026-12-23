/** What the first turn of a fix answers with, by the worker that asks for it (`study_output` of iii-cloud). */
const STUDY = ['cause', 'cause_found', 'plan', 'risks']

/**
 * What an agent wrote, in words when it is an answer made for a program: the first turn of a fix only reads, and
 * answers with an object (`STUDY`). The person reads the cause when it was found; a guess, and an object that was cut
 * or is still being written, have no words (`''`). Any other object stays as it was written. The machine says the same
 * (`spoken` of `crates/activity`), by the same cases: `fixtures/spoken.json`.
 */
export function spoken(text: string): string {
  const said = text.trim().replace(/^```(?:json)?\s*(?=\{)|\s*```$/g, '')
  const key = /^\{\s*(?:$|"([^"]*)("?))/.exec(said)
  if (!key) return text
  const [, name = '', closed] = key
  if (!STUDY.some((k) => (closed ? k === name : k.startsWith(name)))) {
    return text
  }
  try {
    const { cause, cause_found } = JSON.parse(said)
    if (typeof cause !== 'string' || typeof cause_found !== 'boolean') {
      return text
    }
    return cause_found ? cause.trim().replace(/\s+/g, ' ') : ''
  } catch {
    return ''
  }
}
