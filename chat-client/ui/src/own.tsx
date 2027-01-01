/** What a press on the team's name opens: what others see of the person, what they are told of, and how the list is shown. */

import {
  DropdownMenuCheckboxItem,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
} from '@iii-dev/console-ui'
import {
  Bell,
  Folder,
  Hash,
  Inbox,
  Laptop,
  ListFilter,
  Moon,
  PanelLeftClose,
  Settings,
  SlidersHorizontal,
  Users,
} from '@iii-workers/icons'
import { type ComponentProps, type ReactNode, useEffect, useState } from 'react'
import type { AboutPerson, Moment, Person } from './api'
import { Glyph } from './custom'
import { Smile } from './icons'
import { setListOptions, useListOptions } from './list-options'
import type { ListOptions } from './lists'
import { Menu, SubMenu } from './menu'
import { useChat } from './model'
import { useScreen } from './screen'
import { SetStatus } from './status-dialog'
import { PickTime, usePlace, WhenItems } from './when'

/** What is said of somebody in words, again when they change and as the time goes by. */
export function useAbout(person: Person | undefined): AboutPerson | null {
  const { model } = useScreen()
  const { zone, hour12 } = usePlace()
  const [about, setAbout] = useState<AboutPerson | null>(null)
  const name = person?.name
  // biome-ignore lint/correctness/useExhaustiveDependencies: whatever changed of them can change the words
  useEffect(() => {
    if (!name) return
    let here = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const read = () => {
      model.call<AboutPerson>('person::get', { person: name, zone, hour12 }).then(
        (found) => here && setAbout(found),
        () => {},
      )
      // As the minute turns, and not somewhere in it.
      timer = setTimeout(read, 60_000 - (Date.now() % 60_000) + 50)
    }
    read()
    return () => {
      here = false
      clearTimeout(timer)
    }
  }, [model, name, person, zone, hour12])
  return name ? about : null
}

/** The settings of the worker are a page of the ADE. */
const SETTINGS = '#/configuration/workers/chat-client'

/** Whether the list can be put away, and what does it. */
interface Hiding {
  onHide?: () => void
}

function OwnItems({ away, onAsk }: { away: boolean; onAsk: (what: 'status' | 'pause') => void }) {
  const { model, status, me, act } = useScreen()
  const known = status.can.people
  const pause = (until: number) => model.setPrefs({ paused_until: until })
  return (
    <>
      {me?.paused ? (
        <DropdownMenuItem onClick={() => void act(() => pause(0))}>
          <Bell size={18} /> Resume notifications
        </DropdownMenuItem>
      ) : null}
      {known ? (
        <DropdownMenuItem onClick={() => onAsk('status')}>
          <Smile size={18} /> Set a status…
        </DropdownMenuItem>
      ) : null}
      <DropdownMenuSub>
        <DropdownMenuSubTrigger>
          <Moon size={18} /> Pause notifications
        </DropdownMenuSubTrigger>
        <SubMenu>
          <WhenItems
            onChoose={(moment) => moment && void act(() => pause(moment.at))}
            onPick={() => onAsk('pause')}
            purpose="pause"
          />
        </SubMenu>
      </DropdownMenuSub>
      {known ? (
        <DropdownMenuItem onClick={() => void act(() => model.setPrefs({ away: !away }))}>
          <span aria-hidden className="tc-menu__away" data-is={away ? 'active' : undefined} /> Show me as{' '}
          {away ? 'active' : 'away'}
        </DropdownMenuItem>
      ) : null}
      <DropdownMenuSeparator />
    </>
  )
}

