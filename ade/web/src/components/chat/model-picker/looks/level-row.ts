import type { LevelRowProps } from './look'

/** What makes a level a radio one can find by keyboard, in every look. */
export const levelAttributes = (props: LevelRowProps, noteId: string) => ({
  type: 'button' as const,
  role: 'radio',
  'aria-checked': props.selected,
  disabled: props.disabled,
  'data-effort-row': true,
  // Focus lands on a level after a model pick, and a typed letter finds one by its label.
  'data-effort-level': props.label,
  // Up and Down move between rows.
  tabIndex: props.tabStop ? 0 : -1,
  onClick: props.onPick,
  ...(props.note
    ? { 'aria-label': props.label, 'aria-describedby': noteId }
    : {}),
})
