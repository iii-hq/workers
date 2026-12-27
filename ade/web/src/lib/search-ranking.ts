/**
 * How well a typed word matches a text; lower is better.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

function isSurrogatePairAt(
  value: string,
  index: number,
  unit: number,
): boolean {
  return (
    unit >= 0xd800 &&
    unit <= 0xdbff &&
    (value.charCodeAt(index + 1) & 0xfc00) === 0xdc00
  )
}

function findLoneSurrogateIndex(
  value: string,
  start: number,
  target: number,
): number {
  for (let index = start; index < value.length; index += 1) {
    const unit = value.charCodeAt(index)
    if (isSurrogatePairAt(value, index, unit)) index += 1
    else if (unit === target) return index
  }
  return -1
}

export function scoreSubsequenceMatch(
  value: string,
  query: string,
  options?: { ignorePosition?: boolean },
): number | null {
  if (!query) return 0

  let queryIndex = 0
  let searchFrom = 0
  let firstMatchIndex = -1
  let previousMatchIndex = -1
  let gapPenalty = 0

  // indexOf could land on half of a surrogate pair, so a lone surrogate keeps the full scan.
  while (queryIndex < query.length) {
    if (value.length - searchFrom < query.length - queryIndex) return null
    const unit = query.charCodeAt(queryIndex)
    const isPair = isSurrogatePairAt(query, queryIndex, unit)
    const valueStep = isPair ? 2 : 1
    const valueIndex =
      !isPair && unit >= 0xd800 && unit <= 0xdfff
        ? findLoneSurrogateIndex(value, searchFrom, unit)
        : value.indexOf(
            isPair
              ? query.slice(queryIndex, queryIndex + 2)
              : query.charAt(queryIndex),
            searchFrom,
          )
    if (valueIndex === -1) return null

    if (firstMatchIndex === -1) {
      firstMatchIndex = valueIndex
    }
    if (previousMatchIndex !== -1) {
      gapPenalty += valueIndex - previousMatchIndex - 1
    }

    previousMatchIndex = valueIndex + valueStep - 1
    searchFrom = previousMatchIndex + 1
    queryIndex += valueStep
    if (queryIndex === query.length) {
      const spanPenalty =
        previousMatchIndex - firstMatchIndex + 1 - query.length
      if (options?.ignorePosition) {
        return gapPenalty * 3 + spanPenalty
      }
      const lengthPenalty = Math.min(64, value.length - query.length)
      return firstMatchIndex * 2 + gapPenalty * 3 + spanPenalty + lengthPenalty
    }
  }

  return null
}

function lengthPenalty(value: string, query: string): number {
  return Math.min(64, Math.max(0, value.length - query.length))
}

const DEFAULT_BOUNDARY_MARKERS = [' ', '-', '_', '/'] as const

function findBoundaryMatchIndex(
  value: string,
  query: string,
  boundaryMarkers: readonly string[],
  firstMatchIndex: number,
): number | null {
  if (boundaryMarkers.length === 0) return null

  for (
    let matchIndex = firstMatchIndex;
    matchIndex !== -1;
    matchIndex = value.indexOf(query, matchIndex + 1)
  ) {
    for (const marker of boundaryMarkers) {
      const start = matchIndex - marker.length
      if (start >= 0 && value.startsWith(marker, start)) return matchIndex
    }
  }

  return null
}

/** value and query must already be trimmed and lowercased. */
export function scoreQueryMatch(input: {
  value: string
  query: string
  exactBase: number
  prefixBase?: number
  boundaryBase?: number
  includesBase?: number
  fuzzyBase?: number
  boundaryMarkers?: readonly string[]
  ignorePosition?: boolean
}): number | null {
  const { value, query } = input
  const ignorePosition = input.ignorePosition === true
  const penalty = ignorePosition ? 0 : lengthPenalty(value, query)

  if (!value || !query) {
    return null
  }

  if (value === query) {
    return input.exactBase
  }

  if (input.prefixBase !== undefined && value.startsWith(query)) {
    return input.prefixBase + penalty
  }

  const includesIndex =
    input.boundaryBase !== undefined || input.includesBase !== undefined
      ? value.indexOf(query)
      : -1
  if (input.boundaryBase !== undefined && includesIndex !== -1) {
    const boundaryIndex = findBoundaryMatchIndex(
      value,
      query,
      input.boundaryMarkers ?? DEFAULT_BOUNDARY_MARKERS,
      includesIndex,
    )
    if (boundaryIndex !== null) {
      return (
        input.boundaryBase + (ignorePosition ? 0 : boundaryIndex * 2) + penalty
      )
    }
  }

  if (input.includesBase !== undefined && includesIndex !== -1) {
    return (
      input.includesBase + (ignorePosition ? 0 : includesIndex * 2) + penalty
    )
  }

  if (input.fuzzyBase !== undefined) {
    const fuzzyScore = scoreSubsequenceMatch(value, query, { ignorePosition })
    if (fuzzyScore !== null) {
      return input.fuzzyBase + fuzzyScore
    }
  }

  return null
}
