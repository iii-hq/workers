/** An ask from outside (the palette) for one of the two in the row. */
export interface FolderRequest {
  seq: number
  part: 'folder' | 'branch'
}

/** "Change branch": to the first of the controls beside the folder. */
export function focusProjectControl(within: HTMLElement | null) {
  within?.querySelector<HTMLElement>('[data-project-controls] button')?.focus()
}
