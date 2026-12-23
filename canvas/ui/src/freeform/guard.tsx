/**
 * VENDOR-BUNDLE-ONLY module: what stands in excalidraw where it would reach
 * for something outside the scene. guard-excalidraw.mjs puts these names into
 * those places, and the build fails when one of them is not there.
 *
 * A scene can come from an agent, a paste, a dropped file or a library, and
 * all of them end in the same few lines of excalidraw. Guarding those lines
 * covers every way in. The scene itself is left alone: what is held here is
 * still in it, and is saved with it.
 */

import type { ComponentProps } from 'react'

import { svgUrl } from '../lib/draw'
import { heldPicture, isInline } from './held'

/** The address a scene's picture is drawn from: its own when the bytes are in
    it, else a drawing that names the host. A drawing and not an error, which
    excalidraw would write into the scene. */
export function canvasPicture(url: string): string {
  return isInline(url) ? url : heldPicture(url)
}

/** A drawing in the library. As a picture it is only seen: part of the page,
    its colours and names would be read as the page's own styles. */
export function canvasDrawing(place: HTMLElement, svg: SVGElement): void {
  const picture = new Image()
  picture.alt = ''
  picture.style.cssText = 'width:100%;height:100%;object-fit:scale-down'
  picture.src = svgUrl(new XMLSerializer().serializeToString(svg))
  place.replaceChildren(picture)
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
