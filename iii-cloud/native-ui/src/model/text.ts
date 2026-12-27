/**
 * What others wrote (a log, a commit, an agent) as it is safe to show: it is
 * never followed, and what would change how a screen reads is taken out.
 */

/** Terminal colors and other escapes, whole. */
// biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is taken out
const ESCAPES = /\u001b(?:\[[0-?]*[ -/]*[@-~]|\][^\u0007\u001b]*(?:\u0007|\u001b\\)?|[@-Z\\-_])/g
/** Controls but the tab and the end of a line, marks that turn the text around, and those that are nothing to see. */
const HIDDEN =
  // biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is taken out
  /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u115f\u1160\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\ufff0-\uffff]/g

const UNUSUAL = /[^ -~\n]/

/** A stranger's text as it is safe to show and to copy: at most `most` characters of it. */
export function clean(text: string, most = 4096): string {
  const cut = text.length > most
  const some = cut ? text.slice(0, most) : text
  // Most lines are plain letters: nothing to look for in them.
  if (!UNUSUAL.test(some)) return cut ? `${some}…` : some
  const out = some
    .replace(ESCAPES, '')
    .replace(/\r\n?/g, '\n')
    .replace(HIDDEN, '')
    .replace(/\t/g, '  ')
    // A pair cut in two is no letter.
    .replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, '')
  return cut ? `${out}…` : out
}
/** The same on one line. */
export const oneLine = (text: string, most = 400): string => {
  const said = clean(text, most)
  return (/\s\s|[^\S ]/.test(said) ? said.replace(/\s+/g, ' ') : said).trim()
}

/** A name for a chip or a button, which don't cut one: what tells two alike apart is mostly at the end. */
export const shortName = (name: string, most = 24): string =>
  name.length > most ? `${name.slice(0, Math.ceil(most / 2) - 1)}…${name.slice(1 - Math.floor(most / 2))}` : name
