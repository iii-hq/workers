/*! `clipboardHtmlImageContent` is from T3 Code (https://github.com/pingdotgg/t3code),
 * MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */

/**
 * What of a paste is attached, and whether its text is pasted as well.
 *
 * Cells from Excel and text from Word come with a picture of themselves, and a
 * chat message can come with its photo. Taking every paste with a file as the
 * file alone lost the text.
 */

export interface PastedParts {
  /** What becomes a chip. */
  files: File[]
  /** The text is worth pasting: leave it to the editor. */
  text: boolean
}

/**
 * A browser's Copy Image puts only an `<img>` into the HTML, a chat message its
 * text beside the `<img>`, and Word or Excel only the text. Parsed apart from
 * the page: nothing in it runs or loads.
 */
function clipboardHtmlImageContent(
  html: string,
): 'only-image' | 'image-and-text' | 'none' {
  const { body } = new DOMParser().parseFromString(html, 'text/html')
  if (body.querySelector('img') === null) return 'none'
  return (body.textContent ?? '').trim() === ''
    ? 'only-image'
    : 'image-and-text'
}

/** What some GNOME file managers write above the addresses. */
const NAUTILUS = /^(x-special\/nautilus-clipboard|copy|cut)$/

/** Whether `text` only names `files`, as a copy from a file manager does. */
function namesOnly(text: string, files: readonly File[]): boolean {
  // macOS can spell an accent as a letter of its own in one of the two.
  const names = new Set(files.map((file) => file.name.normalize('NFC')))
  const lines = text
    .split(/[\r\n]+/)
    .map((line) => line.trim())
    .filter((line) => line !== '')
  const listed = lines[0]?.startsWith('x-special/')
    ? lines.filter((line) => !NAUTILUS.test(line))
    : lines
  return listed.every((line) => {
    // Some give the whole path, or its address.
    const last = line.split(/[\\/]/).at(-1) ?? ''
    if (names.has(last.normalize('NFC'))) return true
    try {
      return (
        line.startsWith('file:') &&
        names.has(decodeURIComponent(last).normalize('NFC'))
      )
    } catch {
      return false
    }
  })
}

export function pastedParts(data: DataTransfer | null): PastedParts {
  const files = Array.from(data?.files ?? [])
  const text = data?.getData('text/plain') ?? ''
  if (files.length === 0) return { files, text: true }
  if (namesOnly(text, files)) return { files, text: false }
  const html = data?.getData('text/html') ?? ''
  // Nothing says what the picture is, so both stay.
  if (html.trim() === '') return { files, text: true }
  const content = clipboardHtmlImageContent(html)
  if (content === 'only-image') return { files, text: false }
  if (content === 'image-and-text') return { files, text: true }
  // A lone picture beside words that don't show one is a picture of them.
  const ofTheText = files.length === 1 && files[0].type.startsWith('image/')
  return { files: ofTheText ? [] : files, text: true }
}
