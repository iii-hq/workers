import { createContext } from 'react'
import type { ComposerSending } from '@/types/injectable-ui'

/** The send of the composer an injected action is drawn in. */
export const ComposerSendingContext = createContext<
  ComposerSending | undefined
>(undefined)
