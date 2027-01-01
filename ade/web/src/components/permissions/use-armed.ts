import {
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'

/** How long a request has to be on screen before a button of it works. Longer
 *  than a double tap, and than a finger already on its way down. */
export const ARM_DELAY_MS = 700

/**
 * Keeps a tap meant for what was there before from deciding on what is there
 * now. The buttons of a request sit where the buttons of the one before it
 * sat, or where the composer's send button did, so a second tap would answer a
 * request nobody read. For `ARM_DELAY_MS` after `key` changes no press counts,
 * and neither does one that began in that time.
 *
 * `guard(run)` goes on every button that decides; `press` goes on the element
 * around them. Until `armed`, show the buttons dimmed.
 */
export function useArmed(key: string | null): {
  armed: boolean
  guard: (run: () => void) => (event: MouseEvent) => void
  press: {
    onPointerDownCapture: (event: PointerEvent) => void
    onKeyDownCapture: (event: KeyboardEvent) => void
  }
} {
  const [armedKey, setArmedKey] = useState<string | null>(null)
  const armed = key !== null && armedKey === key
  const armedRef = useRef(armed)
  armedRef.current = armed
  // Whether the press that is ending began while the buttons were live.
  const pressRef = useRef(true)

  useLayoutEffect(() => {
    setArmedKey(null)
    if (key === null) return
    const timer = setTimeout(() => setArmedKey(key), ARM_DELAY_MS)
    return () => clearTimeout(timer)
  }, [key])

  const [press] = useState(() => ({
    onPointerDownCapture: () => {
      pressRef.current = armedRef.current
    },
    // A key held down clicks again and again, through one request after
    // another.
    onKeyDownCapture: (event: KeyboardEvent) => {
      if (event.repeat && (event.key === 'Enter' || event.key === ' '))
        if ((event.target as Element).closest('button')) event.preventDefault()
    },
  }))
  const guard = useCallback(
    (run: () => void) => (event: MouseEvent) => {
      // A key, a screen reader or a command clicks without a pointer: there is
      // no press that began before, only the wait.
      const pressed = event.detail === 0 || pressRef.current
      pressRef.current = true
      if (!armedRef.current || !pressed) {
        event.preventDefault()
        return
      }
      run()
    },
    [],
  )
  return { armed, guard, press }
}
