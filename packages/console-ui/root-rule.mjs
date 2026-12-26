/**
 * A page's script that writes on the console's own root, `documentElement` or
 * `body`: its style, its classes or its theme are the console's and every
 * other page's. Reading them is fine. It fails a build, so it only reports
 * what is a write by its form.
 */

const DOT = '\\s*\\??\\.\\s*'
const ROOT = `document${DOT}(?:documentElement|body)`
const SETS = '\\s*(?:[-+*/|&?]{1,2})?=(?![=>])'

/** Dragging and dialogs hold these for a moment. */
const FOR_A_MOMENT = '(?:cursor|(?:webkit)?userSelect|user-select|-webkit-user-select|overflow[XY]?|overflow-[xy]|touchAction|touch-action|pointerEvents|pointer-events|overscrollBehavior|overscroll-behavior)'
const THEME = '(?:theme\\w*|contrast|chatWidth)'
const THEME_ATTRIBUTES = 'style|class|data-(?:theme|contrast|chat-width)[\\w-]*'

const writes = (root) =>
  new RegExp(
    [
      `\\b${root}${DOT}style${DOT}(?:setProperty|removeProperty)\\s*\\(\\s*(?!['"\`]${FOR_A_MOMENT}['"\`])`,
      `\\b${root}${DOT}style${DOT}(?!${FOR_A_MOMENT}\\b)\\w+${SETS}`,
      `\\b${root}${DOT}style\\s*\\[(?!\\s*['"\`]${FOR_A_MOMENT}['"\`])[^\\]\\n]*\\]${SETS}`,
      `\\bObject${DOT}assign\\s*\\(\\s*${root}${DOT}(?:style|dataset)\\b`,
      `\\b${root}${DOT}dataset${DOT}${THEME}${SETS}`,
      `\\b${root}${DOT}dataset\\s*\\[\\s*['"\`]${THEME}['"\`]\\s*\\]${SETS}`,
      `\\bdelete\\s+${root}${DOT}dataset${DOT}${THEME}\\b`,
      `\\b${root}${DOT}(?:set|remove|toggle)Attribute\\s*\\(\\s*['"\`](?:${THEME_ATTRIBUTES})['"\`]`,
      `\\b${root}${DOT}className${SETS}`,
      `\\b${root}${DOT}classList${DOT}(?:add|remove|toggle|replace)\\s*\\(`,
    ].join('|'),
    'g',
  )

const ALIAS = new RegExp(`\\b(?:const|let|var)\\s+([\\w$]+)\\s*=\\s*${ROOT}\\b(?!\\s*\\??\\.|[^\\S\\n]*\\[)`, 'g')

/** Names that stand for the root in the whole file: one that is also anything
 *  else somewhere, or what a function is handed, could be the page's own. */
function aliases(source) {
  const names = new Set([...source.matchAll(ALIAS)].map((match) => match[1]))
  return [...names].filter((name) => {
    const word = name.replaceAll('$', '\\$')
    const count = (text) => [...source.matchAll(new RegExp(text, 'g'))].length
    const made = count(`\\b(?:const|let|var)\\s+${word}\\b`)
    const root = count(`\\b(?:const|let|var)\\s+${word}\\s*=\\s*${ROOT}\\b(?!\\s*\\??\\.|[^\\S\\n]*\\[)`)
    const handed = count(`(?:[({,]|\\bfunction\\s)\\s*(?:\\{[^}]*\\b)?${word}\\s*(?::[^=;{]*)?(?:,[^()]*)?\\)\\s*(?::[^=;{]*)?(?:=>|\\{)|\\b${word}\\s*=>`)
    const given = count(`(?<![.\\w$])${word}\\s*=(?![=>])`) - root
    return made === root && handed === 0 && given <= 0
  })
}

/** `[index]` of each place that writes there. A page's `fixtures/` are a page of their own. */
export function rootWrites(source, file) {
  if (/^fixtures\//.test(file) || !/\bdocument\b/.test(source)) return []
  const roots = [ROOT, ...aliases(source).map((name) => `(?<![.\\w$])${name.replaceAll('$', '\\$')}`)]
  const found = roots.flatMap((root) => [...source.matchAll(writes(root))].map((match) => match.index))
  return [...new Set(found)].sort((a, b) => a - b)
}
