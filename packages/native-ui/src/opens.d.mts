/** Whether an iii app opens a bundle (catalogue 14): the reference of vectors/opens.json. */

/** What the app draws: its number, and what it draws before its turn (`iii.env.draws`). */
export interface Draws {
  catalog: number
  draws?: readonly number[]
}
/** What a bundle, or the descriptor of one, asks for. */
export interface Needs {
  catalog?: number
  without?: readonly number[]
}
/** The catalogues a bundle may use and the app doesn't draw. None: it opens. */
export declare function missing(app: Draws, bundle: Needs): number[]
