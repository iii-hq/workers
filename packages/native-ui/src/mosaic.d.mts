/** How a Mosaic places its pieces and what waits (catalogue 12): the reference of vectors/mosaic.json. */
import type { MosaicRule } from './types'

export type Place = [x: number, y: number, w: number, h: number]
export type Key = string | number

export declare function wrongRule(rule: unknown): string | null
export declare function placesOf(rule: MosaicRule, n: number): Place[]
export declare function unitsOf(rule: MosaicRule, width: number, height: number): [column: number, row: number]
export declare function boundsOf(rule: MosaicRule, place: Place, units: [column: number, row: number]): Place
export declare function inOrder(keys: readonly Key[], lead: Key | null): Key[]
export declare function held(shown: readonly Key[], next: readonly Key[]): { shown: Key[]; waiting: number }
