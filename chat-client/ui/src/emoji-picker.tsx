import { Popover, PopoverContent, PopoverTrigger, SearchField } from '@iii-dev/console-ui'
import { type ReactElement, useMemo, useState } from 'react'
import { findEmoji, QUICK } from './emoji'

export function EmojiPicker({
  trigger,
  onPick,
  onOpenChange,
  open: held,
  align = 'end',
}: {
  trigger: ReactElement
  onPick: (emoji: string) => void
  onOpenChange?: (open: boolean) => void
  /** For who keeps it open or closed from outside. */
  open?: boolean
  align?: 'start' | 'end'
}) {
  const [own, setOpenState] = useState(false)
  const open = held ?? own
  const [query, setQuery] = useState('')
  const found = useMemo(() => findEmoji(query), [query])
  const setOpen = (next: boolean) => {
    setOpenState(next)
    setQuery('')
    onOpenChange?.(next)
  }
  const pick = (emoji: string) => {
    onPick(emoji)
    setOpen(false)
  }
  return (
    <Popover onOpenChange={setOpen} open={open}>
      <PopoverTrigger render={trigger} />
      <PopoverContent align={align} className="tc-emoji" side="top">
        <SearchField
          aria-label="Search emoji"
          autoFocus
          onChange={setQuery}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && found[0]) {
              e.preventDefault()
              pick(found[0].emoji)
            }
          }}
          placeholder="Search emoji"
          value={query}
        />
        <div className="tc-emoji__grid">
          {query
            ? null
            : QUICK.map((emoji) => <Choice emoji={emoji} key={`quick-${emoji}`} onPick={pick} words={emoji} />)}
          {found.map((e) =>
            !query && QUICK.includes(e.emoji) ? null : (
              <Choice emoji={e.emoji} key={e.emoji} onPick={pick} words={e.words} />
            ),
          )}
        </div>
        {found.length === 0 ? <p className="tc-emoji__none">No emoji for “{query}”</p> : null}
      </PopoverContent>
    </Popover>
  )
}

function Choice({ emoji, words, onPick }: { emoji: string; words: string; onPick: (emoji: string) => void }) {
  return (
    <button aria-label={words} className="tc-emoji__one" onClick={() => onPick(emoji)} title={words} type="button">
      {emoji}
    </button>
  )
}
