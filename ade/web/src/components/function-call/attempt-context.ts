import { createContext } from 'react'

/** Which try a call is, inside the row that folds the attempts at one thing:
 *  its own row then says the number and what it ran, not the sentence again. */
export const AttemptContext = createContext<number | null>(null)
