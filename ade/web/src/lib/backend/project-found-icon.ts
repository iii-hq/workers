/**
 * The icon a project has in its own repository (`shell::workspace::icon` of
 * the `ide` worker): a favicon, an app icon, or the one its page names. For a
 * project whose icon nobody chose.
 *
 * Kept for as long as the tab is open, by the project's folders. After ten
 * minutes, or one when there was none, it is asked for once more when the
 * project shows up again, with the version there is, so only another icon is
 * sent again. A folder that doesn't answer in time is an error, not "none":
 * what was there stays.
 */
import { getChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import { createAsker } from './ask-again'

export const WORKSPACE_ICON_FUNCTION_ID = 'shell::workspace::icon'

const FRESH_MS = 10 * 60_000
/** A clone that has just finished, or an icon somebody has just added. */
const FRESH_WITHOUT_MS = 60_000

/** What may go into an `<img>`: the formats the function knows. */
const FOUND =
  /^data:image\/(?:png|jpeg|webp|x-icon|svg\+xml);base64,[A-Za-z0-9+/]+={0,2}$/

interface Kept {
  version: string | null
  /** Null when there is no icon that can be shown. */
  data: string | null
  at: number
}

const kept = new Map<string, Kept>()
const asker = createAsker()

const keyOf = (folders: readonly string[]) => JSON.stringify(folders)

export const subscribeFoundIcons = asker.subscribe

/** The icon's data URL; undefined until somebody has looked. */
export function foundProjectIcon(
  folders: readonly string[],
): string | null | undefined {
  return kept.get(keyOf(folders))?.data
}

/** Ask for a project's icon, unless the answer is fresh or on its way. */
export async function loadFoundProjectIcon(
  folders: readonly string[],
): Promise<void> {
  const key = keyOf(folders)
  const before = kept.get(key)
  if (folders.length === 0) return
  const fresh = before?.data ? FRESH_MS : FRESH_WITHOUT_MS
  if (before && Date.now() - before.at < fresh) return
  await asker.ask(key, async () => {
    // The worker can be gone by the time a failed call is repeated.
    if (!getChatCapabilities().projectIcons) return
    const client = await getIiiClient()
    const answer = await client.call<{
      version?: unknown
      data?: unknown
    } | null>(WORKSPACE_ICON_FUNCTION_ID, {
      folders,
      ...(before?.version ? { version: before.version } : {}),
    })
    const version = typeof answer?.version === 'string' ? answer.version : null
    const data = answer?.data
    kept.set(key, {
      version,
      data:
        typeof data === 'string'
          ? FOUND.test(data)
            ? data
            : null
          : version !== null && version === before?.version
            ? before.data
            : null,
      at: Date.now(),
    })
  })
}

/** Tests: forget every icon. */
export function resetFoundIconsForTests(): void {
  kept.clear()
  asker.reset()
}
