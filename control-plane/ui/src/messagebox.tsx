/**
 * The Message box of an agent's detail (empresa §1.8): eyebrow with "Open chat", a field, a send button,
 * and what happened. Only for agents that take messages (capability `message`, a terminal agent too).
 *
 * `<MessageBox host activityId name openLabel note onOpen />`
 * - `name`: the agent's label, for "Message Agent session…".
 * - `onOpen`, `openLabel`, `note`: where the conversation is (`messageBoxCopy`): the agent's chat, or a terminal agent's pane.
 * The text goes through the gateway: `commands::preview {action: "message"}` then `commands::execute`.
 */

import { Eyebrow, Input, StatusPanel } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { LoaderCircle, Send } from '@iii-workers/icons'
import { useState } from 'react'
import { sendMessage } from './api-company'
import { messageRefusal } from './company'
import { Button, IconButton } from './held'
import type { Host } from '@iii-dev/console-ui'

type Phase = { kind: 'rest' } | { kind: 'sending' } | { kind: 'sent' } | { kind: 'refused'; headline: string; detail: string }

export function MessageBox({ host, activityId, name, openLabel, note, onOpen }: { host: Host; activityId: string; name: string; openLabel: string; note: string; onOpen?: () => void }) {
  const [text, setText] = useState('')
  const [phase, setPhase] = useState<Phase>({ kind: 'rest' })
  const sending = phase.kind === 'sending'

  const send = async () => {
    const value = text.trim()
    if (!value || sending) return
    setPhase({ kind: 'sending' })
    try {
      const command = await sendMessage(host.iii, activityId, value)
      const result = command.results?.[0]
      if (command.status === 'completed' || result?.status === 'completed') {
        setText('')
        setPhase({ kind: 'sent' })
      } else {
        setPhase({ kind: 'refused', ...messageRefusal(result?.reason ?? command.status, result?.message ?? '') })
      }
    } catch (cause) {
      setPhase({ kind: 'refused', ...messageRefusal(errorCode(cause) ?? null, errorMessage(cause)) })
    }
  }

  return (
    <section className="cp-co-msg" aria-label="Message">
      <div className="cp-ui-hrow">
        <Eyebrow>Message</Eyebrow>
        {onOpen && (
          <Button variant="ghost" size="sm" className="cp-ui-sp" onClick={onOpen}>
            {openLabel}
          </Button>
        )}
      </div>
      <form
        className="cp-co-msg-row"
        onSubmit={(event) => {
          event.preventDefault()
          void send()
        }}
      >
        <Input value={text} onChange={setText} disabled={sending} aria-label={`Message ${name}`} placeholder={`Message ${name}…`} />
        <IconButton acts label={sending ? 'Sending' : 'Send message'} size="sm" variant="ghost" type="submit" disabled={!text.trim() || sending}>
          {sending ? <LoaderCircle size={16} className="iii-ui-spin" /> : <Send size={16} />}
        </IconButton>
      </form>
      {phase.kind === 'sent' ? (
        <span className="cp-co-sent" role="status">
          Sent · it reads it at its next step
        </span>
      ) : (
        <p className="cp-ui-desc">{note}</p>
      )}
      {phase.kind === 'refused' && (
        <StatusPanel
          variant="alert"
          headline={phase.headline}
          detail={phase.detail}
          action={
            <Button acts size="sm" variant="secondary" onClick={() => void send()}>
              Try again
            </Button>
          }
        />
      )}
    </section>
  )
}
