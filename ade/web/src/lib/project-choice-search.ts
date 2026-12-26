/**
 * How the project list is searched and ranked.
 *
 * Taken from T3 Code (apps/web/src/components/CommandPalette.logic.ts and
 * lib/utils.ts, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 */

export interface ChoiceItem {
  readonly id: string
  readonly searchTerms: readonly string[]
}

export interface ChoiceGroup<T extends ChoiceItem = ChoiceItem> {
  readonly value: string
  readonly label?: string
  readonly items: readonly T[]
}

function normalizeSearchText(value: string): string {
  return value
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .trim()
}

function rankSearchFieldMatch(
  field: string,
  normalizedQuery: string,
  queryTokens: readonly string[],
): number {
  const normalizedField = normalizeSearchText(field)
  if (
    normalizedField.length === 0 ||
    !queryTokens.every((token) => normalizedField.includes(token))
  ) {
    return Number.NEGATIVE_INFINITY
  }
  if (normalizedField === normalizedQuery) return 3
  if (normalizedField.startsWith(normalizedQuery)) return 2
  if (normalizedField.includes(normalizedQuery)) return 1
  return 0
}

function rankItemMatch(
  item: ChoiceItem,
  normalizedQuery: string,
  queryTokens: readonly string[],
): number {
  for (const [index, field] of item.searchTerms.entries()) {
    const fieldRank = rankSearchFieldMatch(field, normalizedQuery, queryTokens)
    if (fieldRank !== Number.NEGATIVE_INFINITY) {
      return 1_000 - index * 100 + fieldRank
    }
  }
  return 0
}

/** The groups with what matches every word, best first; empty groups go. */
export function searchChoiceGroups<T extends ChoiceItem>(
  groups: readonly ChoiceGroup<T>[],
  query: string,
): ChoiceGroup<T>[] {
  const normalizedQuery = normalizeSearchText(query)
  const queryTokens = normalizedQuery.split(' ')
  return groups.flatMap((group) => {
    const items = group.items
      .flatMap((item, index) => {
        const haystack = normalizeSearchText(item.searchTerms.join(' '))
        if (!queryTokens.every((token) => haystack.includes(token))) return []
        return [
          {
            item,
            index,
            rank: rankItemMatch(item, normalizedQuery, queryTokens),
          },
        ]
      })
      .sort((left, right) => right.rank - left.rank || left.index - right.index)
      .map((entry) => entry.item)
    return items.length === 0 ? [] : [{ ...group, items }]
  })
}
