// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { ArrowRight } from '@iii-workers/icons'
import { Kbd } from '@/components/shadcn/kbd'
import { Pressable } from '@/components/ui/Pressable'
import type { NextPrompt } from '@/hooks/use-next-prompt'

/**
 * The suggested next prompt where the placeholder is. The placeholder lets
 * clicks through to the editor; only the hint takes them.
 */
function NextPromptHint({
  text,
  onAccept,
}: {
  text: string
  onAccept: () => void
}) {
  return (
    // Two lines at most, also where a placeholder has one: the narrow
    // composer makes room for them (conversation-design.css).
    <span
      data-next-prompt=""
      className="flex min-w-0 items-start gap-2 whitespace-normal"
    >
      <span dir="auto" className="line-clamp-2 min-w-0">
        {text}
      </span>
      <Pressable
        tabIndex={-1}
        aria-hidden
        data-use-suggestion=""
        // The caret stays where the person writes. Not on pointerdown:
        // WebKit sends no click for a tap whose pointerdown was stopped.
        onMouseDown={(event) => event.preventDefault()}
        onClick={onAccept}
        className="pointer-events-auto relative mt-0.5 inline-flex shrink-0 rounded-sm text-ink-faint hover:text-ink pointer-coarse:after:absolute pointer-coarse:after:-inset-2.5"
      >
        <Kbd className="pointer-coarse:hidden">Tab</Kbd>
        <ArrowRight
          aria-hidden
          className="hidden size-4 pointer-coarse:block"
        />
      </Pressable>
    </span>
  )
}

/**
 * The editor's placeholder while there is a suggestion: what is drawn, and
 * its words for a screen reader, which doesn't see the drawing.
 */
export function suggestionPlaceholder(
  { text }: NextPrompt,
  accept: (text: string) => void,
) {
  return {
    placeholder: `Suggestion: ${text} Tab or the button after this field uses it.`,
    placeholderView: (
      <NextPromptHint text={text} onAccept={() => accept(text)} />
    ),
  }
}

/** The way to a suggestion without a Tab key or a view of it: a screen
    reader on a phone finds it right after the editor. */
export function UseSuggestion({
  suggestion,
  shown,
  accept,
}: {
  suggestion: NextPrompt | undefined
  /** Nothing is written; else the suggestion isn't on screen either. */
  shown: boolean
  accept: (text: string) => void
}) {
  if (!suggestion || !shown) return null
  return (
    <Pressable
      tabIndex={-1}
      className="sr-only"
      onClick={() => accept(suggestion.text)}
    >
      Use suggested prompt
    </Pressable>
  )
}
