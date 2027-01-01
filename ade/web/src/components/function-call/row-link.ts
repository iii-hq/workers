import { safeTrackingUrl } from '@/components/chat/ContextTracking'
import type {
  FunctionCallRowSummary,
  FunctionCallRowTarget,
} from '@/types/injectable-ui'

type RowLink = NonNullable<FunctionCallRowSummary['link']>

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value : undefined

/** The one target a worker named, or null when it is none the host knows. */
function rowTarget(value: unknown): FunctionCallRowTarget | null {
  if (!value || typeof value !== 'object') return null
  const raw = value as Record<string, unknown>
  const session = text(raw.session)
  if (session) return { session: session.trim() }
  const file = text(raw.file)
  if (file) {
    const line = raw.line
    return typeof line === 'number' && Number.isInteger(line) && line > 0
      ? { file, line }
      : { file }
  }
  const page = text(raw.page)
  if (page) {
    // A file named by way of the IDE's page is a file like any other: it
    // opens the way the chat opens files, or not at all.
    const { type, path, line } = (raw.context ?? {}) as Record<string, unknown>
    if (page.trim() === 'ide' && type === 'file')
      return rowTarget({ file: path, line })
    return raw.context === undefined
      ? { page }
      : {
          page,
          context: raw.context as Extract<
            FunctionCallRowTarget,
            { page: string }
          >['context'],
        }
  }
  // Only web addresses: a worker's text never becomes a `javascript:` link.
  const url = safeTrackingUrl(text(raw.url))
  return url ? { url } : null
}

/** A `rowSummary` link as the row may use it; null keeps the title plain. */
export function normalizeRowLink(value: unknown): RowLink | null {
  if (!value || typeof value !== 'object') return null
  const raw = value as Record<string, unknown>
  const named = text(raw.text)
  const to = rowTarget(raw.to)
  return named && to ? { text: named, to } : null
}
