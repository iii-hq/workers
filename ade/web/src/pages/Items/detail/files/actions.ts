import { gotNoAnswer, problemOf } from '../../api/calls'
import type { ItemAction } from '../../types'
import { findAction } from '../allowed-actions'

const textsOf = ({ needs }: ItemAction) =>
  needs?.filter(({ of, values }) => !values && (of ?? 'text') === 'text') ?? []

/** The field that takes what the person wrote. */
export function textField(action: ItemAction): string {
  const texts = textsOf(action)
  return (texts.find(({ required }) => required) ?? texts[0])?.field ?? 'body'
}

/** Whether it takes any words. One that doesn't may refuse them. */
export const takesText = (action: ItemAction) => textsOf(action).length > 0

/** The field for an item's own text: each service has its name for it. */
export const descriptionField = ({ needs }: ItemAction): string | undefined =>
  needs?.find(
    ({ field, of, values }) =>
      field !== 'title' && !values && (of ?? 'text') === 'text',
  )?.field

/** A service can have one `edit` for the title and another for the text. */
export const editOf = (
  can: readonly ItemAction[] | null | undefined,
  what: 'title' | 'text',
): ItemAction | undefined =>
  can?.find(
    (one) =>
      one.action === 'edit' &&
      (what === 'text'
        ? !!descriptionField(one)
        : one.needs?.some(({ field }) => field === 'title')),
  )

/** How comments on lines reach the service. */
export type Way =
  | { together: true; action: ItemAction; field: string }
  | { together: false; action: ItemAction; field: string }

/** All in one review where the service can; one after the other elsewhere. */
export function wayToComment(can: readonly ItemAction[]): Way | null {
  for (const [name, of, together] of [
    ['review', 'line_comments', true],
    ['comment', 'line', false],
  ] as const) {
    const action = findAction(can, name)
    const field = action?.needs?.find((need) => need.of === of)?.field
    if (action && field) return { together, action, field }
  }
  return null
}

/** Said where a button is grey because another write is under way. */
export const STILL_SENDING = 'Something is still being sent.'

/** What went wrong with a write. Without an answer nobody knows if it did. */
export function failureOf(error: unknown): string {
  const { code, message } = problemOf(error)
  if (gotNoAnswer(error))
    return `No clear answer came, so it may have arrived. Look before you send it again. (${message})`
  if (code === 'head_moved' || code === 'base_moved')
    return 'The code has moved on since it was read, so nothing was sent.'
  return message
}
