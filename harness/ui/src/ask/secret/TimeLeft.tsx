import { useEffect, useEffectEvent, useState } from 'react'

function timeLeft(until: number): string {
  const seconds = Math.max(0, Math.ceil((until - Date.now()) / 1000))
  return seconds > 60 ? `${Math.ceil(seconds / 60)} min left` : `${seconds} s left`
}

/**
 * The time a card has left: its own component, so that the clock draws this
 * text again and nothing else, and only when it reads differently. It goes by
 * the wall clock, since a timer stands still while the computer sleeps.
 */
export function TimeLeft({ until, onOver }: { until: number; onOver: () => void }) {
  const [text, setText] = useState(() => timeLeft(until))
  const tick = useEffectEvent(() => {
    setText(timeLeft(until))
    if (Date.now() >= until) onOver()
  })
  useEffect(() => {
    tick()
    const timer = setInterval(() => tick(), 1000)
    const onVisible = () => tick()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])
  return (
    <span role="timer" className="harness-ui-secret-time">
      {text}
    </span>
  )
}
