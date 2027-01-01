import {
  BookOpen,
  ClipboardCheck,
  Hammer,
  Sparkles,
  X,
} from '@iii-workers/icons'
import { useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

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
    prompt: 'Review my current changes and identify issues I should fix.',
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
 * "See what iii can do": one card per starting point, which fills the
 * composer and waits for the person to send. A wide pane lays them side by
 * side; under a finger in a narrow pane they are a row that scrolls
 * sideways (conversation-design.css). The ✕ hides them for good.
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
  if (hidden) return null

  return (
    <section
      className="composer-suggestions mt-6 flex flex-col gap-2"
      aria-label="Suggested prompts"
      data-dormant={dormant || undefined}
      inert={dormant}
    >
      <div className="flex min-w-0 items-center gap-1">
        <p className="flex min-w-0 flex-1 items-center gap-2 px-1 font-inter text-sm text-ink-faint">
          <Sparkles aria-hidden className="size-4 shrink-0 text-glyph-amber" />
          <span className="truncate">See what iii can do</span>
        </p>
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
      <div className="composer-starters grid gap-2.5">
        {STARTER_PROMPTS.map(({ label, detail, prompt, icon: Icon, tone }) => (
          <Pressable
            key={label}
            aria-label={label}
            aria-description={detail}
            data-starter=""
            className="flex min-w-0 flex-col gap-3 rounded-xl border border-edge bg-card px-4 py-3.5 text-left transition-colors duration-150 hover:bg-surface-hover"
            onClick={() => onPick(prompt)}
          >
            <Icon aria-hidden className={cn('size-5 shrink-0', tone)} />
            <span className="flex min-w-0 flex-col gap-0.5 font-inter">
              <span className="text-sm font-medium text-ink pointer-coarse:text-base pointer-coarse:leading-5">
                {label}
              </span>
              <span className="text-pretty text-body text-ink-faint pointer-coarse:text-sm">
                {detail}
              </span>
            </span>
          </Pressable>
        ))}
      </div>
    </section>
  )
}
