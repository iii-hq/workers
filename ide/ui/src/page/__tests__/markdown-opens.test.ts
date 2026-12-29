import { parseEditorPrefs } from '@iii-workers/editor-prefs'
import { describe, expect, it } from 'vitest'
import { isMarkdownPath } from '../rich-preview'

describe('Markdown as finished text', () => {
  it('is for Markdown alone', () => {
    for (const path of ['README.md', 'docs/a.MARKDOWN']) expect(isMarkdownPath(path)).toBe(true)
    // An HTML page's preview is another matter: it stays a choice per file.
    for (const path of ['a.html', 'a.svg', 'md', 'a.md.txt', 'a.mdx']) expect(isMarkdownPath(path)).toBe(false)
  })

  it('is off until the person turns it on, also for settings from before it', () => {
    expect(parseEditorPrefs(null).renderMarkdown).toBe(false)
    const before = parseEditorPrefs('{"fontSize":15,"showSaveButton":true}')
    expect(before).toMatchObject({ fontSize: 15, showSaveButton: true, renderMarkdown: false })
    expect(parseEditorPrefs('{"renderMarkdown":true}').renderMarkdown).toBe(true)
    expect(parseEditorPrefs('{"renderMarkdown":"yes"}').renderMarkdown).toBe(false)
  })
})
