export const PICKER_LOOK_ENTRY = 'console-model-picker'

/** The console's own entry, and not one of a worker that took its name. */
export const isPickerLookConfiguration = (entry: {
  id: string
  metadata?: unknown
}) =>
  entry.id === PICKER_LOOK_ENTRY &&
  entry.metadata !== null &&
  typeof entry.metadata === 'object' &&
  'iii_console' in entry.metadata &&
  entry.metadata.iii_console === 'model-picker'
