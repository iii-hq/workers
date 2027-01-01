/* A Jupyter notebook as it was saved: its text, its code and what the code
   put out. Nothing runs, and nothing is loaded. */

import * as ConsoleUi from '@iii-dev/console-ui'
import { AnsiText, Button, CodeHighlight, useTheme } from '@iii-dev/console-ui'
import { NotebookPen } from '@iii-workers/icons'
import { type UIEvent, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ImagePreview } from './image-preview'
import { type NotebookCell, type NotebookOutput, readNotebook, TEXT_CHARS } from './notebook'
import { PreviewBoundary } from './PreviewBoundary'
import { LOSSY_NOTE, PreviewNotice } from './PreviewNotice'
import { type PreviewFile, previewModel, previewPlace } from './preview-state'
import { type FrameColors, type SavedFrame, withColours } from './saved-html'
import { inViews, nextInView, withoutPictures } from './view-cost'

const CELLS_AT_ONCE = 40

const nextShown = (cells: NotebookCell[], shown: number) =>
  Math.min(
    nextInView(cells, shown, (cell) => cell.cost),
    shown + CELLS_AT_ONCE,
  )

/** Whether a text may hold a formula. Markdown changes one, so a note too many
    is better than one that is missing. */
const mayHoldFormula = (text: string) => text.indexOf('$') !== text.lastIndexOf('$') || /\\[([]|\\begin\{/.test(text)

interface NotebookPlace {
  /** How often more cells were asked for, and once. */
  views: number
  /** The cell at the top of the view, and how far it is scrolled past. */
  cell: number
  offset: number
}

const PROBLEMS = {
  empty: ['This notebook is empty', 'It has no cells yet.'],
  broken: ['This notebook could not be read', 'The file is damaged or was not saved completely.'],
  old: ['This notebook is in an old format', 'It was saved before 2015. Open it in Jupyter once and save it again to see it here.'],
  large: ['This notebook is too large to show', 'Notebooks up to 8 MB are shown. Clearing its outputs in Jupyter makes it smaller.'],
} as const

export function NotebookPreview({ path, contents, state, firstLines, lossy, onShowSource }: PreviewFile) {
  const read = previewModel(state, path, contents, () =>
    firstLines === undefined ? readNotebook(contents) : { kind: 'large' as const },
  )
  if (read.kind !== 'notebook') {
    const [title, detail] = PROBLEMS[read.kind]
    return <PreviewNotice Icon={NotebookPen} title={title} path={path} detail={detail} onShowSource={onShowSource} />
  }
  const { cells, count, language } = read.notebook
  return (
    <div className="shui-notebook">
      <p className="shui-preview-note" role="note">
        {count.toLocaleString()} {count === 1 ? 'cell' : 'cells'}.
        {count > cells.length ? ` Only the first ${cells.length.toLocaleString()} are shown, the rest is only in the source.` : ''} Shown as saved, code does not run here.
        {lossy ? ` ${LOSSY_NOTE}` : ''}
      </p>
      <Cells cells={cells} language={language} place={previewPlace<NotebookPlace>(state)} />
    </div>
  )
}

function Cells({ cells, language, place }: { cells: NotebookCell[]; language: string; place: Partial<NotebookPlace> }) {
  const scroller = useRef<HTMLDivElement>(null)
  const [views, setViews] = useState(place.views ?? 1)
  const shown = useMemo(() => inViews(views, (at) => nextShown(cells, at)), [cells, views])
  const colors = useFrameColors()

  // By cell, not by pixel: pictures above it may still be decoding.
  useLayoutEffect(() => {
    const el = scroller.current
    const cell = el?.querySelectorAll<HTMLElement>('[data-cell]')[place.cell ?? 0]
    if (el && cell && place.offset !== undefined) el.scrollTop = cell.offsetTop + place.offset
  }, [place])

  const keepPlace = (event: UIEvent<HTMLDivElement>) => {
    const { scrollTop } = event.currentTarget
    const drawn = event.currentTarget.querySelectorAll<HTMLElement>('[data-cell]')
    let low = 0
    let high = drawn.length - 1
    while (low < high) {
      const middle = Math.ceil((low + high) / 2)
      if (drawn[middle].offsetTop <= scrollTop) low = middle
      else high = middle - 1
    }
    place.cell = low
    place.offset = scrollTop - (drawn[low]?.offsetTop ?? 0)
  }

  const left = cells.length - shown
  return (
    // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region has to take the keyboard
    <div ref={scroller} className="shui-notebook-cells" role="region" aria-label="Notebook" tabIndex={0} onScroll={keepPlace}>
      {cells.slice(0, shown).map((cell, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a saved notebook's cells do not move
        <Cell key={index} cell={cell} number={index + 1} language={language} colors={colors} />
      ))}
      {left > 0 ? (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          onClick={() => {
            place.views = views + 1
            setViews(place.views)
          }}
        >
          Show {(nextShown(cells, shown) - shown).toLocaleString()} more of {left.toLocaleString()} cells
        </Button>
      ) : null}
    </div>
  )
}

function Cell({ cell, number, language, colors }: { cell: NotebookCell; number: number; language: string; colors: FrameColors }) {
  return (
    <section className="shui-notebook-cell" data-cell="" data-kind={cell.kind} aria-label={`Cell ${number}`}>
      {cell.kind === 'code' ? (
        <span className="shui-notebook-run" title="The order in which the cells last ran">
          In [{cell.run ?? ' '}]
        </span>
      ) : null}
      <PreviewBoundary contents={cell} fallback={<PlainText text={cell.source} note="This cell could not be formatted." />}>
        <CellSource cell={cell} language={language} />
      </PreviewBoundary>
      {cell.outputs.map((output, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: saved outputs do not move
        <PreviewBoundary key={index} contents={output} fallback={<Note>This output could not be shown. It is in the source.</Note>}>
          <Output output={output} name={`Cell ${number}, output ${index + 1}`} colors={colors} />
        </PreviewBoundary>
      ))}
      {cell.moreOutputs > 0 ? (
        <Note>
          {cell.moreOutputs === 1 ? 'The last output' : `The last ${cell.moreOutputs.toLocaleString()} outputs`} of this cell {cell.moreOutputs === 1 ? 'is' : 'are'} only in the source.
        </Note>
      ) : null}
    </section>
  )
}

function CellSource({ cell, language }: { cell: NotebookCell; language: string }) {
  if (cell.source.trim() === '') return null
  if (cell.plain) return <PlainText text={cell.kind === 'markdown' ? withoutPictures(cell.source) : cell.source} note={cell.kind === 'code' ? 'This code is long, so it has no colours.' : 'This text is long, so it is shown as it is written.'} />
  if (cell.kind === 'markdown') return <SavedMarkdown text={cell.source} attachments={cell.attachments} />
  if (cell.kind === 'raw') return <PlainText text={cell.source} />
  return <CodeHighlight code={cell.source} language={language} className="shui-notebook-code" />
}

/** Markdown that does nothing by itself. A console without that renderer shows
    the text as it is written: its other one looks up mentions and loads
    pictures. */
function SavedMarkdown({ text, attachments }: { text: string; attachments?: Record<string, string> }) {
  const InertMarkdown = ConsoleUi.InertMarkdown
  if (!InertMarkdown) return <PlainText text={withoutPictures(text)} />
  return (
    <>
      <InertMarkdown attachments={attachments}>{text}</InertMarkdown>
      {mayHoldFormula(text) ? <Note>Formulas are not drawn here, and may miss a sign. The source has them as they were written.</Note> : null}
    </>
  )
}

function PlainText({ text, note }: { text: string; note?: string }) {
  const long = text.length > TEXT_CHARS ? 'This text is long. The rest is only in the source.' : ''
  return (
    <>
      <TextBlock text={text}>{text.slice(0, TEXT_CHARS)}</TextBlock>
      {note || long ? <Note>{[note, long].filter(Boolean).join(' ')}</Note> : null}
    </>
  )
}

/** A block that scrolls when it is long, and then takes the keyboard: not
    every browser lets it in by itself. */
function TextBlock({ text, stream, children }: { text: string; stream?: string; children: React.ReactNode }) {
  const scrolls = text.length > 2_000 || /[^\n]{100}|(?:\n[^\n]*){20}/.test(text)
  return (
    <pre className="shui-notebook-text" data-stream={stream} tabIndex={scrolls ? 0 : undefined}>
      {children}
    </pre>
  )
}

function Output({ output, name, colors }: { output: NotebookOutput; name: string; colors: FrameColors }) {
  const box = useRef<HTMLDivElement>(null)
  // The output itself and not a yes: a file that is written again asks again.
  // Nothing is kept, so nobody is stuck with a drawing that stops the page.
  const [asked, setAsked] = useState<NotebookOutput | null>(null)
  const body = <OutputBody output={output} name={name} colors={colors} />
  const waits = (output.kind === 'image' || output.kind === 'html') && output.waits === true
  return (
    <>
      {!waits ? (
        body
      ) : (
        <div ref={box} tabIndex={-1} className={asked === output ? undefined : 'shui-notebook-waits'}>
          {asked === output ? (
            body
          ) : (
            <>
              <p>This drawing is built in a way that can hold up the page.</p>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => {
                  // The button goes, and the keyboard stays here.
                  box.current?.focus({ preventScroll: true })
                  setAsked(output)
                }}
              >
                Show drawing
              </Button>
            </>
          )}
        </div>
      )}
      {output.note ? <Note>{output.note}</Note> : null}
    </>
  )
}

function OutputBody({ output, name, colors }: { output: NotebookOutput; name: string; colors: FrameColors }) {
  switch (output.kind) {
    case 'markdown':
      return <SavedMarkdown text={output.text} />
    case 'image':
      return <ImagePreview src={output.src} name={name} inline />
    case 'html':
      return <HtmlOutput frame={output.frame} name={name} colors={colors} />
    case 'text':
      return output.text.trim() === '' ? null : (
        <TextBlock text={output.text} stream={output.stream}>
          <AnsiText text={output.text} />
        </TextBlock>
      )
  }
}

function HtmlOutput({ frame, name, colors }: { frame: SavedFrame; name: string; colors: FrameColors }) {
  const page = useMemo(() => withColours(frame.page, colors), [frame, colors])
  return <iframe className="shui-notebook-frame" title={name} sandbox="" loading="lazy" srcDoc={page} style={{ height: frame.height }} />
}

const Note = ({ children }: { children: React.ReactNode }) => <p className="shui-notebook-note">{children}</p>

/** The page's own colours, which a sandboxed frame cannot inherit. */
function useFrameColors(): FrameColors {
  const theme = useTheme()
  const [colors, setColors] = useState<FrameColors>({ dark: theme === 'dark', ink: 'CanvasText', panel: 'Canvas', edge: 'GrayText' })
  useEffect(() => {
    const style = getComputedStyle(document.documentElement)
    const token = (name: string) => style.getPropertyValue(name).trim()
    setColors({ dark: theme === 'dark', ink: token('--color-ink'), panel: token('--color-panel'), edge: token('--color-edge') })
  }, [theme])
  return colors
}
