/**
 * Opening "Edit project" from anywhere (the sidebar, the chat header's
 * project chip): one host renders the dialog, the most recently mounted one,
 * so two chat panes never open two dialogs.
 */
export interface ProjectDialogRequest {
  projectId: string
  /**
   * Open on this section: the account (the Projects tab of Claude Code
   * accounts) or auto-compact (its settings' overrides table).
   */
  section?: 'account' | 'autocompact'
}

type Listener = (request: ProjectDialogRequest) => void

const hosts: Listener[] = []

export function requestProjectDialog(request: ProjectDialogRequest): boolean {
  const host = hosts.at(-1)
  if (!host) return false
  host(request)
  return true
}

export function onProjectDialogRequest(listener: Listener): () => void {
  hosts.push(listener)
  return () => {
    const index = hosts.lastIndexOf(listener)
    if (index !== -1) hosts.splice(index, 1)
  }
}
