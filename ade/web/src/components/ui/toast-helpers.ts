/**
 * From T3 Code (apps/web/src/components/ui/toastHelpers.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the name (T3's says "thread"), and every field that is drawn
 * is in the result, so an update shows nothing of the message it replaces. The
 * `onClose` it was added with stays.
 */
import type { ToastManagerAddOptions } from '@base-ui/react/toast'
import type { ComponentPropsWithoutRef, ReactNode } from 'react'
import type { ToastData } from './toast-body'

export interface StackedToastOptions {
  type: 'error' | 'warning' | 'success' | 'info' | 'loading'
  title: ReactNode
  description?: ReactNode
  /** In ms, 5 seconds by default. 0 stays until it is closed. */
  timeout?: number
  /** "high" is read out at once. */
  priority?: 'low' | 'high'
  actionProps?: ComponentPropsWithoutRef<'button'>
  actionVariant?: ToastData['actionVariant']
  data?: Omit<ToastData, 'actionLayout' | 'actionVariant'>
}

/** A message with its buttons in a row under the text. */
export function stackedToast({
  type,
  title,
  description,
  timeout,
  priority,
  actionProps,
  actionVariant,
  data,
}: StackedToastOptions): ToastManagerAddOptions<ToastData> {
  return {
    type,
    title,
    description,
    timeout,
    priority,
    actionProps,
    data: { ...data, actionVariant, actionLayout: 'stacked-end' },
  }
}
