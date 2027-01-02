import {
  BookOpen,
  ChevronLeft,
  ChevronRight,
  ClipboardCheck,
  Hammer,
  Sparkles,
  X,
} from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

export const REVIEW_CHANGES_PROMPT =
  'Review my current changes and identify issues I should fix.'

export const STARTER_PROMPTS = [
  {
    label: 'Explain this project',
    detail: 'Get a map of the architecture and where to start.',
    prompt: "Explain this project's architecture and where I should start.",
    icon: BookOpen,
    tone: 'text-glyph-blue',
  },
  {
    label: 'Review my changes',
    detail: "Find bugs and risky spots in what you've changed.",
    prompt: REVIEW_CHANGES_PROMPT,
    icon: ClipboardCheck,
    tone: 'text-glyph-green',
  },
  {
    label: 'Build a feature',
    detail: 'Plan it with the agent, then build it step by step.',
    prompt: 'Help me plan and build a new feature: ',
    icon: Hammer,
    tone: 'text-glyph-amber',
  },
]

/** Hiding the prompts is remembered: they are a first-run aid. */
export const STARTERS_HIDDEN_KEY = 'iii.composer.starters.hidden'

function readHidden(): boolean {
  try {
    return window.localStorage.getItem(STARTERS_HIDDEN_KEY) === '1'
  } catch {
    return false
  }
}

/**
 * "See what iii can do": one card per starting point, as in a launcher —
 * the mark and a Try pill on top, then what it is and what it does. The
 * whole card is the button; the pill only says so.
 *
 * A wide pane lays the cards out side by side. Under a finger in a narrow
 * pane they become a row that snaps card by card, with the neighbours
 * peeking in at the edges (conversation-design.css); the arrows in the
 * header step through it there. The ✕ hides the prompts for good.
 */
export function StarterPrompts({
  dormant,
  onPick,
}: {
  /** A draft exists: the prompts fade out but keep their place. */
  dormant: boolean
  onPick: (prompt: string) => void
}) {
  const [hidden, setHidden] = useState(readHidden)
  const row = useRef<HTMLDivElement>(null)
  const [edges, setEdges] = useState({ start: true, end: false })

  const measure = useCallback(() => {
    const el = row.current
    if (!el) return
    const max = el.scrollWidth - el.clientWidth
    setEdges({ start: el.scrollLeft <= 1, end: el.scrollLeft >= max - 1 })
  }, [])

  useEffect(() => {
    const el = row.current
    if (!el) return
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [measure])

  /** The card whose centre is nearest the row's, then its neighbour. */
  const step = (by: 1 | -1) => {
    const el = row.current
    if (!el) return
    const cards = Array.from(el.children) as HTMLElement[]
    const box = el.getBoundingClientRect()
    const middle = box.left + box.width / 2
    let current = 0
    let best = Number.POSITIVE_INFINITY
    cards.forEach((card, index) => {
      const rect = card.getBoundingClientRect()
      const distance = Math.abs(rect.left + rect.width / 2 - middle)
      if (distance < best) {
        best = distance
        current = index
      }
    })
    const target = cards[Math.max(0, Math.min(cards.length - 1, current + by))]
    target?.scrollIntoView({
      behavior: 'smooth',
      block: 'nearest',
      inline: 'center',
    })
  }

  if (hidden) return null

  return (
    <section
      className="composer-suggestions mt-6 flex flex-col gap-3"
      aria-label="Suggested prompts"
      data-dormant={dormant || undefined}
      inert={dormant}
    >
      <div className="flex min-w-0 items-center gap-1">
        <p className="flex min-w-0 flex-1 items-center gap-2 px-1 font-inter text-sm text-ink-faint">
          <Sparkles aria-hidden className="size-4 shrink-0 text-glyph-amber" />
          <span className="truncate">See what iii can do</span>
        </p>
        <span className="composer-starters-nav flex shrink-0 items-center">
          <IconButton
            label="Previous suggestion"
            tooltip={false}
            size="sm"
            variant="quiet"
            disabled={edges.start}
            onClick={() => step(-1)}
          >
            <ChevronLeft aria-hidden className="size-4" />
          </IconButton>
          <IconButton
            label="Next suggestion"
            tooltip={false}
            size="sm"
            variant="quiet"
            disabled={edges.end}
            onClick={() => step(1)}
          >
            <ChevronRight aria-hidden className="size-4" />
          </IconButton>
        </span>
        <IconButton
          label="Hide suggestions"
          tooltip={false}
          size="sm"
          variant="quiet"
          onClick={() => {
            setHidden(true)
            try {
              window.localStorage.setItem(STARTERS_HIDDEN_KEY, '1')
            } catch {
              // Private mode: hidden for this visit only.
            }
          }}
        >
          <X aria-hidden className="size-4" />
        </IconButton>
      </div>
      <div
        ref={row}
        className="composer-starters grid gap-3"
        onScroll={measure}
      >
        {STARTER_PROMPTS.map(({ label, detail, prompt, icon: Icon, tone }) => (
          <Pressable
            key={label}
            aria-label={label}
            aria-description={detail}
            data-starter=""
            className="group/starter flex min-w-0 flex-col gap-3 rounded-2xl bg-card p-4 text-left ring-1 ring-card-edge transition-colors duration-150 hover:bg-surface-hover"
            onClick={() => onPick(prompt)}
          >
            <span className="flex items-center justify-between gap-2">
              <Icon aria-hidden className={cn('size-5', tone)} />
              <span
                aria-hidden
                className="inline-flex h-7 items-center rounded-full px-3 font-inter text-sm text-ink ring-1 ring-border transition-colors duration-150 group-hover/starter:bg-surface-selected"
              >
                Try
              </span>
            </span>
            <span className="flex min-w-0 flex-col gap-1 font-inter">
              <span className="text-sm font-medium text-ink pointer-coarse:text-base">
                {label}
              </span>
              <span className="text-pretty text-sm text-ink-faint pointer-coarse:text-base">
                {detail}
              </span>
            </span>
          </Pressable>
        ))}
      </div>
    </section>
  )
}
