import { useCallback } from 'react'
import { openMentionSession } from '@/lib/mentions/open-session'
import type { MentionOpen } from '@/lib/mentions/types'
import { type LinkClick, openLink } from '@/lib/open-link'
import { requestPanelOpen, requestScreenOpen } from '@/lib/panel-context'
import { requestTraceFocus } from '@/lib/trace-focus'
import { isValidScreen } from '@/lib/workspace-tabs'

function contextString(context: unknown, key: string): string | null {
  if (!context || typeof context !== 'object' || Array.isArray(context))
    return null
  const value = (context as Record<string, unknown>)[key]
  return typeof value === 'string' && value ? value : null
}

/** The web address a mention points at, if that is what it does. */
export function mentionUrl(open: MentionOpen | undefined): string | null {
  return open && 'url' in open && /^https?:\/\//i.test(open.url)
    ? open.url
    : null
}

/**
 * Open what a mention points at:
 * - `{ url }`: where a link clicked like `click` opens (http/https only);
 * - `{ session }`: that chat;
 * - `{ page: 'traces', context: { trace_id } }`: the traces screen with
 *   that trace expanded (any other built-in screen just opens);
 * - `{ page, context }`: a worker page, handed its context.
 *
 * Returns whether anything opened.
 */
export function openMentionTarget(
  open: MentionOpen,
  click?: LinkClick,
): boolean {
  if ('url' in open) {
    const url = mentionUrl(open)
    if (url === null) return false
    openLink(url, click)
    return true
  }
  if ('session' in open) return openMentionSession(open.session)
  if (isValidScreen(open.page) && !open.page.startsWith('ext:')) {
    requestScreenOpen({ screen: open.page })
    const traceId =
      open.page === 'traces' ? contextString(open.context, 'trace_id') : null
    if (traceId) requestTraceFocus(traceId)
    return true
  }
  requestPanelOpen({ pageId: open.page, context: open.context ?? null })
  return true
}

/** `openMentionTarget` for an optional target. */
export function useOpenMention(): (
  open: MentionOpen | undefined,
  click?: LinkClick,
) => boolean {
  return useCallback(
    (open: MentionOpen | undefined, click?: LinkClick) =>
      open ? openMentionTarget(open, click) : false,
    [],
  )
}
