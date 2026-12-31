import { scoreQueryMatch } from '@/lib/search-ranking'
import type { SlashCommand } from '@/lib/slash-commands'

/**
 * Which `/` entries a typed word finds, and in what order: the exact name,
 * names that start with it, a word inside a name, a part of one, a close
 * spelling, then descriptions.
 *
 * The tiers are T3 Code's (composerSlashCommandSearch.ts, commit 04013154f47),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE. Here a tier
 * always comes before the next, however long the name; the shorter name goes
 * first within one, and what can't run now goes last.
 */

/** What a skill's entry starts with. */
export const SKILL_PREFIX = '/skill:'

/** The whole name, or that without its accents. */
const EXACT = 1
/** Scores from here on are letters found somewhere, not the word itself. */
const CLOSE = 100
/** Scores from here on are not of the name; every spelling of one is below. */
const IN_DESCRIPTION = 100_000

/** Lower case, accents off Latin letters: `/resume` finds `/résumé`. */
function fold(text: string): string {
  const lower = text.toLowerCase()
  if (!/[\u0080-\uffff]/.test(lower)) return lower
  return lower
    .normalize('NFC')
    .replace(/\p{Script=Latin}\p{M}*/gu, (letter) =>
      letter.normalize('NFD').replace(/\p{M}/gu, ''),
    )
}

function score(entry: SlashCommand, typed: string): number | null {
  const skill = entry.command.startsWith(SKILL_PREFIX)
  const name = entry.command.slice(skill ? SKILL_PREFIX.length : 1)
  // `/skill:` or its start, typed to see the skills and nothing else.
  const prefix = SKILL_PREFIX.slice(1)
  const word = typed.startsWith(prefix) ? typed.slice(prefix.length) : typed
  if (word !== typed && !skill) return null
  if (!word) return 0
  const query = fold(word)
  const scores = [
    scoreQueryMatch({
      value: fold(name),
      query,
      // `/résumé` typed in full comes before `/resume`.
      exactBase: name.normalize('NFC').toLowerCase() === word ? 0 : 1,
      prefixBase: 2,
      boundaryBase: 4,
      includesBase: 6,
      fuzzyBase: CLOSE,
      ignorePosition: true,
      boundaryMarkers: ['-', '_', '/', ':', '.'],
    }),
    scoreQueryMatch({
      value: fold(entry.description),
      query,
      exactBase: IN_DESCRIPTION,
      prefixBase: IN_DESCRIPTION + 2,
      boundaryBase: IN_DESCRIPTION + 4,
      includesBase: IN_DESCRIPTION + 6,
      ignorePosition: true,
    }),
  ].filter((value) => value !== null)
  if (scores.length > 0) return Math.min(...scores)
  return skill && prefix.startsWith(typed) ? Number.MAX_SAFE_INTEGER : null
}

/** The entries `query` finds, best first; all of them, as listed, for none. */
export function searchSlash(
  query: string,
  entries: readonly SlashCommand[],
): SlashCommand[] {
  const typed = query.trim().normalize('NFC').toLowerCase()
  const hits = typed
    ? ranked(typed, entries)
    : entries.map((entry) => ({ entry, found: IN_DESCRIPTION }))
  // One that can't run now never takes the Enter of one that can, unless it
  // is the one typed in full: then nothing else may take it.
  const last = ({ entry, found }: Hit) => entry.disabled && found > EXACT
  return [...hits.filter((hit) => !last(hit)), ...hits.filter(last)].map(
    ({ entry }) => entry,
  )
}

/**
 * Whether `query` is part of the name of `best`, the first entry it finds.
 * Enter takes that one at once; a close spelling or a description only once
 * somebody moves to it, so `/tmp` never turns into `template-picker`.
 */
export function namesIt(query: string, best: SlashCommand): boolean {
  const typed = query.trim().normalize('NFC').toLowerCase()
  const found = typed ? score(best, typed) : 0
  return found !== null && found < CLOSE
}

interface Hit {
  entry: SlashCommand
  found: number
}

function ranked(typed: string, entries: readonly SlashCommand[]): Hit[] {
  return entries
    .flatMap((entry) => {
      const found = score(entry, typed)
      return found === null ? [] : [{ entry, found }]
    })
    .sort(
      (a, b) =>
        a.found - b.found ||
        // Names found by their letters; anything else stays as listed.
        (a.found > 0 && a.found < IN_DESCRIPTION
          ? a.entry.command.length - b.entry.command.length
          : 0),
    )
}
