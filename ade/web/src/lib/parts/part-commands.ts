import type { PageCommand } from '@/types/injectable-ui'
import { type PartKind, type PartOffer, standsIn } from './part-kind'

/** The looks of a part in the command palette: they work whatever is on
 *  screen. None while there is nothing to choose. */
export function partCommands(
  kind: PartKind,
  words: { id: string; label: string; detail: string; keywords: string[] },
  offers: readonly PartOffer[] = kind.view().offers,
): PageCommand[] {
  if (offers.length < 2) return []
  return offers.map(({ key, title, description, path }) => ({
    id: `${words.id}-${key}`,
    title: `${words.label}: ${title}`,
    detail: path ? `From ${path}` : (description ?? words.detail),
    keywords: words.keywords,
    // One that only stands in can be chosen: then it's the person's own.
    enabled: () => kind.view().wanted !== key || standsIn(kind.view()),
    run: () => kind.choose(key),
  }))
}
