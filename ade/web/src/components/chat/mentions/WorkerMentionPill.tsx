import type { ReactElement, RefObject } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { openLinkedChat } from '@/lib/chat-link'
import { useMentionProviders } from '@/lib/mentions/providers'
import { useMentionView } from '@/lib/mentions/views'
import { cn } from '@/lib/utils'
import { MentionGlyph, mentionColor, mentionIcon } from './appearance'
import { MentionPreviewCard } from './MentionPreviewCard'
import { useOpenMention } from './open-mention'

interface WorkerMentionPillProps {
  /** Provider token name (`kanban`). */
  name: string
  id: string
  /** Visible-selected state (the composer's decorator only). */
  selected?: boolean
  /** Click-target ref; the composer's decorator scopes selection with it. */
  pillRef?: RefObject<HTMLSpanElement | null>
  /**
   * Clicking opens the mention's target (rendered messages). The composer
   * leaves this off: there a click selects the pill.
   */
  openOnClick?: boolean
  /** A message of the mentioned chat: the pill says so and opens there. */
  entryId?: string
  /** Hovering shows the preview card (default). Off inside another control. */
  hoverCard?: boolean
}

function shortId(id: string): string {
  return id.length > 10 ? `${id.slice(0, 8)}…` : id
}

/**
 * An inline `@<name>(id="…")` mention: the item's icon in its color and its
 * name, resolved through the provider's get function (cached tab-wide).
 * While resolving it shows the provider and a short id; an id the provider
 * no longer knows reads as struck through. Hovering shows the preview card.
 */
export function WorkerMentionPill({
  name,
  id,
  selected,
  pillRef,
  openOnClick,
  entryId,
  hoverCard = true,
}: WorkerMentionPillProps) {
  const state = useMentionView(name, id)
  const provider = useMentionProviders().byName.get(name)
  const open = useOpenMention()
  const view = state.status === 'ready' ? state.view : null
  const icon = mentionIcon(view?.icon, provider?.icon)
  const color = mentionColor(view?.color, provider?.color)
  const missing =
    state.status === 'missing' || state.status === 'unknown-provider'
  const lastLabel = state.status === 'missing' ? state.label : undefined
  const clickable = Boolean(openOnClick && view?.open)

  const title =
    state.status === 'unknown-provider'
      ? `No installed worker provides @${name} mentions`
      : state.status === 'missing'
        ? `@${name}: ${id} was not found`
        : state.status === 'error'
          ? `@${name}: ${state.message}`
          : undefined

  const pillClass = cn(
    'inline-flex min-w-0 max-w-[24rem] items-center gap-1 overflow-hidden px-1.5 h-5 -mt-0.5 rounded-xs align-middle text-body text-ink select-none transition-colors',
    selected ? 'bg-surface-selected' : 'bg-surface',
    (pillRef || clickable) && 'cursor-pointer',
    clickable && 'hover:bg-surface-active',
  )
  const pillData = {
    'data-worker-mention': name,
    'data-mention-id': id,
    'data-mention-state': state.status,
  }
  const content = (
    <>
      <MentionGlyph icon={icon} color={color} className="size-4" />
      {view ? (
        <>
          {view.hint ? (
            <span className="shrink-0 font-mono text-xs leading-none text-ink-faint">
              {view.hint}
            </span>
          ) : null}
          <span className="min-w-0 truncate font-sans font-medium leading-none">
            {view.label}
          </span>
          {entryId ? (
            <span className="shrink-0 font-sans text-xs leading-none text-ink-faint">
              message
            </span>
          ) : null}
        </>
      ) : (
        <span
          className={cn(
            'min-w-0 truncate leading-none text-ink-faint',
            lastLabel ? 'font-sans font-medium' : 'font-mono text-xs',
            missing && 'line-through',
          )}
        >
          {lastLabel || `${name} · ${shortId(id)}`}
        </span>
      )}
    </>
  )

  /* In a rendered message the pill is a button onto its target; in the
 composer a click selects it (the decorator owns that), so it stays a
 plain inline element there. */
  const pill = clickable ? (
    <Pressable
      {...pillData}
      title={title}
      onClick={(event) => {
        event.preventDefault()
        if (entryId) openLinkedChat({ sessionId: id, entryId })
        else open(view?.open)
      }}
      className={pillClass}
    >
      {content}
    </Pressable>
  ) : (
    <span
      {...pillData}
      ref={pillRef}
      contentEditable={false}
      title={title}
      className={pillClass}
    >
      {content}
    </span>
  )

  if (!view || !hoverCard) return pill
  return (
    <MentionHoverCard name={name} id={id} entryId={entryId}>
      {pill}
    </MentionHoverCard>
  )
}

/** Hovering `children` (one element) shows the mention's preview card. */
export function MentionHoverCard({
  name,
  id,
  entryId,
  children,
}: {
  name: string
  id: string
  entryId?: string
  children: ReactElement
}) {
  return (
    <Tooltip>
      <TooltipTrigger delay={450} render={children} />
      {/* A card, not a label: no pill colour, padding or arrow. */}
      <TooltipContent
        side="top"
        // React hands a click in the card to what is around `children` too.
        onClick={(event) => event.stopPropagation()}
        className="w-[22rem] max-w-[calc(100vw-1rem)] bg-transparent p-0 shadow-none *:data-[slot=tooltip-arrow]:hidden"
      >
        <MentionPreviewCard name={name} id={id} entryId={entryId} />
      </TooltipContent>
    </Tooltip>
  )
}
