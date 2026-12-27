/**
 * Entry for the shell worker's injected console UI — compiled by esbuild
 * (react + @iii-dev/console-ui external) into dist/page.js and served
 * as a `ade::ui::asset` of kind `script` (see src/ui.rs). The
 * stylesheet is its own asset: ./styles.css ships as kind `style`, at
 * ide/styles.css.
 *
 * `setup(host)` composes the worker's two console contributions:
 *
 * - src/page/             — the shell explorer (page `ide`): file tree +
 *                           git + search sidebar beside the shared Monaco
 *                           editor / FileDiff pane
 * - src/page/TerminalPage — the chat's terminals alone (page `ide-terminal`),
 *                           behind the button in every chat's header
 * - src/function-call/    — how shell::* function calls render in
 *                           chat/traces (moved out of the console SPA)
 *
 * Registrations go through `host` so the loader disposes them on hot
 * reload / worker disconnect.
 */

import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { SquareTerminal } from '@iii-workers/icons'
import { createShellCallRenderer } from './src/function-call'
import { createAgentRunRenderer } from './src/function-call/AgentRunView'
import { createFileChangesRenderer } from './src/function-call/FileChangesView'
import { createScaffoldRenderer } from './src/function-call/ScaffoldView'
import { ShellExplorerPage } from './src/page'
import { createBranchPicker } from './src/page/BranchPicker'
import { registerShellPalette } from './src/page/palette'
import { ShellTurnSummary } from './src/page/ShellTurnSummary'
import { TerminalPage } from './src/page/TerminalPage'
import { TERMINAL_KEYS } from './src/page/terminal-keys'
import { createTerminalOutputRouter } from './src/page/terminal-output-router'

export default function setup(host: Host) {
  // The output subscription belongs to the loaded UI asset, not to a React
  // page instance. React Strict Mode intentionally replays effect cleanup on
  // mount; component ownership would dispose a memoized router before the
  // user opens the terminal. One module-scoped router also serves every Shell
  // panel without duplicating the browser output subscription.
  const terminalRouter = createTerminalOutputRouter(host)

  host.pages.register({
    id: 'ide',
    belongsTo: 'chat',
    title: 'IDE',
    configurationId: 'ide',
    render: (props: PageRenderProps) => <ShellExplorerPage host={host} terminalRouter={terminalRouter} {...props} />,
  })

  // The chat's terminals without the rest of the IDE: its button and its key
  // are in every chat's header.
  host.pages.register({
    id: 'ide-terminal',
    belongsTo: 'chat',
    title: 'Terminal',
    chatButton: { icon: <SquareTerminal />, shortcut: TERMINAL_KEYS.toggle },
    render: (props: PageRenderProps) => <TerminalPage host={host} router={terminalRouter} {...props} />,
  })

  // File mutations own a prominent chat artifact; register them before the
  // general shell renderer so their non-null card and display metadata win.
  // Agent runs are terminal-shaped work, so the terminal owner claims them —
  // one control here instead of the same button in every agent worker.
  host.functionCalls.register(createAgentRunRenderer(host))
  host.functionCalls.register(createFileChangesRenderer(host))
  host.functionCalls.register(createScaffoldRenderer(host))
  host.functionCalls.register(createShellCallRenderer(host))

  host.chat?.registerTurnSummary?.({
    id: 'shell-last-turn',
    render: ShellTurnSummary,
  })

  // The branch of the chat's folder, in the composer's project strip beside
  // the folder, with the branch picker behind it.
  host.chat?.registerComposerControl?.({
    id: 'ide-worktree-switcher',
    placement: 'project',
    render: createBranchPicker(host),
  })

  // The palette reaches the shell before the page is open: files by name
  // as you type (`#`), and the verbs that open the page and act.
  registerShellPalette(host)

  return () => terminalRouter.dispose()
}
