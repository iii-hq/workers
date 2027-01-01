/** What a channel is for, beside its name: somebody's words, with their links and marks, on one line. */

import { useEffect, useRef, useState } from 'react'
import { Line } from './rich'
import { useScreen } from './screen'
import { wordsOf } from './telling'

/** A narrower place has room for a letter or two, which say nothing. The details have all of it. */
const SOME_WORDS = 120

export function Topic({ text, onOpen }: { text: string; onOpen: () => void }) {
  const { people } = useScreen()
  const place = useRef<HTMLSpanElement>(null)
  const [room, setRoom] = useState(true)
  useEffect(() => {
    const element = place.current
    if (!element) return
    // As wide as what the name leaves, whatever stands in it.
    const watch = new ResizeObserver(() => setRoom(element.clientWidth >= SOME_WORDS))
    watch.observe(element)
    return () => watch.disconnect()
  }, [])
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the name beside it is the button for the keyboard
    // biome-ignore lint/a11y/useKeyWithClickEvents: as above
    <span
      className="tc-bar__topic"
      dir="auto"
      onClick={(e) => (e.target as Element).closest('a, button') === null && onOpen()}
      ref={place}
      title={wordsOf({ text, files: [] }, people)}
    >
      {room ? <Line text={text.replace(/\s+/g, ' ')} /> : null}
    </span>
  )
}
