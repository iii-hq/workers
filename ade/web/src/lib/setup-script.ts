/** The project's setup script in a new chat's worktree. */
import { isChatStarting } from '@/lib/chat-start'
import type { CreatedWorktree } from '@/lib/chat-worktree'
import {
  parseProjectScripts,
  setupScriptOf,
  worktreeScriptPlace,
} from '@/lib/project-scripts'
import { startScript } from '@/lib/script-runs'

/**
 * Start the setup script of the project the worktree was made for. Resolves
 * when the chat's first message may go out: at once, or with `wait` when the
 * script has ended, however it ended. Never rejects.
 */
export async function setUpWorktree(
  chatId: string,
  made: CreatedWorktree,
): Promise<void> {
  // A worktree that was there before is somebody's, and set up.
  if (!made.origin || made.created === false) return
  const { dir, project } = made.origin
  const script = setupScriptOf(parseProjectScripts(project?.scripts))
  if (!script || !project) return
  const holds = script.wait === true
  const run = startScript({
    chatId,
    project,
    script,
    holds,
    place: () => worktreeScriptPlace(dir, made.path, project),
  })
  if (holds && run) await whileMessageWaits(chatId, run.ended)
}

/** The words of a message that waits are only in this tab, and a script can
    take long, or ask first: the browser asks before the tab closes. */
async function whileMessageWaits(
  chatId: string,
  ended: Promise<void>,
): Promise<void> {
  const ask = (event: BeforeUnloadEvent) => {
    // Once it is stopped, the message is back in the composer.
    if (isChatStarting(chatId)) event.preventDefault()
  }
  window.addEventListener('beforeunload', ask)
  try {
    await ended
  } finally {
    window.removeEventListener('beforeunload', ask)
  }
}
