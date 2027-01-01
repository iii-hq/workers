import { createContext } from 'react'

/** The way back out of the step on show. */
export interface SetupBack {
  go: () => void
  disabled: boolean
}

/**
 * On a phone the way back lives in setup's own header, where every other
 * phone screen has it, and the footer keeps only what moves on. A step tells
 * the wizard its way back through this; `null` is a step with none.
 */
export const SetupBackContext = createContext<
  ((back: SetupBack | null) => void) | null
>(null)
