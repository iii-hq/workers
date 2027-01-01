/** What a Face shows (catalogue 12): the reference of vectors/face.json. */
export type FaceKind =
  | 'picture'
  | 'drawing'
  | 'video'
  | 'audio'
  | 'document'
  | 'markdown'
  | 'table'
  | 'code'
  | 'log'
  | 'text'
  | 'archive'
  | 'other'
/** What was read of a file, as its face shows it. */
export interface FaceSays {
  head?: string
  text?: string
  code?: string[]
  strips?: string[]
  rows?: string[][]
  bars?: { word: string; value: string; share: number }[]
}

export declare const COLORS: Record<FaceKind, { back: string; ink: string; bar?: string }>
export declare const READS: Record<string, number> & { sound: { places: number; bytes: number } }
export declare function endingOf(name: string): string
export declare function kindOf(name: string, mime?: string | null): FaceKind
export declare function isSecretName(name: string): boolean
export declare function isSecret(name: string, payload?: unknown): boolean
export declare function faceOf(
  name: string,
  mime: string | null,
  text: string,
  read?: { start?: boolean; end?: boolean },
): FaceSays
export declare function waveOf(
  read: (offset: number, length: number) => Uint8Array,
  size: number,
): { seconds: number; bars: number[] | null } | null
export declare function lengthOf(seconds: number): string
