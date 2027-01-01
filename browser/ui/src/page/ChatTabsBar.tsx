/**
 * What the page says about whose tabs it shows: the switch between the
 * chat's own tabs and all of them, the line over a tab that is not the
 * chat's, and the words of the empty page.
 */

import { Badge, Button, StatusPanel } from '@iii-dev/console-ui'
import { type ChatTabs, UNKNOWN_CHAT } from './chat-tabs'

type Shown = Pick<ChatTabs<never>, 'view' | 'ownCount' | 'otherCount' | 'unknownCount'>

/** At the strip's end. Absent while every tab is the chat's own. */
export function AllTabsSwitch({
  view,
  ownCount,
  otherCount,
  unknownCount,
  onShowAll,
}: Shown & { onShowAll: (all: boolean) => void }) {
  if (otherCount === 0) return null
  const all = view === 'all'
  return (
    <Button
      variant="ghost"
      size="sm"
      className="br-ui-all-tabs"
      title={
        all
          ? 'Back to the tabs of this chat'
          : unknownCount > 0
            ? `${otherCount} more. Not known yet for ${unknownCount}: which chat it is from`
            : `${otherCount} more, from other chats or opened outside one`
      }
      onClick={() => onShowAll(!all)}
    >
      {all ? 'This chat' : 'All tabs'}
      <Badge>{all ? ownCount : ownCount + otherCount}</Badge>
    </Button>
  )
}

/** Over a tab that is not this chat's, for as long as it is on screen. */
export function ElsewhereBar({ note, onBack }: { note: string; onBack: () => void }) {
  return (
    <div className="br-ui-elsewhere" role="status">
      <StatusPanel
        variant="info"
        headline={note}
        action={
          <Button variant="ghost" size="sm" onClick={onBack}>
            Back to this chat
          </Button>
        }
      />
    </div>
  )
}

/** Title and body of the page while no tab is on screen. */
export function emptyWords(
  chat: string | null,
  { view, unknownCount }: Pick<Shown, 'view' | 'unknownCount'>,
) {
  if (chat === null)
    return {
      title: 'No open tabs',
      body: 'Tabs agents open appear here live.',
    }
  if (chat === UNKNOWN_CHAT)
    return {
      title: 'The chat beside this page is still loading',
      body: 'Its tabs appear here once it is known.',
    }
  if (unknownCount > 0)
    return {
      title: 'Some tabs may be from this chat',
      body: `Which chat ${unknownCount === 1 ? 'one open tab is' : `${unknownCount} open tabs are`} from is not known yet. This page asks again by itself. ${view === 'all' ? 'They are among the tabs above.' : '"All tabs" shows them.'}`,
    }
  return {
    title: 'No tabs in this chat',
    body:
      view === 'all'
        ? 'The tabs above are not from this chat. Pick one to look at it.'
        : "Tabs this chat's agent opens appear here live.",
  }
}
