export interface WorkingDirectoryChangeRequest {
  sessionId: string
  path: string
  /** A choice made while the chat opened takes precedence. */
  from?: string
}

type WorkingDirectoryChangeListener = (
  request: WorkingDirectoryChangeRequest,
) => boolean

const listeners = new Set<WorkingDirectoryChangeListener>()
const pending = new Map<
  string,
  { request: WorkingDirectoryChangeRequest; finish: (ok?: boolean) => void }
>()

export function requestWorkingDirectoryChange(
  request: WorkingDirectoryChangeRequest,
): boolean {
  const normalized = {
    sessionId: request.sessionId.trim(),
    path: request.path.trim(),
    ...(request.from ? { from: request.from } : {}),
  }
  if (!normalized.sessionId || !normalized.path) return false

  for (const listener of [...listeners]) {
    if (!listener(normalized)) continue
    // The newer choice counts, not the one that still waits for a view.
    pending.get(normalized.sessionId)?.finish()
    return true
  }
  return false
}

/** Only an explicit open waits for a view. Undo cancels the wait. */
export function requestFolderOnOpen(
  request: WorkingDirectoryChangeRequest,
  result: (changed: boolean) => void,
): () => void {
  if (requestWorkingDirectoryChange(request)) {
    result(true)
    return () => {}
  }
  const id = request.sessionId
  pending.get(id)?.finish()
  const finish = (changed?: boolean) => {
    if (pending.get(id)?.finish !== finish) return
    clearTimeout(timer)
    pending.delete(id)
    if (changed !== undefined) result(changed)
  }
  const timer = setTimeout(() => finish(false), 5_000)
  pending.set(id, { request, finish })
  return () => finish()
}

export function onWorkingDirectoryChangeRequest(
  listener: WorkingDirectoryChangeListener,
): () => void {
  listeners.add(listener)
  for (const { request, finish } of pending.values()) {
    if (listener(request)) finish(true)
  }
  return () => listeners.delete(listener)
}
