import type { FlatTimelineRow } from './transcript-window'

/** The reading column, until a drawn row says how wide it really is. */
const COLUMN_PX = 736
/** Prose is 14 on 22.75; a letter is 6.6 wide, and the ends of lines lose some. */
const LINE_PX = 22.75
const LETTER_PX = 6.7
/** Code is 13 on 17.875, and wraps too. Its block has a header and padding. */
const CODE_LINE_PX = 17.875
const CODE_LETTER_PX = 7.8
const CODE_BLOCK_PX = 58
/** What a block of code has beside its lines, left and right. */
const CODE_SIDES_PX = 31
/** The space over a reply's footer, and the footer. */
const FOOTER_PX = 38
/** One gap between two rows: every slot holds one. */
const GAP_PX = 16
/** A long question shows this much of itself, and a button (`FoldedText`). */
const FOLDED_PX = 176
const FOLD_BUTTON_PX = 38
/** A row's measured height against its guess. Past this it says nothing about
 *  the next row of its kind: a picture, a folded card, an empty reply. */
const MOST_OFF = 4
/** No row counts for more than this when learning, however long it is. */
const MOST_WEIGHT_PX = 2000

/**
 * About how high a text is drawn. It wraps line by line, and a blank line is
 * half a line of space. No layout is read, so a chat of thousands of rows can be
 * guessed in one go.
 */
export function guessTextHeight(text: string, width: number): number {
  const letters = Math.max(12, Math.floor(width / LETTER_PX))
  const codeLetters = Math.max(
    12,
    Math.floor((width - CODE_SIDES_PX) / CODE_LETTER_PX),
  )
  let height = 0
  let code = false
  for (let start = 0; start < text.length; ) {
    let end = text.indexOf('\n', start)
    if (end === -1) end = text.length
    if (text.startsWith('```', start)) {
      code = !code
      if (code) height += CODE_BLOCK_PX
    } else if (code) {
      height +=
        Math.max(1, Math.ceil((end - start) / codeLetters)) * CODE_LINE_PX
    } else if (end === start) {
      height += LINE_PX / 2
    } else {
      height += Math.ceil((end - start) / letters) * LINE_PX
    }
    start = end + 1
  }
  return height
}

function rowKind(flat: FlatTimelineRow): string {
  if (flat.kind !== 'message') return flat.kind
  return flat.message.role
}

function guessRow(flat: FlatTimelineRow, width: number): number {
  // A batch is folded to its header and its last call.
  if (flat.kind === 'activity-group') return GAP_PX + 86
  const { message } = flat
  switch (message.role) {
    case 'user': {
      const text = guessTextHeight(message.content, width * 0.75)
      const shown = text >= FOLDED_PX * 2 ? FOLDED_PX + FOLD_BUTTON_PX : text
      return GAP_PX + 24 + shown
    }
    case 'assistant':
      return GAP_PX + FOOTER_PX + guessTextHeight(message.content, width)
    default:
      return GAP_PX + 28
  }
}

export interface RowHeights {
  /** What a row that was never drawn is taken for. The same answer until
   *  `forget`: a new one would move everything below it under the reader. */
  guess: (flat: FlatTimelineRow) => number
  /** A row's first real height corrects the guesses still to be made. */
  learn: (flat: FlatTimelineRow, slot: number, width: number) => void
  /** Guess every row anew, with what was learned. Only while nobody reads. */
  forget: () => void
}

/**
 * First heights of a chat's rows. They size the spacers, and so the scroll
 * bar and where a jump lands: one for all was wrong by a screen for most rows
 * and by hundreds of screens for a very long answer. The kind and the text
 * give a guess; how far the drawn rows of the same kind were off corrects it.
 * It learns a factor, not an average height: averages let one huge answer
 * spoil the guess for every short one.
 */
export function createRowHeights(): RowHeights {
  let column = COLUMN_PX
  const guesses = new Map<string, number>()
  const learned = new Set<string>()
  const kinds = new Map<string, { real: number; guessed: number }>()
  return {
    guess(flat) {
      let guess = guesses.get(flat.key)
      if (guess === undefined) {
        const kind = kinds.get(rowKind(flat))
        guess = Math.round(
          guessRow(flat, column) * (kind ? kind.real / kind.guessed : 1),
        )
        guesses.set(flat.key, guess)
      }
      return guess
    },
    learn(flat, slot, width) {
      if (slot <= 0 || width <= 0 || learned.has(flat.key)) return
      learned.add(flat.key)
      column = width
      const guessed = guessRow(flat, width)
      if (slot > guessed * MOST_OFF || slot * MOST_OFF < guessed) return
      const kind = kinds.get(rowKind(flat)) ?? { real: 0, guessed: 0 }
      const weight = Math.min(1, MOST_WEIGHT_PX / guessed)
      kind.real += slot * weight
      kind.guessed += guessed * weight
      kinds.set(rowKind(flat), kind)
    },
    forget: () => guesses.clear(),
  }
}
