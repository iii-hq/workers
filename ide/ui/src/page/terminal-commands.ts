import type { PageCommand, PageCommandsApi } from '@iii-dev/console-ui'
import { type RefObject, useEffect, useRef } from 'react'

/** What the keys do to the terminals, on the pane that has the keyboard. */
export interface TerminalVerbs {
  create: () => void
  split: (direction: 'horizontal' | 'vertical') => void
  close: () => void
  step: (delta: 1 | -1) => void
}

/* Where T3 Code's and VS Code's keys are free in a browser, they are these. A
   page never sees ⌘T, ⌘N or ⌘W, so new and close have keys of their own, and
   off a Mac Ctrl+D has to reach the shell: it ends its input. There the splits
   are Windows Terminal's. */
export function terminalCommands(verbs: () => TerminalVerbs, enabled: () => boolean): PageCommand[] {
  const command = (
    id: string,
    title: string,
    keywords: string[],
    shortcut: PageCommand['shortcut'],
    run: () => void,
  ): PageCommand => ({ id, title, keywords, shortcut, firesWhileTyping: true, enabled, run })
  return [
    command('terminal-new', 'New terminal', ['tab', 'shell', 'create'], 'Ctrl+Shift+`', () => verbs().create()),
    command(
      'terminal-split-right',
      'Split the terminal to the right',
      ['pane', 'beside', 'column'],
      { mac: ['Mod+D'], other: ['Alt+Shift+='] },
      () => verbs().split('horizontal'),
    ),
    command(
      'terminal-split-down',
      'Split the terminal downwards',
      ['pane', 'below', 'row'],
      { mac: ['Mod+Shift+D'], other: ['Alt+Shift+-'] },
      () => verbs().split('vertical'),
    ),
    command(
      'terminal-close',
      'Close the terminal',
      ['pane', 'end', 'kill'],
      { mac: ['Ctrl+Shift+W'], other: ['Alt+Shift+X'] },
      () => verbs().close(),
    ),
    command('terminal-next', 'Next terminal', ['tab', 'switch'], 'Ctrl+Alt+]', () => verbs().step(1)),
    command('terminal-previous', 'Previous terminal', ['tab', 'switch'], 'Ctrl+Alt+[', () => verbs().step(-1)),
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
