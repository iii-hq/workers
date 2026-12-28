/** The page the tests drive: the package with the console's own controls, and
 * pictures made on the spot. */

import {
  Button,
  Dialog,
  DialogContent,
  DialogTitle,
  IconButton,
  Input,
  SegmentedControl,
  Toolbar,
} from '@iii-dev/console-ui'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { type Drawing, DrawOnPicture, notesOf, paint, readDrawing } from '../src/index'

const controls = { Button, IconButton, Input, SegmentedControl, Toolbar }

const COLORS = ['#ff0000', '#00ff00', '#0000ff', '#ffff00']

/** Four quarters: red and green above, blue and yellow below. `clear` leaves
 * the yellow one out. */
async function quarters(width: number, height: number, type: string, clear = false): Promise<Blob> {
  const canvas = Object.assign(document.createElement('canvas'), { width, height })
  const context = canvas.getContext('2d')!
  for (const [i, color] of COLORS.entries()) {
    if (clear && i === 3) continue
    context.fillStyle = color
    context.fillRect(i % 2 ? width / 2 : 0, i > 1 ? height / 2 : 0, width / 2, height / 2)
  }
  return new Promise((resolve) => canvas.toBlob((blob) => resolve(blob!), type, 1))
}

/** The same JPEG, saying that it is to be seen turned a quarter to the right
 * (EXIF orientation 6). */
function turned(jpeg: Blob): Blob {
  const segment = [0xff, 0xe1, 0, 34, 0x45, 0x78, 0x69, 0x66, 0, 0]
  const tiff = [0x4d, 0x4d, 0, 42, 0, 0, 0, 8, 0, 1]
  const orientation = [0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0]
  const exif = new Uint8Array([...segment, ...tiff, ...orientation, 0, 0, 0, 0])
  return new Blob([jpeg.slice(0, 2), exif, jpeg.slice(2)], { type: 'image/jpeg' })
}

/** What a picture is, its colours at those places, and in the whole of it how
 * many pixels have exactly the colour `count`. */
async function look(picture: Blob, places: [number, number][], count?: number[]) {
  const bitmap = await createImageBitmap(picture)
  const { width, height } = bitmap
  const canvas = Object.assign(document.createElement('canvas'), { width, height })
  const context = canvas.getContext('2d')!
  context.drawImage(bitmap, 0, 0)
  const pixels = places.map(([x, y]) => [...context.getImageData(x, y, 1, 1).data])
  let counted = 0
  if (count) {
    const { data } = context.getImageData(0, 0, width, height)
    for (let i = 0; i < data.length; i += 4) if (count.every((value, j) => data[i + j] === value)) counted += 1
  }
  const starts = [...new Uint8Array(await picture.slice(0, 2).arrayBuffer())]
  return { type: picture.type, starts, size: [width, height], pixels, counted }
}

interface Trial {
  /** In the console's dialog, as the README has it. */
  dialog?: boolean
  notes?: boolean
  drawing?: Drawing | null
}

function Tried({ picture, dialog = false, notes, drawing: first = null }: Trial & { picture: Blob }) {
  const [drawing, setDrawing] = useState(first)
  const [open, setOpen] = useState(true)
  const editor = (
    <DrawOnPicture
      controls={controls}
      picture={picture}
      drawing={drawing}
      notes={notes}
      onChange={(next) => {
        window.drawing = next
        window.given.push(next)
        setDrawing(next)
      }}
      onClose={() => setOpen(false)}
    />
  )
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open again
      </button>
      {dialog ? (
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogContent>
            <DialogTitle>Draw on the picture</DialogTitle>
            {editor}
          </DialogContent>
        </Dialog>
      ) : open ? (
        editor
      ) : null}
    </>
  )
}

const show = (picture: Blob, trial: Trial = {}) => {
  window.drawing = trial.drawing ?? null
  createRoot(document.querySelector('#root')!).render(<Tried picture={picture} {...trial} />)
}

const tools = { paint, quarters, turned, look, show, readDrawing, notesOf }
declare global {
  interface Window {
    tools: typeof tools
    drawing: Drawing | null
    /** Everything `onChange` gave. */
    given: (Drawing | null)[]
  }
}
window.tools = tools
window.drawing = null
window.given = []
