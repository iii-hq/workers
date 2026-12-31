# @iii-workers/draw

Drawing on a picture: freehand lines, arrows, boxes, short texts and numbered
pins with notes, by mouse, pen, finger or keyboard. The marks are plain JSON
that can be opened again, and `paint` puts them onto the original picture at
its full size. Source-only: each UI bundles it.

## Use it

Add `"@iii-workers/draw": "workspace:*"` to the page's `package.json`. This is
the whole way in the chat, where the painted picture speaks for itself
(`notes={false}`): open, draw, close, open again with the same marks, undo
one, paint when the message is sent.

```tsx
import { type DrawControls, type Drawing, DrawOnPicture, paint } from '@iii-workers/draw'
import '@iii-workers/draw/styles.css'
import { useState } from 'react'
import { Button } from '@/components/ui/Button'
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/Dialog'
import { IconButton } from '@/components/ui/IconButton'
import { Input } from '@/components/ui/Input'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { Toolbar } from '@/components/ui/Toolbar'

const controls: DrawControls = { Button, IconButton, Input, SegmentedControl, Toolbar }

interface Attachment {
  id: string
  file: File
}

// The key keeps each picture's marks with that picture, see below.
export const AttachedPictures = ({ all, send }: { all: Attachment[]; send(picture: Blob): void }) =>
  all.map(({ id, file }) => <AttachedPicture key={id} original={file} send={send} />)

function AttachedPicture({ original, send }: { original: File; send(picture: Blob): void }) {
  // Kept until the message is sent: opened again, the marks are all there,
  // and Undo goes back through them one by one.
  const [drawing, setDrawing] = useState<Drawing | null>(null)
  const [open, setOpen] = useState(false)
  // Always from the original. It rejects rather than give an empty picture.
  const done = async () => send(drawing ? await paint(original, drawing, { notes: false }) : original)
  return (
    <>
      <Button onClick={() => setOpen(true)}>Draw</Button>
      <Button onClick={() => void done().catch(console.error)}>Send</Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="h-[85dvh] sm:max-w-[95vw]">
          <DialogTitle className="sr-only">Draw on the picture</DialogTitle>
          <DrawOnPicture
            controls={controls}
            picture={original}
            drawing={drawing}
            notes={false}
            onChange={setDrawing}
            onClose={() => setOpen(false)}
          />
        </DialogContent>
      </Dialog>
    </>
  )
}
```

- **Every attachment needs a `key` of its own.** A drawing knows only the size
  of its picture. Without the key, React hands the marks of one screenshot to
  the next one of the same size, and `paint` puts them there.
- `DrawOnPicture` fills the box it is in, so that box needs a height.
- A worker's page takes the same `controls` from `@iii-dev/console-ui`, puts
  `@import "@iii-workers/draw/styles.css"` first in its `styles.css`, and
  `allowUnscopedSelectors: ['.iii-draw']` into its `build.mjs`. Its worker's
  `build.rs` lists `packages/draw` among the packages.

## What there is

| | |
| --- | --- |
| `DrawOnPicture` | The picture (a `Blob` or an address) with its toolbar. `onChange` gets the marks after every change, `null` when none are left; `readDrawing` accepts whatever it gives. Done and Escape call `onClose`; nothing is lost by closing in any other way. |
| `paint(picture, drawing, { notes })` | The original `Blob` with the marks on it, as a new `Blob`. `notes` is what `DrawOnPicture` had, so the picture shows what the person saw. |
| `readDrawing(value)` | A stored drawing, or `null` when it is broken or of an unknown version. Use it on whatever comes back from storage. |
| `notesOf(drawing)` | The notes in words, with the numbers the painted picture shows: `2. box at 120, 80, size 300 x 200: too dark`. Empty without any. A text has no number: its words are in the picture. |

`DrawOnPicture` reads `drawing` once, when the picture opens. It refuses marks
it can't read and marks of a picture of another size, says so, and leaves what
was kept alone.

### With notes, and without

By default every mark but a text wears a number, which opens its note. The
notes go beside the picture as words (`notesOf`).

With `notes={false}` there is no Pin tool, no note and no number. Nothing lies
over the marks either: the Select tool takes a mark by its own lines, to move,
recolour or remove it. The colours are the selected mark's until it is let go,
with Escape, a click beside it or another tool. With the keyboard, Tab goes
from mark to mark, Enter selects, the arrows move and Delete removes.

A drawing that has pins or notes already loses nothing when it is opened with
`notes={false}`. Pins and marks with a note keep their number, on the screen
and in the painted picture, and the note opens and can be changed; the other
marks go without. `notesOf` still names them by the same numbers, so send its
words along if such a drawing can come up.

## The marks

```json
{
  "version": 1,
  "width": 4032,
  "height": 3024,
  "marks": [
    { "id": "a-k2j4h6d8", "kind": "arrow", "x": 400, "y": 300, "x2": 900, "y2": 760, "color": "rose", "lineWidth": 20, "note": "" },
    { "id": "a-p0o9i8u7", "kind": "text", "x": 1200, "y": 500, "text": "too dark", "size": 168, "color": "blue" }
  ]
}
```

Everything is in the pixels of the picture as it is seen: after its EXIF
rotation, never in pixels of the screen. Colours are names, so they follow the
theme. A field or a kind this version doesn't know is refused, not guessed.

## What `paint` makes

| In | Out |
| --- | --- |
| PNG | PNG |
| JPEG | JPEG |
| WebP or AVIF | JPEG |
| WebP or AVIF with anything see-through | PNG, because a JPEG would fill the see-through parts with black |
| SVG | PNG, as large as the SVG says it is |
| anything else the browser opens (GIF: its first frame) | PNG |

- What counts is what is in the file, not its name or type; only an SVG goes by
  its type, as in every `<img>`.
- The size is the picture's own. A photo turned by its EXIF data comes out
  upright, and without its EXIF data (place and camera are gone).
- It rejects when the browser can't open or hold all of the picture, and when
  the marks are broken or of a picture of another size.
- A file that was cut off is refused, here and when it is opened to draw on: an
  `<img>` would show its first part and leave the rest empty. That counts for a
  JPEG that lacks no more than its end marker, too. Looking costs one more
  decoding, about 60 ms for 12 megapixels on a computer.

## Tests

`pnpm test`, and `pnpm test:browser` for decoding, painting, keys and touch in
Chromium, with the console's own controls from `ade/web`.

Two pieces come from T3 Code: whoever bundles this package carries its `NOTICE`
along.
