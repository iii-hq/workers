import { MOST_THEMES, type NotKept } from './library'

/** Why a theme wasn't kept, in words. */
export const WHY: Record<NotKept, string> = {
  'no room': 'The browser has no room for it.',
  'too many': `${MOST_THEMES} themes is the most.`,
  'not reached': 'The server didn’t take it. Try again in a moment.',
}
