/** The rules of `layer` in catalog.json (catalogue 13). An app needs none of it. */
export declare const GAP: number
export declare const LEAST: number
export declare const HOVER: readonly [over: number, inFromTheEnd: number]
type Box = readonly [x: number, y: number, w: number, h: number]
export declare function inkOn(fill: unknown): '#0A0A0A' | '#FAFAFA' | null
export declare function placeAbove(at: {
  page: { width: number; top: number; bottom: number }
  box: Box
  wants: readonly [w: number | null, h: number]
}): [x: number, y: number, w: number, h: number]
export declare function hoverTop(at: { box: Box; view: number }): number
