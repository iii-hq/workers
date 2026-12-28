/**
 * A command as text the person can judge: every character shows, and nothing
 * reads as something else.
 */

import type { SecretCommand } from '../../lib/secret-ask'

/** What draws nothing, takes room without a mark, or turns the text around. */
const UNSEEN = /[^\S ]|[\p{C}\p{Default_Ignorable_Code_Point}\u2800]/u
const PLAIN = /^[\w@%+=:,./-]+$/
const NAMED: Readonly<Record<string, string>> = { '\n': '\\n', '\r': '\\r', '\t': '\\t', '\\': '\\\\', "'": "\\'" }
/** So many marks may stand on one letter; more would draw over their surroundings. */
const MARKS_ON_A_LETTER = 2

function escaped(char: string): string {
  const named = NAMED[char]
  if (named !== undefined) return named
  const code = char.codePointAt(0) ?? 0
  return code > 0xffff ? `\\U${code.toString(16).padStart(8, '0')}` : `\\u${code.toString(16).padStart(4, '0')}`
}

/** The characters of a word, each with whether it has to be written out. */
function characters(word: string): { char: string; hidden: boolean }[] {
  let marks = 0
  return [...word].map((char) => {
    marks = /\p{M}/u.test(char) ? marks + 1 : 0
    return { char, hidden: marks > MARKS_ON_A_LETTER || UNSEEN.test(char) }
  })
}

/** One word as a shell would take it: in quotes unless it is plain, and as
 *  `$'…'` with each hidden character written out. */
export function quoted(word: string): string {
  if (PLAIN.test(word)) return word
  const all = characters(word)
  if (!all.some(({ hidden }) => hidden)) return `'${word.replaceAll("'", "'\\''")}'`
  return `$'${all.map(({ char, hidden }) => (hidden || char in NAMED ? escaped(char) : char)).join('')}'`
}

/** The command and each argument, quoted. */
export const commandWords = ({ command, args }: SecretCommand) => [command, ...args].map(quoted)

/** Longer than this, a command says how long it is. */
const LONG = 160

/** `412 characters, 3 line breaks` for a command that is long or has breaks. */
export function commandSize(command: SecretCommand): string | null {
  const breaks = [command.command, ...command.args].join('').split(/\r\n?|\n/).length - 1
  const { length } = [...commandWords(command).join(' ')]
  if (breaks === 0 && length <= LONG) return null
  return `${length} characters${breaks === 0 ? '' : `, ${breaks} line break${breaks === 1 ? '' : 's'}`}`
}

/** The words with a character outside ASCII that still shows as itself: it can
 *  look like a plain letter, a slash or a colon. */
export function unusualWords({ command, args, cwd }: SecretCommand): string[] {
  const unusual = [command, ...args, cwd]
    .flatMap((part) => part.split(/\s+/))
    .map(characters)
    .filter((word) => word.some(({ char, hidden }) => !hidden && char > '\u007f'))
  return [...new Set(unusual.map((word) => word.map(({ char, hidden }) => (hidden ? escaped(char) : char)).join('')))]
}
