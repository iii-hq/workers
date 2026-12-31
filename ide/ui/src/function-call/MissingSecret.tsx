/**
 * The button on a command that failed for want of a password, a key or a token:
 * the person opens the harness's private card for it, without the agent asking.
 * It sends which call it is and nothing else. The harness reads the command and
 * the variables from the chat, and the card itself is the harness's.
 */

import { Button, type FunctionCallMessage, type FunctionCallRenderer, type Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useState } from 'react'
import { z } from 'zod'
import { ShellExecView } from './ExecView'
import { unwrapEnvelope } from './parsers'

const NAME = /^[A-Z_][A-Z0-9_]{0,31}$/
const lacksSchema = z.object({
  missing_secrets: z.object({ names: z.array(z.string().regex(NAME)).min(1).max(8) }),
})

/** What the console's row knows beside the published fields. */
type Row = FunctionCallMessage & { functionCallId?: string; sessionId?: string }

interface Lacking {
  names: string[]
  sessionId: string
  callId: string
}

export function lackingSecrets(message: FunctionCallMessage): Lacking | null {
  const { functionId, running, pendingApproval, output, functionCallId, sessionId } = message as Row
  if (functionId !== 'shell::exec' || running || pendingApproval || output == null) return null
  if (!functionCallId || !sessionId) return null
  const lacks = lacksSchema.safeParse(unwrapEnvelope(output))
  if (!lacks.success) return null
  return { names: lacks.data.missing_secrets.names, sessionId, callId: functionCallId }
}

const REFUSED = 'ask.no_secret_card'

/** Asks for the card of that call; the answer is a sentence only when there is none. */
export async function openCard(host: Host, { sessionId, callId }: Lacking): Promise<string | null> {
  try {
    await host.iii.call(
      'harness::ask::secret-for',
      { session_id: sessionId, function_call_id: callId },
      // It reads the chat first, which can be long.
      { timeoutMs: 30_000 },
    )
    return null
  } catch (error) {
    const code = errorCode(error)
    if (code === 'function_not_found') return 'This needs a newer harness worker.'
    // The harness's sentence for the person, without its code.
    if (code === REFUSED) return errorMessage(error).replace(`${REFUSED}: `, '')
    return "The card couldn't be opened. Try again."
  }
}

type Phase = { at: 'idle' | 'opening' | 'open' } | { at: 'refused'; why: string }

function EnterSecret({ host, lacking }: { host: Host; lacking: Lacking }) {
  const [phase, setPhase] = useState<Phase>({ at: 'idle' })
  const { names } = lacking
  const open = async () => {
    setPhase({ at: 'opening' })
    const why = await openCard(host, lacking)
    setPhase(why === null ? { at: 'open' } : { at: 'refused', why })
  }
  return (
    <div className="shui-secret">
      <Button
        type="button"
        size="sm"
        variant="secondary"
        disabled={phase.at === 'opening'}
        title={names.join(', ')}
        onClick={() => void open()}
      >
        {names.length === 1 ? `Enter ${names[0]}` : `Enter ${names.length} values`}
      </Button>
      <span role="status">
        {phase.at === 'open' ? 'You opened its private card, below in this chat.' : phase.at === 'refused' ? phase.why : ''}
      </span>
    </div>
  )
}

/** Before the shell renderer: it takes only the calls that lack a secret. */
export function createMissingSecretRenderer(host: Host): FunctionCallRenderer {
  const button = (message: FunctionCallMessage) => {
    const lacking = lackingSecrets(message)
    return lacking && <EnterSecret host={host} lacking={lacking} />
  }
  return {
    id: 'ide/page.js#missing-secret',
    isMatch: (functionId) => functionId === 'shell::exec',
    tryRender: (message) => {
      if (!lackingSecrets(message)) return null
      return <ShellExecView input={unwrapEnvelope(message.input)} output={unwrapEnvelope(message.output)} />
    },
    tryRenderDisplay: button,
    metadata: { display: 'beside' },
  }
}
