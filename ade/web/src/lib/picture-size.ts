import { isShown } from './is-shown'

/** Sizes of pictures drawn before, by address, so that a row drawn again
 *  keeps exactly their room. Of this page only: a reload finds the browser's
 *  cache warm and learns them again. */
export interface PictureSize {
  width: number
  height: number
}

const MOST_KNOWN = 500
const known = new Map<string, PictureSize>()

export function knownPictureSize(src: string): PictureSize | undefined {
  return known.get(src)
}

/** The size of a loaded picture; undefined for one that has none (some SVGs). */
export function learnPictureSize(
  src: string,
  { naturalWidth: width, naturalHeight: height }: HTMLImageElement,
): PictureSize | undefined {
  if (!width || !height) return undefined
  known.delete(src)
  known.set(src, { width, height })
  if (known.size > MOST_KNOWN) {
    known.delete(known.keys().next().value as string)
  }
  return { width, height }
}

/** The message a picture is in: the list corrects for one that is above the
 *  view, not for one somebody still reads the rest of. */
const messageOf = (picture: HTMLElement): Element =>
  picture.closest('.chat-message-stack > [data-message-row]') ?? picture

/**
 * Whether taking its real size now would move text somebody reads: the list
 * stands still (nobody follows its end), and what comes after the picture in
 * its message is on screen, also when the picture itself is above. A chat that is still opening, or on its way to the
 * place it was left at, has nobody reading yet: it needs the real sizes.
 */
export function wouldMoveText(picture: HTMLElement): boolean {
  const list = picture.closest<HTMLElement>('[data-message-list]')
  if (list?.dataset.tailScroll !== 'paused') return false
  const { transcriptOpening, transcriptArriving } = list.dataset
  if ((transcriptOpening ?? transcriptArriving) !== undefined) return false
  const view = list.getBoundingClientRect()
  return (
    picture.getBoundingClientRect().bottom < view.bottom &&
    messageOf(picture).getBoundingClientRect().bottom > view.top
  )
}

/** Calls back when the picture's whole message has left the view, where its
 *  size may change. A pane that is hidden meanwhile shows it again. */
export function onceOutOfView(
  picture: HTMLElement,
  callback: () => void,
): () => void {
  if (typeof IntersectionObserver === 'undefined') return () => {}
  const observer = new IntersectionObserver(([entry]) => {
    if (entry && !entry.isIntersecting && isShown(picture)) callback()
  })
  observer.observe(messageOf(picture))
  return () => observer.disconnect()
}
