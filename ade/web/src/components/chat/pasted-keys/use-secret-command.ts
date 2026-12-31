import { useLayoutEffect, useMemo, useRef } from 'react'
import { type SlashCommand, secretCommand } from '@/lib/slash-commands'

/** The page's commands with `/secret` behind them, where a secret can be added. */
export function useSecretCommand(
  page: readonly SlashCommand[] | undefined,
  addSecret: (() => void) | undefined,
): readonly SlashCommand[] | undefined {
  const latest = useRef(addSecret)
  useLayoutEffect(() => {
    latest.current = addSecret
  })
  const offered = addSecret !== undefined
  // The same list while nothing is new, or the menu would sort it again.
  return useMemo(
    () =>
      offered
        ? [...(page ?? []), secretCommand(() => latest.current?.())]
        : page,
    [page, offered],
  )
}
