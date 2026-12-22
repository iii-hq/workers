/**
 * VENDOR-BUNDLE-ONLY module: what stands in excalidraw where it would reach
 * for something outside the scene. build.mjs puts these names into the five
 * places (`guardExcalidraw`) and fails when one of them is not there.
 *
 * A scene can come from an agent, a paste, a dropped file or a library, and
 * all of them end in the same few lines of excalidraw. Guarding those lines
 * covers every way in. The scene itself is left alone: what is held here is
 * still in it, and is saved with it.
 */

import type { ComponentProps } from 'react'

import { heldPicture, isInline } from './held'

/** The address a scene's picture is drawn from: its own when the bytes are in
    it, else a drawing that names the host. A drawing and not an error, which
    excalidraw would write into the scene. */
export function canvasPicture(url: string): string {
  return isInline(url) ? url : heldPicture(url)
}

/** Pasted HTML names its pictures by address; only inline ones are read. */
export async function canvasFetchPicture(url: string): Promise<Response> {
  if (!isInline(url)) throw new Error('the picture is on another server')
  return fetch(url)
}

/** A frame on the board. HTML written into the scene never runs, whoever
    wrote it. An address gets here only after the person asked for it
    (`HeldEmbed` in ./index.tsx). */
export function CanvasFrame(props: ComponentProps<'iframe'>) {
  if (props.srcDoc !== undefined) {
    return (
      <div className="cv-held">
        <span>This frame carries its own page. It doesn't run here.</span>
      </div>
    )
  }
  return <iframe title="Embedded content" {...props} />
}
