/** The rules of a MessageField (catalog.json › field, catalogue 13), in plain JS: the reference of vectors/field.json. */

/** A stretch of a text, or a caret, in UTF-16 code units. */
export type Stretch = [from: number, to: number]
/** `look`: an index of LOOKS. */
export type Run = [from: number, to: number, look: number]
export interface Change {
  at: number
  gone: number
  come: string
}
export interface KeyPress {
  key: string
  shift?: boolean
  alt?: boolean
  /** Cmd or Ctrl. */
  mod?: boolean
  /** It is held down, and this is not the first. */
  repeat?: boolean
  /** Of a keyboard drawn on the screen. */
  screen?: boolean
  composing?: boolean
}
export type KeyDoes = 'key' | 'send' | 'line' | 'none' | 'system'
export interface Clip {
  text?: string
  files?: readonly { name?: string | null }[]
}
/** What a host says to the script: the text entry. */
export interface TextSaid {
  count: number
  text: string
  caret: Stretch
}

export declare const LOOKS: readonly string[]
export declare const KEYS: readonly string[]
export declare const LINE: number
export declare const LINES: number
export declare const MAX_CHARS: number
export declare const MAX_RUNS: number
export declare const MAX_LINES: number

export declare function placeIn(text: string, at: number): number
export declare function caretIn(text: string, caret: unknown): Stretch
export declare function fit(text: string, room?: number): string
export declare function changeOf(before: string, after: string): Change | null
export declare function moved(runs: readonly Run[], change: Change | null): Run[]
export declare function runsIn(text: string, runs: unknown): Run[]
export declare function sizeOf(
  lines: number,
  how?: { maxLines?: number | null; padding?: readonly [number, number]; scale?: number },
): { height: number; scrolls: boolean }
export declare function keyDoes(
  press: KeyPress,
  field: { keys?: readonly string[] | null; hears?: boolean; sends?: boolean },
): KeyDoes
export declare function clipIs(clip: Clip, how: { takes: boolean; drop?: boolean }): 'files' | 'text' | 'none'

export declare class Field {
  text: string
  count: number
  caret: Stretch
  runs: Run[]
  composing: Stretch | null
  refused: boolean
  edit(text: string, caret?: Stretch): TextSaid | null
  type(come: string): TextSaid | null
  select(from: number, to?: number): TextSaid | null
  compose(word: string): TextSaid | null
  composed(word?: string): TextSaid | null
  write(write: readonly [text: string, count: number, caret?: Stretch | null]): boolean
  look(look: readonly [runs: unknown, count: number] | null): boolean
}
