import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { sendLines } from './model'
import { Summary } from './parts'
import type { Sends } from './types'

/** What a sending changes and what can be taken back, in sight; where it goes and its message, on request. */
export function SendsView({ sends }: { sends: Sends }) {
  return (
    <div className="iii-cloud-sends">
      <ul>
        {sendLines(sends).map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
      <p>{sends.undo}</p>
      <details>
        <Summary>Details</Summary>
        <dl>
          <dt>Repository</dt>
          <dd>{sends.repository}</dd>
          <dt>Branch</dt>
          <dd>{sends.branch}</dd>
          {sends.message && (
            <>
              <dt>Commit message</dt>
              <dd>{sends.message}</dd>
            </>
          )}
        </dl>
      </details>
    </div>
  )
}

/** Which held call it is: the console's chat says it on the message, beside what its types tell a worker. */
type Held = FunctionCallMessage & { sessionId?: string; functionCallId?: string; pendingAt?: number }

/** A sending that waits for the person's OK, in the full chat: what the machine wrote of it for them. */
export function HeldSend({ host, message }: { host: Host; message: Held }) {
  const { sessionId: session_id, functionCallId: function_call_id, pendingAt } = message
  const [sends, setSends] = useState<Sends | null | undefined>()
  // `pendingAt` too: held again, the same call may ask for something else.
  useEffect(() => {
    let on = true
    host.iii
      .call<{ pending?: { sends?: Sends } } | null>('approval::get-pending', { session_id, function_call_id })
      .then((answer) => on && setSends(answer?.pending?.sends ?? null))
      .catch(() => on && setSends(null))
    return () => {
      on = false
    }
  }, [host, session_id, function_call_id, pendingAt])
  if (sends === undefined) return <p className="iii-cloud-sends">Reading what it would send…</p>
  if (sends) {
    return (
      <div className="iii-cloud-sendcard">
        <strong>{sends.title}</strong>
        <SendsView sends={sends} />
      </div>
    )
  }
  // An older machine does not write it: what the call itself says.
  const said = message.input as { repository?: string; branch?: string; message?: string; files?: string[] } | null
  return (
    <div className="iii-cloud-sendcard">
      <strong>Send a fix to GitHub</strong>
      <SendsView
        sends={{
          title: '',
          undo: 'Nothing goes live.',
          changes: [{ files: (said?.files ?? []).map((file) => ({ file })) }],
          repository: said?.repository ?? '',
          branch: said?.branch ?? '',
          message: said?.message ?? '',
        }}
      />
    </div>
  )
}
