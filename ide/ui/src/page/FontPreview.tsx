/* A font file as a specimen. The font is loaded under a made-up name that
   nothing else on the page uses, and leaves the page with its preview. */

import { FileText } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { PaneNotice } from './PaneNotice'

const SIZES = [64, 40, 24, 16, 12]
const SAMPLE = 'The quick brown fox jumps over the lazy dog'
const CHARACTERS = ['ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz', '0123456789 .,:;!?&@#%()[]{}']

let made = 0

/** Load a font file for one preview; `done` gets its made-up family name, or
    null for a file that is no font. The returned function removes it. */
export function loadPreviewFont(
  url: string,
  done: (family: string | null) => void,
  Face: typeof FontFace = FontFace,
  fonts: FontFaceSet = document.fonts,
): () => void {
  const family = `iii-preview-font-${++made}`
  const face = new Face(family, `url("${url}")`)
  let gone = false
  face.load().then(
    () => {
      if (gone) return
      fonts.add(face)
      done(family)
    },
    () => {
      if (!gone) done(null)
    },
  )
  return () => {
    gone = true
    fonts.delete(face)
  }
}

interface Pen {
  font: string
  measureText(text: string): { width: number }
}

/** Whether the letters are the font's own. An icon font has none: the browser
    then draws them in the font named after it, so they change with that. */
export function hasLatin(family: string, pen: Pen): boolean {
  const width = (fallback: string) => {
    pen.font = `40px "${family}", ${fallback}`
    return pen.measureText('Handgloves iiilll').width
  }
  return width('monospace') === width('serif')
}

type Loaded = { family: string; latin: boolean } | 'loading' | 'broken'

export function FontPreview({ url, name, waysOn }: { url: string; name: string; waysOn?: ReactNode }) {
  const [font, setFont] = useState<Loaded>('loading')
  useEffect(() => {
    setFont('loading')
    return loadPreviewFont(url, (family) => {
      const pen = document.createElement('canvas').getContext('2d')
      setFont(family === null ? 'broken' : { family, latin: pen === null || hasLatin(family, pen) })
    })
  }, [url])
  if (font === 'loading') return <div className="shui-side-note">loading {name}…</div>
  if (font === 'broken') {
    return (
      <PaneNotice
        Icon={FileText}
        title="This font cannot be shown"
        path={name}
        detail="The file is damaged, or it is not a font this browser can read."
        actions={waysOn}
      />
    )
  }
  return (
    <div className="shui-font-preview">
      {font.latin ? null : (
        <p className="shui-preview-note" role="note">
          This font has no Latin letters of its own, so some of this sample is drawn in another font.
        </p>
      )}
      <div className="shui-font-sheet">
        <div className="shui-font-characters" style={{ fontFamily: `"${font.family}", serif` }}>
          {CHARACTERS.map((line) => (
            <p key={line}>{line}</p>
          ))}
        </div>
        {SIZES.map((size) => (
          <div key={size} className="shui-font-line">
            <span className="shui-font-size">{size} px</span>
            <p style={{ fontFamily: `"${font.family}", serif`, fontSize: size }}>{SAMPLE}</p>
          </div>
        ))}
      </div>
    </div>
  )
}