function Items({
  away,
  onAsk,
  onHide,
  ...menu
}: Hiding & { away: boolean; onAsk: (what: 'status' | 'pause') => void } & ComponentProps<typeof Menu>) {
  const { status, show, create, narrow, outside, letIn } = useScreen()
  const { show: which, sort } = useListOptions()
  return (
    <Menu align="start" className="tc-menu--list" sideOffset={24} {...menu}>
      {status.team?.host ? (
        <DropdownMenuGroup>
          <DropdownMenuLabel>{status.team.host}'s team</DropdownMenuLabel>
        </DropdownMenuGroup>
      ) : null}
      {outside ? (
        <>
          <DropdownMenuItem onClick={letIn}>
            <Laptop size={18} /> Let this machine in
          </DropdownMenuItem>
          <DropdownMenuSeparator />
        </>
      ) : (
        <OwnItems away={away} onAsk={onAsk} />
      )}
      <DropdownMenuItem onClick={() => show({ is: 'team' })}>
        <Users size={18} /> People
      </DropdownMenuItem>
      {narrow ? (
        <DropdownMenuItem onClick={() => show({ is: 'browse' })}>
          <Folder size={18} /> Browse channels
        </DropdownMenuItem>
      ) : null}
      {narrow && !outside ? (
        <DropdownMenuItem onClick={() => create('channel')}>
          <Hash size={18} /> New channel
        </DropdownMenuItem>
      ) : null}
      {outside ? null : (
        <>
          <DropdownMenuItem onClick={() => show({ is: 'machines' })}>
            <Laptop size={18} /> Your machines
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => show({ is: 'preferences' })}>
            <SlidersHorizontal size={18} /> Preferences
          </DropdownMenuItem>
        </>
      )}
      <DropdownMenuItem
        onClick={() => {
          window.location.hash = SETTINGS
        }}
      >
        <Settings size={18} /> Settings
      </DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuCheckboxItem
        checked={which === 'unread'}
        closeOnClick
        onCheckedChange={(only) => setListOptions({ show: only ? 'unread' : 'all' })}
      >
        <Inbox size={18} /> Unread only
      </DropdownMenuCheckboxItem>
      <DropdownMenuSub>
        <DropdownMenuSubTrigger>
          <ListFilter size={18} /> Sort the list
        </DropdownMenuSubTrigger>
        <SubMenu>
          <DropdownMenuRadioGroup
            onValueChange={(next) => setListOptions({ sort: next as ListOptions['sort'] })}
            value={sort}
          >
            <DropdownMenuRadioItem closeOnClick value="recent">
              Recent
            </DropdownMenuRadioItem>
            <DropdownMenuRadioItem closeOnClick value="name">
              By name
            </DropdownMenuRadioItem>
          </DropdownMenuRadioGroup>
        </SubMenu>
      </DropdownMenuSub>
      {onHide ? (
        <DropdownMenuItem onClick={onHide}>
          <PanelLeftClose size={18} /> Hide the list
        </DropdownMenuItem>
      ) : null}
    </Menu>
  )
}

/** For the header of the list: the line under the team's name, the menu, and the dialogs it opens, to be drawn beside. */
export function useTeamMenu({ onHide }: Hiding): {
  sub: ReactNode
  items: ReactNode
  /** The same menu, beside the narrow column that is left of a list that was put away. */
  beside: ReactNode
  dialogs: ReactNode
} {
  const { model, status, me, outside } = useScreen()
  const away = useChat(model, (s) => s.prefs?.away ?? false)
  const known = status.can.people
  const about = useAbout(!outside && (me?.paused || me?.status) ? me : undefined)
  const [dialog, setDialog] = useState<'status' | 'pause' | null>(null)
  const name = me?.display_name ?? status.me?.display_name
  const from = [name, status.machine && `from ${status.machine}`].filter(Boolean).join(', ')
  const paused = me?.paused ? `Paused${about?.paused_until ? ` until ${about.paused_until}` : ''}` : null
  return {
    sub:
      outside || !me ? (
        from
      ) : me.status ? (
        <>
          {paused ? <Moon aria-label={paused} size={16} /> : null}
          <span aria-hidden>
            <Glyph emoji={me.status.emoji} />
          </span>{' '}
          {me.status.text}
        </>
      ) : paused ? (
        <>
          <Moon aria-hidden size={16} /> {paused}
        </>
      ) : known && away ? (
        `${name}, away`
      ) : (
        from
      ),
    items: <Items away={away} onAsk={setDialog} onHide={onHide} />,
    beside: <Items away={away} onAsk={setDialog} side="right" sideOffset={8} />,
    dialogs: (
      <>
        {dialog === 'status' && me ? (
          <SetStatus onClose={() => setDialog(null)} status={me.status} until={about?.status_until ?? null} />
        ) : null}
        {dialog === 'pause' ? (
          <PickTime
            busyButton="Pausing…"
            button="Pause"
            note={known ? 'Others see a small moon beside your name.' : undefined}
            onChoose={(moment: Moment) => model.setPrefs({ paused_until: moment.at })}
            onClose={() => setDialog(null)}
            purpose="pause"
            says={(words) => `Notices come again ${words}.`}
            title="Pause notifications"
          />
        ) : null}
      </>
    ),
  }
}
