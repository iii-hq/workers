/** An ask from outside (the palette) for one of the two in the row. */
export interface FolderRequest {
  seq: number
  part: 'folder' | 'branch'
}

/** "Change branch": to the first of the controls beside the folder, if there. */
export function focusProjectControl(within: HTMLElement | null): boolean {
  const control = within?.querySelector<HTMLElement>(
    '[data-project-controls] button',
  )
  control?.focus()
  return Boolean(control)
}
