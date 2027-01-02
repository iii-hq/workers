import type { ExtensionIii } from '@iii-dev/console-ui'

/** As far up as a helper's helper is looked for. */
const MAX_PARENTS = 8

let parents: ReadonlyMap<string, readonly string[]> = new Map()
const asked = new Set<string>()
const listeners = new Set<() => void>()

/** The chats each chat was started from, nearest first. One that is missing is not known yet. */
export const chatParents = () => parents

export function subscribeChats(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Find out which chats `chat` was started from. What failed is asked again with its next action. */
export async function askParents(iii: Pick<ExtensionIii, 'call'>, chat: string): Promise<void> {
  if (parents.has(chat) || asked.has(chat)) return
  asked.add(chat)
  try {
    const above: string[] = []
    for (let id = chat; above.length < MAX_PARENTS; ) {
      const session = await iii.call<{ meta?: { metadata?: Record<string, unknown> | null } | null } | null>(
        'session::get',
        { session_id: id },
      )
      const metadata = session?.meta?.metadata
      const parent = metadata?.parent_session_id ?? metadata?.side_chat_of
      if (typeof parent !== 'string' || !parent || parent === chat || above.includes(parent)) break
      above.push(parent)
      id = parent
    }
    parents = new Map(parents).set(chat, above)
    for (const listener of [...listeners]) listener()
  } catch {
    // Until it is known, the picture shows in its own chat only.
  } finally {
    asked.delete(chat)
  }
}

/**
 * Whether a picture driven by `driver` belongs on the screen with `chat` open: it is that chat's, or
 * of a helper it started. One that no chat has driven (a script's) is nobody's and shows everywhere, and
 * with no chat open there is nothing to tell apart.
 */
export function belongsTo(
  driver: string | undefined,
  chat: string | null,
  known: ReadonlyMap<string, readonly string[]>,
): boolean {
  return driver === undefined || chat === null || driver === chat || known.get(driver)?.includes(chat) === true
}
