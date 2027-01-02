# canvas, in iii

The canvas worker written in the iii language. It keeps the same function ids, arguments, answers, codes and texts, and reads and
writes the same folders: a canvas of the original opens here, and the other way round.

`build.sh` copies what the original builds (`native-ui/dist`, `src/check/*.js`) to `dist/` and builds the worker.

## What is not there yet

- **The cut with the pink ring** around a note's point. The language can't open a picture yet. `canvas::notes::read` says so for each
  note that points at a place, and still tells what is under the point. A note on a whole screen has its picture. The function that
  waits is `cut_around` in `src/pictures.iii`.
- `--manifest`, `--url` from `III_URL` and `RUST_LOG`: these are the language's own.
- `canvas::on-config-change` is the language's own. Two checks of the original are not here: that the entry of `III_CONFIG_NAME`
  isn't another worker's, and letting go of stored settings that this version can't use.

## What differs

- **A file that two write at the same moment.** The original exchanges two files in one step. Here a file is read right before it is
  written over, and what somebody saved since is kept among the objects, or the change is refused. A very short moment stays open.
- **A file taken by its `path`** is judged by where it really is, read, and judged again. The original holds the folder open meanwhile.
  An export looks for links before each write in the same way.
- A refusal of the disk always ends with "Nothing was kept", also in the rare case that some files were changed before it.
- File times have milliseconds.
- Google fonts are fetched by a small HTTP client of its own. It doesn't use the system's proxy.
- HTML entities: the common names and all the numbers. Others stay as they are written, for the search and for the letters of a font.
- The archive of an export isn't compressed.
- A field of a wrong type is refused in the language's words, not in the original's.
- A `request_id` that the original answered in the last day is refused here when its request is made again, as something else.
- The clock may go back with the system's. The original never lets it.
