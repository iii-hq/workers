import { useState } from 'react'
import type { NextPrompt } from '@/hooks/use-next-prompt'

/**
 * Whether the box keeps the room a suggestion takes in a narrow composer
 * (conversation-design.css): while it is drawn, and while the person types
 * over it, or the box would shrink under the first letter. One that comes
 * when something is written already never makes the box grow.
 */
export function useSuggestionRoom(
  suggestion: NextPrompt | undefined,
  /** Nothing is written or attached, so the suggestion is on screen. */
  empty: boolean,
): boolean {
  const [drawn, setDrawn] = useState<NextPrompt>()
  if (suggestion && empty && drawn !== suggestion) setDrawn(suggestion)
  return suggestion !== undefined && (empty || drawn === suggestion)
}
