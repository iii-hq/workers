/**
 * What a person should know before they pick an effort level, where its name
 * and the model's own words don't say it. OpenAI's `persistent` is not more
 * thinking: Codex keeps one turn open and goes on by itself.
 */
const NOTES = new Map([
  [
    'persistent',
    'Works by itself for hours or days. Can use a lot of your limit.',
  ],
])

export const levelNote = (level: string): string | undefined => NOTES.get(level)

/**
 * Whether another chat may take the level over from what was used last. One
 * with a note is picked for that one chat, never found switched on.
 */
export const isTakenOver = (level: string): boolean => !NOTES.has(level)
