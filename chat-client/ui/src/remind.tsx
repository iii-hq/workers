/** "Remind me", of a message or of something in Later: a submenu, and a dialog for any other time. */

import {
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@iii-dev/console-ui'
import { Clock } from '@iii-workers/icons'
import type { Moment } from './api'
import { useScreen } from './screen'
import { PickTime, WhenItems } from './when'

/** What to be reminded of: a message, or a reminder with words of its own. */
export type About = { message: string } | { id: string; text: string; conversation?: string }

/** `at`: when the person is reminded of it now, if they are. */
export function RemindMenu({ about, at }: { about: About; at: number | null }) {
  const { model, act, ask } = useScreen()
  const id = 'message' in about ? about.message : about.id
  const set = (moment: Moment) => model.call('reminder::add', { ...about, at: moment.at })
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>
        <Clock size={16} /> Remind me
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="tc-menu tc-menu--sub">
        <WhenItems
          onChoose={(moment) => moment && void act(() => set(moment))}
          onPick={() =>
            ask(
              <PickTime
                button="Remind me"
                busyButton="Setting…"
                from={at && at > Date.now() ? at : null}
                onChoose={set}
                onClose={() => ask(null)}
                purpose="remind"
                says={(words) => `You are reminded ${words}.`}
                title="Remind me"
              />,
            )
          }
          purpose="remind"
        />
        {at ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onClick={() => void act(() => model.call('reminder::done', { id, remove: true }))}>
              Remove the reminder
            </DropdownMenuItem>
          </>
        ) : null}
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}
