/**
 * Entry for the shell worker's injected console UI — compiled by esbuild
 * (react + @iii-dev/console-ui external) into dist/page.js and served
 * as a `ade::ui::asset` of kind `script` (see src/ui.rs). The
 * stylesheet is its own asset: ./styles.css ships as kind `style`, at
 * ide/styles.css.
 *
 * `setup(host)` composes the worker's two console contributions:
 *
 * - src/page/             — loaded on first open (page `ide`): file tree +
 *                           git + search sidebar beside the shared Monaco
 *                           editor / FileDiff pane
 * - src/function-call/    — how shell::* function calls render in
 *                           chat/traces (moved out of the console SPA)
 *
 * Registrations go through `host` so the loader disposes them on hot
 * reload / worker disconnect.
 */

import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { SquareTerminal } from '@iii-workers/icons'
import { createShellCallRenderer } from './src/function-call'
import { createAgentRunRenderer } from './src/function-call/AgentRunView'
import { createFileChangesRenderer } from './src/function-call/FileChangesView'
import { createScaffoldRenderer } from './src/function-call/ScaffoldView'
import { createBranchPicker } from './src/page/BranchPicker'
import { publishWorktree, watchGit } from './src/page/git-watch'
import { registerShellPalette } from './src/page/palette'
import { useShellReviewSummaryBridge } from './src/page/review-summary-store'
import { ShellTurnSummary } from './src/page/ShellTurnSummary'
import { createTerminalOutputRouter } from './src/page/terminal-output-router'
import { registerWorktreesPage, useWorktreeOps } from './src/page/use-worktree-ops'
import { useHead } from './src/page/worktree-head'

// The composer and the IDE must use the same observers, worktree lock and review store.
function pageServices() {
  return { publishWorktree, watchGit, registerWorktreesPage, useWorktreeOps, useHead, useShellReviewSummaryBridge }
}

export type PageServices = ReturnType<typeof pageServices>

export default function setup(host: Host) {
  // The output subscription belongs to the loaded UI asset, not to a React
  // page instance. React Strict Mode intentionally replays effect cleanup on
  // mount; component ownership would dispose a memoized router before the
  // user opens the terminal. One module-scoped router also serves every Shell
  // panel without duplicating the browser output subscription.
  const terminalRouter = createTerminalOutputRouter(host)

  const services = pageServices()
  const Page = pageFromModule<typeof import('./page-body')>(host, 'ide/page-body.js', {
    title: 'IDE',
    icon: <SquareTerminal />,
    headerClassName: 'shui-page-header',
  })

  host.pages.register({
    id: 'ide',
    title: 'IDE',
    configurationId: 'ide',
    render: (props: PageRenderProps) => <Page {...props} terminalRouter={terminalRouter} services={services} />,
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
