/** The rules for the person's own files (catalog.json › media.files, media.pieces; catalogue 11): the reference of vectors/files.json. */

type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export declare const fileChunkBytes: number
export declare const maxFileBytes: number
export declare const maxFilesPicked: number
export declare const maxFilesKept: number
export declare const maxFilesKeptBytes: number

/** What a pick, or a field that takes files, asks for. */
export interface Asked {
  accept?: readonly string[] | null
  max?: number
  maxBytes?: number
}
/** A file as the script is told of it. */
export interface NamedFile {
  name: string
  mime: string
  size: number
  unreadable?: boolean
}
export type Why = 'too_many' | 'type' | 'too_big' | 'unreadable'

export declare function isObject(v: unknown): v is Record<string, unknown>
/** A to Z made small, and no other letter. */
export declare function small(text: string): string
/** What is wrong with an `accept`, or null. */
export declare function badAccept(accept: unknown): string | null
export declare function fits(
  accept: readonly string[] | null | undefined,
  file: { name: string; mime: string },
): boolean
/** The type the script is told: `said` by the system, `byEnding` what it has for the name's ending. */
export declare function mimeOf(said: string | null | undefined, byEnding?: string | null): string
/** The name the script is told; `at`: `2026-12-30T14:05:09` in the device's time. */
export declare function nameOf(
  given: string | null | undefined,
  mime: string,
  at: string,
  ending?: string | null,
  before?: readonly string[],
): string
/** Those that are taken and why the others aren't; null when the app would keep too many with them. */
export declare function choose<F extends NamedFile>(
  asked: Asked,
  chosen: readonly F[],
  kept?: { files: number; bytes: number },
): { files: F[]; refused: { name: string; why: Why }[] } | null
export declare function fill(template: unknown, values: Record<string, unknown>): Json
export declare function piecesIn(args: unknown): number
export declare function begins(size: number, offset: unknown): boolean
export declare function pieceLength(size: number, offset: number): number
export declare function valuesOf(
  file: { name: string; mime: string; size: number; width?: number; height?: number },
  offset: number,
  data: string,
): Record<string, unknown>
export declare function goesOn(waited: number): boolean
