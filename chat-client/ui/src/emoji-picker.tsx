import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Popover,
  PopoverContent,
  PopoverTrigger,
  SearchField,
} from '@iii-dev/console-ui'
import { Plus, Trash2 } from '@iii-workers/icons'
import { type ReactElement, useMemo, useState } from 'react'
import { AddEmoji } from './add-emoji'
import type { TeamEmoji } from './api'
import { Custom, useTeamEmoji } from './custom'
import { findEmoji, findTeamEmoji, QUICK } from './emoji'
import { PanelTabs } from './panels/panel'
import { useScreen } from './screen'

const TABS = [
  { id: 'emoji', label: 'Emoji' },
  { id: 'team', label: 'Team' },
] as const

export function EmojiPicker({
  trigger,
  onPick,
  onOpenChange,
  open: held,
  align = 'end',
}: {
  trigger: ReactElement
  /** The emoji as it is written: one of the team's is `:name:`. */
  onPick: (emoji: string) => void
  onOpenChange?: (open: boolean) => void
  /** For who keeps it open or closed from outside. */
  open?: boolean
  align?: 'start' | 'end'
}) {
  const { status, act, model, outside } = useScreen()
  const team = useTeamEmoji()
  const [own, setOpenState] = useState(false)
  const open = held ?? own
  const [query, setQuery] = useState('')
  const [tab, setTab] = useState<'emoji' | 'team'>('emoji')
  const [adding, setAdding] = useState(false)
  const found = useMemo(() => findEmoji(query), [query])
  const ours = useMemo(() => findTeamEmoji(team, query), [team, query])
  // What the team has is shown also when its server takes no new ones any more.
  const hasTeam = status.can.emoji || team.length > 0
  // Whoever looks for one does not care on which side it is.
  const showsTeam = hasTeam && (query ? ours.length > 0 : tab === 'team')
  const showsOthers = query ? found.length > 0 : !showsTeam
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
    <>
      <Popover onOpenChange={setOpen} open={open}>
        <PopoverTrigger render={trigger} />
        <PopoverContent align={align} className="tc-emoji" side="top">
          {hasTeam ? <PanelTabs onChange={setTab} tabs={TABS} value={tab} /> : null}
          <SearchField
            aria-label="Search emoji"
            autoFocus
            onChange={setQuery}
            onKeyDown={(e) => {
              const first = ours[0] ? `:${ours[0].name}:` : found[0]?.emoji
              if (e.key === 'Enter' && query && first) {
                e.preventDefault()
                pick(first)
              }
            }}
            placeholder="Search emoji"
            value={query}
          />
          {showsTeam && ours.length > 0 ? (
            <div className="tc-emoji__grid">
              {ours.map((emoji) => (
                <TeamChoice
                  emoji={emoji}
                  key={emoji.name}
                  onPick={pick}
                  onRemove={() => void act(() => model.call('emoji::remove', { name: emoji.name }))}
                />
              ))}
            </div>
          ) : null}
          {showsOthers ? (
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
          ) : null}
          {query && !showsTeam && !showsOthers ? <p className="tc-emoji__none">No emoji for “{query}”</p> : null}
          {showsTeam && ours.length === 0 ? (
            <p className="tc-emoji__none">The team has no emoji of its own yet.</p>
          ) : null}
          {tab === 'team' && !query && status.can.emoji && !outside ? (
            <div className="tc-emoji__foot">
              <Button
                onClick={() => {
                  setOpen(false)
                  setAdding(true)
                }}
                size="sm"
                type="button"
                variant="secondary"
              >
                <Plus size={16} /> Add emoji
              </Button>
            </div>
          ) : null}
        </PopoverContent>
      </Popover>
      {adding ? <AddEmoji onClose={() => setAdding(false)} /> : null}
    </>
  )
}

function Choice({ emoji, words, onPick }: { emoji: string; words: string; onPick: (emoji: string) => void }) {
  return (
    <button aria-label={words} className="tc-emoji__one" onClick={() => onPick(emoji)} title={words} type="button">
      {emoji}
    </button>
  )
}

/** One of the team's. The right button, or its key, offers to take away what this person may. */
function TeamChoice({
  emoji,
  onPick,
  onRemove,
}: {
  emoji: TeamEmoji
  onPick: (emoji: string) => void
  onRemove: () => void
}) {
  const [menu, setMenu] = useState(false)
  const name = `:${emoji.name}:`
  const title = emoji.mine ? `${name}, added by you` : `${name}, added by ${emoji.person.display_name}`
  const one = (
    <button
      aria-label={name}
      className="tc-emoji__one"
      onClick={() => onPick(name)}
      onContextMenu={(e) => {
        if (!emoji.can_remove) return
        e.preventDefault()
        setMenu(true)
      }}
      title={title}
      type="button"
    >
      <Custom emoji={emoji} size={24} />
    </button>
  )
  if (!emoji.can_remove) return one
  return (
    <span className="tc-emoji__own">
      {one}
      <DropdownMenu onOpenChange={setMenu} open={menu}>
        <DropdownMenuTrigger aria-hidden className="tc-emoji__menu" tabIndex={-1} />
        <DropdownMenuContent align="start" className="tc-menu--sub">
          <DropdownMenuItem onSelect={onRemove}>
            <Trash2 size={16} /> Remove {name}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </span>
  )
}
