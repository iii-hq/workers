import {
  type ComponentProps,
  type RefObject,
  useEffect,
  useLayoutEffect,
} from 'react'
import { ChatFindBar } from './ChatFindBar'
import { entriesInView } from './spots'
import { useChatFind } from './use-chat-find'
import type { FindInChat } from './use-find-in-chat'
import { useFindMarks } from './use-find-marks'

/** The search itself: what it counts, and its bar. */
export function ChatFind({
  asked,
  onFound,
  viewRef,
  onEscape,
  ...chat
}: Omit<Parameters<typeof useChatFind>[0], 'inView'> &
  Pick<ComponentProps<typeof ChatFindBar>, 'onEscape'> & {
    asked: FindInChat['asked']
    onFound: FindInChat['onFound']
    viewRef: RefObject<HTMLElement | null>
  }) {
  const find = useChatFind({
    ...chat,
    inView: () => entriesInView(viewRef.current),
  })
  const { open, marks } = find
  // biome-ignore lint/correctness/useExhaustiveDependencies: once for each time it was asked for.
  useLayoutEffect(() => {
    if (asked?.hit) find.showAt(asked.hit)
    else if (asked) find.show()
  }, [asked])
  useLayoutEffect(() => {
    onFound({ open, marks })
  }, [open, marks, onFound])
  useEffect(() => () => onFound({ open: false, marks: null }), [onFound])
  return open ? (
    <ChatFindBar find={find} listRef={viewRef} onEscape={onEscape} />
  ) : null
}

/** What the search does in the message list. */
export function FindInList(list: Parameters<typeof useFindMarks>[0]) {
  useFindMarks(list)
  return null
}
