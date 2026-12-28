/** Hand `blob` to the browser as a download. */
export function saveBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = filename
  anchor.rel = 'noopener'
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  // Some browsers read the blob after click() returns: free it later.
  window.setTimeout(() => URL.revokeObjectURL(url), 30_000)
}
