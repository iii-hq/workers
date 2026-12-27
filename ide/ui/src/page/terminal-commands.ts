import type { PageCommand, PageCommandsApi } from '@iii-dev/console-ui'
import { type RefObject, useEffect, useRef } from 'react'
import { TERMINAL_KEYS } from './terminal-keys'

/** What the keys do to the terminals, on the pane that has the keyboard. */
export interface TerminalVerbs {
  create: () => void
  split: (direction: 'horizontal' | 'vertical') => void
  close: () => void
  find: () => void
  /** Whether that terminal can be searched: if not, the key stays the browser's. */
  canFind: () => boolean
  step: (delta: 1 | -1) => void
}

export function terminalCommands(verbs: () => TerminalVerbs, enabled: () => boolean): PageCommand[] {
  const command = (
    id: string,
    title: string,
    keywords: string[],
    shortcut: PageCommand['shortcut'],
    run: () => void,
  ): PageCommand => ({ id, title, keywords, shortcut, firesWhileTyping: true, enabled, run })
  return [
    command('terminal-new', 'New terminal', ['tab', 'shell', 'create'], TERMINAL_KEYS.create, () => verbs().create()),
    command(
      'terminal-split-right',
      'Split the terminal to the right',
      ['pane', 'beside', 'column'],
      TERMINAL_KEYS.splitRight,
      () => verbs().split('horizontal'),
    ),
    command(
      'terminal-split-down',
      'Split the terminal downwards',
      ['pane', 'below', 'row'],
      TERMINAL_KEYS.splitDown,
      () => verbs().split('vertical'),
    ),
    command(
      'terminal-close',
      'Close the terminal',
      ['pane', 'end', 'kill'],
      TERMINAL_KEYS.close,
      () => verbs().close(),
    ),
    {
      ...command('terminal-find', 'Find in the terminal', ['search', 'scrollback'], TERMINAL_KEYS.find, () => verbs().find()),
      enabled: () => enabled() && verbs().canFind(),
    },
    command('terminal-next', 'Next terminal', ['tab', 'switch'], TERMINAL_KEYS.next, () => verbs().step(1)),
    command('terminal-previous', 'Previous terminal', ['tab', 'switch'], TERMINAL_KEYS.previous, () => verbs().step(-1)),
  ]
}

/**
 * Registers the keys while the terminals are mounted. Beside an editor
 * (`focusOnly`) they are the terminal's only while it has the keyboard: ⌘D
 * means something else in the code.
 */
export function useTerminalCommands(
  commands: PageCommandsApi | undefined,
  verbs: TerminalVerbs,
  element: RefObject<HTMLElement | null>,
  focusOnly: boolean,
): void {
  const latest = useRef(verbs)
  latest.current = verbs
  useEffect(
    () =>
      commands?.register(
        terminalCommands(
          () => latest.current,
          () => !focusOnly || element.current?.contains(document.activeElement) === true,
        ),
      ),
    [commands, element, focusOnly],
  )
}
