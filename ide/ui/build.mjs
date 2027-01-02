import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

// The asset scope is `ide` (page id, configuration id and data-iii-ui alike); only the shell:: function ids kept their name.
await buildWorkerUi({
  scope: 'ide',
  // xterm.ts → dist/xterm.js, the module asset (kind `module`) the terminal imports lazily.
  entryPoints: ['page.tsx', 'styles.css', 'xterm.ts'],
  // Stateless helpers and forms also used by chat and the palette.
  pageModules: {
    'page-body.tsx': [
      'src/page/BranchName.tsx',
      'src/page/RepoSetup.tsx',
      'src/page/WorktreeForms.tsx',
      'src/page/WrittenText.tsx',
      'src/page/branch-actions.ts',
      'src/page/coder.ts',
      'src/page/git-actions.ts',
      // Both bundles use READ_ONLY. Git helpers keep no state between calls.
      'src/page/git.ts',
      'src/page/load-error.ts',
      'src/page/new-worker.ts',
      'src/page/paths.ts',
      'src/page/push.ts',
      'src/page/repo-setup.ts',
      'src/page/terminal-output-router.ts',
      'src/page/worker-result.tsx',
      'src/page/working-chats.ts',
      'src/page/worktrees.ts',
    ],
  },
  keyframePrefixes: ['shui-'],
  // styles.css @imports @xterm/xterm's own sheet, whose `.xterm*` rules are
  // unscoped vendor CSS the terminal needs as-is.
  allowUnscopedSelectors: ['.xterm'],
  lint: { strict: true },
})
