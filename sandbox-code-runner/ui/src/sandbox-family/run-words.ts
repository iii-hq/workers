import { commandFailure } from '@iii-dev/console-ui/row-words'

/** A runtime id lets whoever holds it run code there: not on a row, whole or
    shortened as `redactRuntimeIds` leaves it. */
export function withoutRuntimeIds(line: string): string {
  return line.replace(/rt-[0-9a-f]{4}(?:…|[0-9a-f]{4}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})/gi, '•••')
}

/** Why a script or a command that ended did not succeed; undefined when it did, or when
    nothing tells. */
export function runFailure(output: Record<string, unknown>): string | undefined {
  const failure = commandFailure(output)
  if (failure) return withoutRuntimeIds(failure)
  return output.exit_code === 0 && output.success === false ? 'exit 0, but reported as failed' : undefined
}
