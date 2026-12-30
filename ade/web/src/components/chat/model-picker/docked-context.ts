import { createContext } from 'react'

/** What the column needs from its picker: the model it serves. */
export const DockedPickerContext = createContext<{
  modelLabel: string
  /** Nothing can be changed now. */
  disabled: boolean
}>({ modelLabel: '', disabled: false })
