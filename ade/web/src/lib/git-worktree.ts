/**
 * The flags `parseCheckout` reads, in the order git answers them. The second
 * answers `true` or `false`: it ends the top folder's path, which may have line
 * breaks of its own.
 */
export const CHECKOUT_FLAGS = [
  '--show-toplevel',
  '--is-inside-work-tree',
  '--git-dir',
  '--git-common-dir',
]

/**
 * A folder's top folder and, in a linked worktree, the main checkout it
 * belongs to (the repository itself when that is bare or kept apart from its
 * checkout). Only a linked worktree's git dir is
 * `<common dir>/worktrees/<name>`: a submodule's is its own common dir, and a
 * git too old for `--git-common-dir` prints the flag back, so neither is taken
 * for one. For a worktree of a submodule git names only its internal folder,
 * which says nothing to anybody.
 */
export function parseCheckout(stdout: string): {
  root: string | null
  worktreeOf: string | null
} {
  const [root, rest = ''] = stdout.split(/\n(?:true|false)\n/)
  const [gitDir, commonDir] = rest.split('\n')
  return {
    root: root.replace(/\n$/, '') || null,
    worktreeOf:
      commonDir &&
      gitDir?.startsWith(`${commonDir}/worktrees/`) &&
      !commonDir.includes('/.git/')
        ? commonDir.replace(/\/\.git$/, '')
        : null,
  }
}
