// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

/** Wide and right-to-left marks end a word, as in `请用，$review`. */
const SCRIPT_PUNCTUATION = String.raw`(?=[\u3000-\u303f\uff00-\uffef\u060c\u061b\u061f\u06d4])[\p{P}\p{S}]`

/** A word that starts with the sign, up to the caret. */
function signAt(sign: string): RegExp {
  return new RegExp(
    String.raw`(?:^|(?<=\s|${SCRIPT_PUNCTUATION}))${sign}((?:(?!${SCRIPT_PUNCTUATION})\S)*)$`,
    'u',
  )
}

const SKILL_SIGN = signAt(String.raw`\p{Sc}`)
// `:` alone, or before a letter, digit, `_` or `-`: a smile is no skill.
const TEXT_SIGN = signAt(String.raw`:(?=[\p{L}\p{N}_-]|$)`)

// The lookahead stops a long run of separators from being tried at every length.
const NUMBER = String.raw`\p{Nd}[\p{Nd},._\u066b\u066c]*(?![\p{Nd},._\u066b\u066c])`
const AMOUNT = String.raw`${NUMBER}(?:[kK]|[mMbBtT]n?|[eE]\p{Nd}+)?`
/**
 * `$5` and `€9.99` are money, as are prices as prose writes them (`$5-10`,
 * `$1,000+`, `$20/month`, `$3/$15`) with the marks behind one. Half-typed forms
 * (`$5-`) count too, or the menu would flash.
 */
const MONEY = new RegExp(
  String.raw`^[.\u066b]?${AMOUNT}(?:[-\u2013]\p{Sc}?(?:${AMOUNT})?)?(?:\+[\p{L}\p{M}]*|%)?(?:\/\p{Sc}?(?:${NUMBER})?[\p{L}\p{M}]*)*[.,;:!?\p{Pe}*~"'«“‘‹”’»›…]*$`,
  'u',
)

export interface SkillSign {
  /** `$` names the skill, `:` puts its text into the message. */
  kind: 'skill' | 'skill-text'
  matchingString: string
  replaceableString: string
}

/** The skill half-typed at the end of `line`, behind `$` or `:`. */
export function findSkillSign(line: string): SkillSign | null {
  const text = TEXT_SIGN.exec(line)
  const match = text ?? SKILL_SIGN.exec(line)
  if (!match || (!text && MONEY.test(match[1]))) return null
  return {
    kind: text ? 'skill-text' : 'skill',
    matchingString: match[1],
    replaceableString: match[0],
  }
}
