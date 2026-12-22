/** Things a person does from more than one page. */

import { iii } from '@iii-dev/native-ui'
import { computer } from '../api'
import { desktopOf, nameFor, refresh, select, selected } from '../state'
import { readable } from '../words'

/** The full-screen page where the person's taps and keys go to the desktop. */
export function openControl(session: string): void {
  void iii.nav.push('control', { session })
}

export async function closeDesktop(session: string): Promise<void> {
  const d = desktopOf(session)
  if (!d) return
  const sandbox = d.endpoint.startsWith('sandbox:')
  const ok = await iii.ui.confirm({
    title: `Close ${nameFor(session)}?`,
    message: sandbox
      ? 'The sandbox is deleted, with everything open or saved on it.'
      : 'Agents stop using it until it is opened again. What is open on it stays open.',
    confirm: sandbox ? 'Delete the sandbox' : 'Close',
    destructive: true,
  })
  if (!ok) return
  try {
    await computer.stop(session)
    if (selected() === session) select(null)
    await refresh()
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
  }
}
