/** What the first turn of a fix answers with, by the worker that asks for it (`study_output` of iii-cloud). */
const STUDY = ['cause', 'cause_found', 'plan', 'risks']

/**
 * What an agent wrote, in words when it is an answer made for a program: the first turn of a fix only reads, and
 * answers with an object (`STUDY`). The person reads the cause when it was found; a guess, and an object that was cut
 * or is still being written, have no words (`''`). Any other object stays as it was written, and in a text the label
 * `cause_found: true` is said in words. The machine says the same
 * (`spoken` of `crates/activity`), by the same cases: `fixtures/spoken.json`.
 */
export function spoken(text: string): string {
  const said = text.trim().replace(/^```(?:json)?\s*(?=\{)|\s*```$/g, '')
  const key = /^\{\s*(?:$|"([^"]*)("?))/.exec(said)
  if (!key) return labelled(text)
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

/** A line that begins with the field, after its bullet (`1`) and with its bold (`2`). */
const FOUND =
  /^((?:[^\p{L}*_`]|\* )*)(\*\*)?[*_`]*cause_found[*_` ]*:[*_` ]*(true|false)(?![\p{L}\p{N}])[*_`]*[.,;: \-–—]*(.*)$/u

/** `text` with each line that begins with the field `cause_found` saying "Cause", as the agent that lists it means. */
function labelled(text: string): string {
  if (!text.includes('cause_found')) return text
  const lines = text.split('\n').flatMap((line) => {
    const [, bullet, bold = '', found, rest] = FOUND.exec(line) ?? []
    if (!found) return [line]
    const said = rest.trimEnd()
    if (found === 'true') {
      return said ? [`${bullet}${bold}Cause:${bold} ${said}`] : []
    }
    return [
      said
        ? `${bullet}${bold}Cause (a guess):${bold} ${said}`
        : `${bullet}${bold}Cause:${bold} a guess`,
    ]
  })
  return lines.join('\n')
}
