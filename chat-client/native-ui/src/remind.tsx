/** "Remind me", of a message or of something in Later: the usual moments in a Sheet, any other on a page. */
import { Column, createSignal, iii, type JSX, Sheet, Text } from '@iii-dev/native-ui'
import { bringBack } from '../../ui/src/telling'
import type { LaterItem, Moment } from './api'
import { act, call } from './api'
import { pickTime, WhenChips } from './when'

/** The Sheet, and what opens it. */
export function useRemind(): { remind: (it: LaterItem, subject: string) => void; sheet: () => JSX.Element } {
  const [of, setOf] = createSignal<{ it: LaterItem; subject: string } | null>(null)
  const set = (it: LaterItem, moment: Moment) =>
    act(async () => {
      const { id, text, conversation } = it
      const about = text === null ? { message: id } : { id, text, ...(conversation ? { conversation } : {}) }
      await call('reminder::add', { ...about, at: moment.at })
      if (!(await iii.ui.toast(`You are reminded ${moment.words}`, { action: 'Undo' }))) return
      if (it.reminder === null) await call('reminder::done', { id, remove: true })
      else for (const { name, payload } of bringBack({ ...it, saved: null })) await call(name, payload)
    })
  const choose = (moment: Moment | null) => {
    const now = of()
    setOf(null)
    if (now && moment) void set(now.it, moment)
  }
  const pick = async () => {
    const now = of()
    setOf(null)
    if (!now) return
    const moment = await pickTime({
      title: 'Remind me',
      subject: now.subject,
      button: 'Remind me',
      says: 'You are reminded {when}.',
      purpose: 'remind',
    })
    if (moment) await set(now.it, moment)
  }
  return {
    remind: (it, subject) => setOf({ it, subject }),
    sheet: () => (
      <Sheet testTag="remind" open={of() !== null} title="Remind me" onDismiss={() => setOf(null)}>
        <Column gap={8}>
          <Text role="small" tone="muted" maxLines={2} text={of()?.subject ?? ''} />
          <WhenChips purpose="remind" onChoose={choose} onPick={() => void pick()} />
        </Column>
      </Sheet>
    ),
  }
}
