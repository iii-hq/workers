/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 274cd86cac2), MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */
import { type RefObject, useLayoutEffect, useState } from 'react'
import type { Attachment, FunctionCallMessage } from '@/types/chat'
import { MessagePicture, resultPictures } from '../MessagePicture'

type ToolPicture = { picture: Attachment; sessionId?: string; callId: string }
export function toolPictures(
  calls: readonly FunctionCallMessage[],
): ToolPicture[] {
  const seen = new Set<string>()
  const result: ToolPicture[] = []
  for (const call of calls) {
    if (call.unloaded || call.running || call.pendingApproval || call.failed)
      continue
    for (const picture of resultPictures(call.output)) {
      const key = picture.attachmentId ?? picture.dataUrl
      if (!key || seen.has(key)) continue
      seen.add(key)
      result.push({ callId: call.id, picture, sessionId: call.sessionId })
    }
  }
  return result
}

// Injected renderers may also draw a result, even after their first render.
// Keep the renderer's other content, but show each returned picture once.
export function ToolPictures({
  list,
  items,
  sessionId,
}: {
  list: RefObject<HTMLDivElement | null>
  items: ToolPicture[]
  sessionId?: string
}) {
  const [shown, setShown] = useState<Set<string>>(new Set())
  useLayoutEffect(() => {
    const root = list.current
    if (!root || !items.length) return
    const sources = new Set(
      items.map(({ picture }) => picture.dataUrl).filter(Boolean),
    )
    const duplicates = new Set<HTMLImageElement>()
    function update() {
      if (!root) return
      const next = new Set<string>()
      for (const card of root.querySelectorAll<HTMLElement>(
        '[data-message-id][data-expanded=true]',
      )) {
        if (
          card.closest('[inert]') ||
          !card.querySelector('[data-result-pictures]')
        )
          continue
        if (card.dataset.messageId) next.add(card.dataset.messageId)
      }
      for (const img of root.querySelectorAll<HTMLImageElement>('img')) {
        if (img.closest('[data-result-pictures]')) continue
        if (sources.has(img.getAttribute('src') ?? '')) {
          img.setAttribute('data-repeated-picture', '')
          duplicates.add(img)
        } else if (duplicates.delete(img))
          img.removeAttribute('data-repeated-picture')
      }
      setShown((previous) =>
        previous.size === next.size && [...next].every((id) => previous.has(id))
          ? previous
          : next,
      )
    }
    update()
    const observer = new MutationObserver(update)
    observer.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['src', 'data-expanded', 'inert'],
    })
    return () => {
      observer.disconnect()
      for (const img of duplicates) img.removeAttribute('data-repeated-picture')
    }
  }, [list, items])
  const folded = items.filter(({ callId }) => !shown.has(callId))
  if (!folded.length) return null
  return (
    <div
      data-tool-pictures=""
      className="flex flex-wrap items-start gap-2 px-0.5 pb-2"
    >
      {folded.map(({ picture, callId, sessionId: own }) => (
        <MessagePicture
          key={`${callId}:${picture.id}`}
          picture={picture}
          sessionId={own ?? sessionId}
          size="thumbnail"
        />
      ))}
    </div>
  )
}
