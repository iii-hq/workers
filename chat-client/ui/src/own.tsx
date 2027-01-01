/** The person's own row under the list: what others see of them, and what they want to be told of. */

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  ListItem,
} from '@iii-dev/console-ui'
import { Bell, Laptop, Moon, SlidersHorizontal } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import type { AboutPerson, Moment, Person } from './api'
import { Glyph } from './custom'
import { Smile } from './icons'
import { useChat } from './model'
import { PresentFace } from './presence'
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

/** Closer to the window's edge the menu would turn to the row's other end. The kit takes it, its types do not say so. */
const INSET = { alignOffset: 4 }

export function OwnRow({ me }: { me: Person }) {
  const { model, status, show, act } = useScreen()
  const away = useChat(model, (s) => s.prefs?.away ?? false)
  const known = status.can.people
  const about = useAbout(me.paused || me.status ? me : undefined)
  const [dialog, setDialog] = useState<'status' | 'pause' | null>(null)
  const pause = (until: number) => model.setPrefs({ paused_until: until })
  const paused = me.paused ? `Paused${about?.paused_until ? ` until ${about.paused_until}` : ''}` : null
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <ListItem
            description={
              me.status ? (
                <span className="tc-own__status">
                  <span aria-hidden>
                    <Glyph emoji={me.status.emoji} />
                  </span>{' '}
                  {me.status.text}
                </span>
              ) : (
                (paused ?? (known ? (me.active_now ? 'Active' : 'Away') : status.machine))
              )
            }
            label={me.display_name}
            leading={<PresentFace person={me} />}
            title="Status, notifications and preferences"
            trailing={me.status && paused ? <Moon aria-label={paused} size={16} /> : null}
          />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="tc-menu" side="top" {...INSET}>
          {me.paused ? (
            <DropdownMenuItem onClick={() => void act(() => pause(0))}>
              <Bell size={16} /> Resume notifications
            </DropdownMenuItem>
          ) : null}
          {known ? (
            <DropdownMenuItem onClick={() => setDialog('status')}>
              <Smile size={16} /> Set a status…
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuSub>
            <DropdownMenuSubTrigger>
              <Moon size={16} /> Pause notifications
            </DropdownMenuSubTrigger>
            <DropdownMenuSubContent className="tc-menu tc-menu--sub">
              <WhenItems
                onChoose={(moment) => moment && void act(() => pause(moment.at))}
                onPick={() => setDialog('pause')}
                purpose="pause"
              />
            </DropdownMenuSubContent>
          </DropdownMenuSub>
          {known ? (
            <DropdownMenuItem onClick={() => void act(() => model.setPrefs({ away: !away }))}>
              <span aria-hidden className="tc-menu__away" data-is={away ? 'active' : undefined} /> Show me as{' '}
              {away ? 'active' : 'away'}
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuSeparator />
          <DropdownMenuItem onClick={() => show({ is: 'preferences' })}>
            <SlidersHorizontal size={16} /> Preferences
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => show({ is: 'machines' })}>
            <Laptop size={16} /> Your machines
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {dialog === 'status' ? (
        <SetStatus onClose={() => setDialog(null)} status={me.status} until={about?.status_until ?? null} />
      ) : null}
      {dialog === 'pause' ? (
        <PickTime
          busyButton="Pausing…"
          button="Pause"
          note={known ? 'Others see a small moon beside your name.' : undefined}
          onChoose={(moment: Moment) => pause(moment.at)}
          onClose={() => setDialog(null)}
          purpose="pause"
          says={(words) => `Notices come again ${words}.`}
          title="Pause notifications"
        />
      ) : null}
    </>
  )
}
