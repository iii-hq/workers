/** While the catalog loads, catch a paste and wait to offer keeping it. */
export function canAskForSecrets(chat: {
  readonly ownHarness: boolean
  readonly side: boolean
  readonly onlyReads: boolean
  readonly functions: ReadonlyArray<{ readonly id: string }>
}): boolean | null {
  if (!chat.ownHarness || chat.side || chat.onlyReads) return false
  if (chat.functions.length === 0) return null
  return chat.functions.some(({ id }) => id === 'secrets::form::ask')
}
