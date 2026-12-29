export interface TypedText {
  /** Whether text somebody typed would be lost by closing now. */
  has: () => boolean
  /** Forget everything: the form closed, or opens anew. */
  clear: () => void
  /** The person came to a field (`onFocus`): this is the text it had. */
  came: (target: EventTarget | null) => void
  /** The person changed a field (`onInput`). */
  typed: (target: EventTarget | null) => void
  /** For an editor that keeps its text outside the page's own fields. */
  report: (editor: object, changed: boolean) => void
}
/**
 * Whether closing a form would lose what somebody typed in it. The shared
 * `Dialog` does this by itself; only a page with a sheet of its own needs it.
 */
export declare function createTypedText(): TypedText
