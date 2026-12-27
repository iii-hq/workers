/**
 * Anyone may ask for the palette: a worker's "Open file…" row opens it on
 * `#` so the next keystrokes already search files, the way an editor's
 * command hands over to its quick open.
 */

export interface PaletteOpenRequest {
  query?: string
  /** Open on this page instead of the search. */
  page?: 'add-project'
  /**
   * Where "Add project" begins: the `id` of one of its sources
   * (`listProjectSources`), such as `github`. One that is unknown or can't be
   * chosen is passed over, and the list of sources shows.
   */
  source?: string
  /** The unsent chat a project is being picked for; it moves to the new one. */
  chatId?: string
  /** Leads back from the page's first step; false when there is no way any
   *  more. Without it, the search is next. */
  onBack?: () => boolean
}

export interface PalettePage {
  page: 'add-project'
  source?: string
  chatId?: string
  onBack?: () => boolean
}

/**
 * The page the palette shows after `request`. Asked for again while it is
 * open, one stays with the chat it was opened for, and where it is unless
 * another source is asked for.
 */
export function palettePageAfter(
  shown: PalettePage | null,
  { page, source, chatId, onBack }: PaletteOpenRequest,
): PalettePage | null {
  if (!page) return null
  if (shown?.page === page && chatId === undefined && !onBack)
    return source === undefined || source === shown.source
      ? shown
      : { ...shown, source }
  return {
    page,
    ...(source === undefined ? {} : { source }),
    ...(chatId === undefined ? {} : { chatId }),
    ...(onBack ? { onBack } : {}),
  }
}

type Listener = (request: PaletteOpenRequest) => void

const listeners = new Set<Listener>()

export function requestPaletteOpen(request: PaletteOpenRequest = {}): void {
  for (const listener of [...listeners]) listener(request)
}

export function onPaletteOpenRequest(listener: Listener): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
