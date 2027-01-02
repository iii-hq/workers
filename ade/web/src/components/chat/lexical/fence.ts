/** An opening fence on a line of its own, with an optional language. */
export const FENCE_OPEN = /^ {0,3}(`{3,})[ \t]*([\w+#.-]*)[ \t]*$/

/** The line that closes the fence `run` opened at `at`; past the end for none. */
export function fenceClose(
  lines: readonly string[],
  at: number,
  run: string,
): number {
  const close = new RegExp(`^ {0,3}\`{${run.length},}[ \\t]*$`)
  let i = at + 1
  while (i < lines.length && !close.test(lines[i])) i++
  return i
}
