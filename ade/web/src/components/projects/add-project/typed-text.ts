/**
 * What was typed into the "Add project" screen and not used yet. It is still
 * there after going back, or after the palette was closed by accident, until
 * the project is there or the field is emptied. Only in this window's memory.
 */
const typed = new Map<string, string>()

export function rememberTyped(step: string, text: string, first = ''): void {
  if (text === '' || text === first) typed.delete(step)
  else typed.set(step, text)
}

export function typedBefore(step: string): string | undefined {
  return typed.get(step)
}

export function forgetTyped(): void {
  typed.clear()
}
