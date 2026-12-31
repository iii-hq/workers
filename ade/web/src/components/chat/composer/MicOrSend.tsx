import {
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'

/** As long as a click can still be meant for Stop. */
const MEANT_FOR_STOP_MS = 500

/**
 * The end of the message box's row: the microphone while there is nothing to
 * send, Send once there is. While the agent works both stay, because Stop isn't
 * Send and a message can still be spoken.
 *
 * Only the buttons give way to each other (`.composer-end` in
 * conversation-design.css), and nothing is unmounted: the microphone's part
 * holds the recording, and letting go of its button ends one.
 *
 * Once Stop goes, Send keeps its place for a moment, or the microphone would
 * move there under a click that was meant for Stop, and start a recording.
 */
export function MicOrSend({
  sends,
  stops,
  asks = false,
  before,
  actions,
  children,
}: {
  /** There is something to send, or Send has something to say. */
  sends: boolean
  /** Stop stands in Send's place. */
  stops: boolean
  /** Whether Resume comes there is still being asked. */
  asks?: boolean
  /** What stands beside the two at any time, such as "Compact" on a long chat. */
  before?: ReactNode
  /** What workers put here, the microphone among them. */
  actions: ReactNode
  children: ReactNode
}) {
  const [landing, setLanding] = useState(false)
  const stopped = useRef(stops)
  useLayoutEffect(() => {
    if (stopped.current === stops) return
    stopped.current = stops
    setLanding(!stops)
  }, [stops])
  useEffect(() => {
    if (!landing || asks) return
    const timer = setTimeout(() => setLanding(false), MEANT_FOR_STOP_MS)
    return () => clearTimeout(timer)
  }, [landing, asks])
  return (
    <span
      className="composer-end flex shrink-0 items-center gap-1"
      data-sends={sends || undefined}
      data-stops={stops || landing || undefined}
    >
      {before}
      {actions}
      <span className="composer-send contents">{children}</span>
    </span>
  )
}
