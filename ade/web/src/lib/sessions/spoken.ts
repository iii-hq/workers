/** What the first turn of a fix answers with, by the worker that asks for it (`study_output` of iii-cloud). */
const STUDY = ['cause', 'cause_found', 'plan', 'risks']

/**
 * What an agent wrote, in words when it is an answer made for a program: the first turn of a fix only reads, and
 * answers with an object (`STUDY`). The person reads the cause when it was found; a guess, and an object that was cut
 * or is still being written, have no words (`''`). Any other object stays as it was written, and in a text the label
 * `cause_found: true` is said in words, wherever it is: the worker has it as an argument, and it is for nobody else.
 * The machine says the same (`spoken` of `crates/activity`), by the same cases: `fixtures/spoken.json`.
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

/** The field alone between parentheses, with its value (`1`) or without. */
const ALONE =
  / *[([] *[*_`]*cause_found[*_`]*(?: *[:=] *[*_`]*(true|false))?[*_` ]*[)\]]/gu

/** The field with its value (`4`) inside a sentence, and the marks before it, after its name, before its value and after. */
const INSIDE =
  /(?<![\p{L}\p{N}*_`])([*_`]*)cause_found([*_`]*) *[:=] *([*_`][*_` ]*)?(true|false)(?![\p{L}\p{N}])([*_`]*)/gu

/** The line with each `cause_found: true` in it in words. The name without a value stays: it is of a text about it. */
function inside(line: string): string {
  const closes = (mark: string, by: string) =>
    mark !== '' && by.startsWith([...mark].reverse().join(''))
  return line
    .replace(ALONE, (_, found) => (found === 'false' ? ' (a guess)' : ''))
    .replace(INSIDE, (_, lead, first, marks = '', found, end) => {
      // The marks around the field go, and one that closes something begun before it stays.
      const named = lead === '' || closes(lead, first)
      const after = !named && closes(lead, marks)
      const own = named || after
      const second = marks.slice(after ? lead.length : 0).trim()
      const opened = own ? second : lead
      const last = closes(opened, end) ? opened.length : 0
      const kept = own || last > 0 ? '' : lead
      const said = found === 'true' ? 'cause: found' : 'cause: a guess'
      return kept + said + end.slice(last)
    })
}

/**
 * `text` with the field `cause_found` said in words, outside its blocks of code: "Cause" in a line that begins with
 * it, as the agent that lists it means, and its value inside a sentence.
 */
function labelled(text: string): string {
  if (!text.includes('cause_found')) return text
  let inCode = false
  const lines = text.split('\n').flatMap((line) => {
    if (line.trimStart().startsWith('```')) inCode = !inCode
    if (inCode) return [line]
    const [, bullet, bold = '', found, rest] = FOUND.exec(line) ?? []
    if (!found) return [inside(line)]
    const said = inside(rest.trimEnd())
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
