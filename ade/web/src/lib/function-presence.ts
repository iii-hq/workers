/**
 * "Is this function registered right now?" asked with the function's id, and
 * kept for the tab until the list changes (see `engine-functions.ts`).
 *
 * The console calls into OPTIONAL workers — shell, editor, the worker
 * supervisor — from plain async helpers that have no React presence hook to
 * lean on. Calling a function nobody registered makes the engine log
 * `[ERROR] Function not found` every time; a project without those workers
 * accumulated 1 296 such lines in 50 minutes, most of it the console. Asking
 * the engine's list first avoids the whole class.
 *
 * Fail-open: when the catalog itself cannot be read (engine unreachable) the
 * caller proceeds exactly as before and surfaces its own error.
 */
import { askEngineFunctions } from './engine-functions'

export async function functionRegistered(functionId: string): Promise<boolean> {
  try {
    const { functions } = await askEngineFunctions({ prefix: functionId })
    return (functions ?? []).some((row) => row.function_id === functionId)
  } catch {
    return true
  }
}
