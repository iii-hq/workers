/** A reminder that is due while the app is open. What was missed stands in Later. */
import { iii } from '@iii-dev/native-ui'
import { laterPlace, laterWords } from '../../ui/src/telling'
import { type ChatEvent, hear, type LaterItem } from './api'
import { showAt } from './links'

async function tell(it: LaterItem) {
  const words = laterWords(it)
  const short = words.length > 80 ? `${words.slice(0, 79).trimEnd()}…` : words
  const who = it.person ? `${it.person.display_name}, ${laterPlace(it)}: ` : ''
  if (!(await iii.ui.toast(`Reminder. ${who}${short}`, { action: 'Open' }))) return
  const { message: m } = it
  if (m) showAt({ conversation: m.conversation, message: m.id, thread: m.thread })
  else void iii.nav.push('later')
}

/** From when the app begins to listen. */
export const tellReminders = () =>
  hear((event: ChatEvent) => {
    if (event.type === 'reminded' && iii.env.visible) void tell(event.item)
  })
