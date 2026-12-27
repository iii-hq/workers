/**
 * A project's icon as a person set it (`harness::projects::*`): an emoji, a
 * symbol or letters in the project's colour, a picture, or only the coloured
 * folder. A project without one gets letters from its name.
 *
 * The list names a picture by its version only. Its bytes come from
 * `harness::projects::icon`, asked for once per project and version and kept
 * for as long as the tab is open: one is at most 48 KB.
 */
import { getIiiClient } from '@/lib/iii-client'
import { projectLetters } from '@/lib/project-monogram'

export const PROJECTS_ICON_FUNCTION_ID = 'harness::projects::icon'

export const PROJECT_ICON_KINDS = [
  'symbol',
  'emoji',
  'letters',
  'picture',
  'folder',
] as const
export type ProjectIconKind = (typeof PROJECT_ICON_KINDS)[number]

/** An icon as the list answers it. */
export type ProjectIconValue =
  | { kind: 'emoji'; emoji: string }
  | { kind: 'symbol'; name: string }
  | { kind: 'letters'; text: string }
  | { kind: 'folder' }
  | { kind: 'picture'; version: string }

/** An icon as an update sends it; `none` takes the person's choice away. */
export type ProjectIconWrite =
  | { kind: 'emoji'; emoji: string }
  | { kind: 'symbol'; name: string }
  | { kind: 'letters'; text: string }
  | { kind: 'folder' }
  | { kind: 'picture'; data: string }
  | { kind: 'none' }

/** The harness's own limit; a longer text here is no emoji. */
const EMOJI_MAX = 64

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.length > 0 ? value : undefined
}

/** An icon out of untrusted JSON. A kind this console doesn't know is none. */
export function parseProjectIcon(raw: unknown): ProjectIconValue | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const record = raw as Record<string, unknown>
  switch (record.kind) {
    case 'emoji': {
      const emoji = text(record.emoji)
      return emoji && emoji.length <= EMOJI_MAX
        ? { kind: 'emoji', emoji }
        : undefined
    }
    case 'symbol': {
      const name = text(record.name)
      return name ? { kind: 'symbol', name } : undefined
    }
    case 'letters': {
      const letters = projectLetters(text(record.text) ?? '')
      return letters ? { kind: 'letters', text: letters } : undefined
    }
    case 'folder':
      return { kind: 'folder' }
    case 'picture': {
      const version = text(record.version)
      return version ? { kind: 'picture', version } : undefined
    }
    default:
      return undefined
  }
}

/** The kinds the harness takes. None from one that would drop an icon. */
export function parseProjectIconKinds(raw: unknown): ProjectIconKind[] {
  if (!Array.isArray(raw)) return []
  return PROJECT_ICON_KINDS.filter((kind) => raw.includes(kind))
}

/* ── pictures ── */

/** What may go into an `<img>`: the three formats the harness keeps. */
const PICTURE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+={0,2}$/

/** A settled picture; null when the harness has none that can be shown. */
const pictures = new Map<string, string | null>()
const asked = new Set<string>()
/** Waits before asking again after a failed call. */
const waits = new Set<ReturnType<typeof setTimeout>>()
const AGAIN_MS = 2_000
const AGAIN_MAX_MS = 60_000
const listeners = new Set<() => void>()

const keyOf = (projectId: string, version: string) => `${projectId}/${version}`

export function subscribeProjectPictures(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The picture's data URL; undefined until it is there. */
export function projectPicture(
  projectId: string,
  version: string,
): string | null | undefined {
  return pictures.get(keyOf(projectId, version))
}

/**
 * Ask for a picture, unless it is there or on its way. A failed call is
 * repeated, ever more slowly, while anybody shows a picture: the harness may
 * only be starting again.
 */
export async function loadProjectPicture(
  projectId: string,
  version: string,
  failed = 0,
): Promise<void> {
  const key = keyOf(projectId, version)
  if (pictures.has(key) || asked.has(key)) return
  asked.add(key)
  try {
    const client = await getIiiClient()
    const answer = await client.call<{
      version?: unknown
      data?: unknown
    } | null>(PROJECTS_ICON_FUNCTION_ID, { id: projectId })
    const data = text(answer?.data)
    // The answer is the picture of now: changed since the list was read, it
    // belongs to the version the next list names. Taken away, it says nothing
    // about this version, which can be picked again.
    const now = text(answer?.version)
    if (now)
      pictures.set(
        keyOf(projectId, now),
        data && PICTURE.test(data) ? data : null,
      )
    asked.delete(key)
    for (const listener of listeners) listener()
  } catch {
    // The letters stay until then.
    const wait = setTimeout(
      () => {
        waits.delete(wait)
        asked.delete(key)
        if (listeners.size > 0)
          void loadProjectPicture(projectId, version, failed + 1)
      },
      Math.min(AGAIN_MS * 2 ** failed, AGAIN_MAX_MS),
    )
    waits.add(wait)
  }
}

/** Tests: forget every picture. */
export function resetProjectPicturesForTests(): void {
  pictures.clear()
  asked.clear()
  for (const wait of waits) clearTimeout(wait)
  waits.clear()
}
