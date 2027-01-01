import {
  joinsSkillBefore,
  joinsSkillBehind,
  SKILL_PREFIX,
} from '@/lib/slash-commands'
import type { RichDocMap } from './doc-runs'
import { COMPOSER_TOKEN_NODE } from './tokens'

/**
 * The document's Markdown as it is saved and sent. The box can show a word right
 * beside a skill's chip; written like that, `/skill:reviewplease` is another
 * skill. `at` says where an offset in the document's own Markdown is in `text`.
 */
export function withSkillSpaces({ value, runs }: RichDocMap): {
  text: string
  at: (offset: number) => number
} {
  const spaces = new Set<number>()
  for (const { nodeName, mdStart, mdLen, openLen, closeLen } of runs) {
    if (nodeName !== COMPOSER_TOKEN_NODE) continue
    if (!value.startsWith(SKILL_PREFIX, mdStart + openLen)) continue
    const end = mdStart + mdLen
    if (
      openLen === 0 &&
      joinsSkillBefore(
        value.slice(Math.max(0, mdStart - 8), mdStart),
        value.slice(end),
      )
    )
      spaces.add(mdStart)
    if (closeLen === 0 && joinsSkillBehind(value.slice(end, end + 2)))
      spaces.add(end)
  }
  const places = [...spaces].sort((a, b) => a - b)
  let text = ''
  let from = 0
  for (const place of places) {
    text += `${value.slice(from, place)} `
    from = place
  }
  return {
    text: text + value.slice(from),
    at: (offset) => offset + places.filter((place) => place < offset).length,
  }
}
