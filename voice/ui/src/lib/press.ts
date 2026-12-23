/**
 * How long a press on the mic must last to count as push-to-talk. The mic
 * starts once it is held past its threshold (400 ms); a release within this
 * long after that is a slow tap, not push-to-talk: dictation keeps
 * listening. Without it a deliberate half-second tap started and stopped at
 * once, recorded nothing, and the person had to tap again.
 */
export const MIN_PUSH_TO_TALK_MS = 600

/** Whether releasing a press held for `heldMs` past the threshold ends push-to-talk. */
export function releaseEndsPushToTalk(heldMs: number): boolean {
  return heldMs >= MIN_PUSH_TO_TALK_MS
}
