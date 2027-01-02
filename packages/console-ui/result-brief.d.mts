/** What a function call returned, as a settled `FunctionCallMessage.output` holds it. */
export interface WholeResult {
  content: unknown[]
  details: unknown
}

/** The same shape with long texts and lists cut, and the whole one's size. */
export interface ResultBrief extends WholeResult {
  /** JSON bytes of the whole `content` and `details`. */
  bytes: number
}

/**
 * The brief session-manager makes of a result that is no error, or null when
 * the result travels whole (short, failed, or not much shorter that way).
 *
 * For tests. A renderer that lists a function in `rowFromBrief` shows with it
 * that its closed row says the same either way:
 *
 * ```ts
 * expect(rowSummary({ ...call, output: briefOf(output) })).toEqual(rowSummary({ ...call, output }))
 * ```
 */
export declare function briefOf(result: WholeResult): ResultBrief | null
