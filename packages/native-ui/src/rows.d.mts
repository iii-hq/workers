/** In what order a List draws its items, and where a typed letter goes (catalogue 14): the reference of vectors/rows.json. */
import type { ListOrder } from './types'

/** Letters closer together than this count as one word, in ms. */
export declare const TYPING_MS: 1000
/** Two names as a person puts them in order: capitals don't count, 2 before 10. Below 0, 0 or above. */
export declare function compareText(a: string, b: string): number
/** The items as they are drawn. */
export declare function inOrder<T extends object>(
  items: readonly T[],
  order: readonly ListOrder[] | null | undefined,
): T[]
/** What is typed by now: `letter` after `typed`, whose last one came `at`, or the first of another word. */
export declare function typing(typed: string, at: number, letter: string, now: number): string
/** Where what is typed goes, of `items` as they are drawn, with the focus on the one at `from` (-1: none); -1: nowhere. */
export declare function typedAt(items: readonly object[], field: string, typed: string, from: number): number
