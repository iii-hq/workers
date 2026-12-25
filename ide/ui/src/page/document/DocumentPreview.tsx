/* What an Office file says, as text to read: not how it is laid out. Nothing
   in it runs, and nothing it points to is loaded. */

import * as ConsoleUi from '@iii-dev/console-ui'
import { Button, type Host } from '@iii-dev/console-ui'
import { FileText, FileWarning, Lock } from '@iii-workers/icons'
import { type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { DataGrid, type GridPlace } from '../DataGrid'
import { columnLayout } from '../delimited'
import { ImagePreview } from '../image-preview'
import { PaneNotice } from '../PaneNotice'
import { type PreviewState, previewPlace } from '../preview-state'
import { inViews, markdownCost, nextInView, VIEW_COST } from '../view-cost'
import { type DocumentPart, splitDocument } from './parts'
import { DocumentError, type DocumentPictures, type DocumentProblem, type DocumentText, problemOf, readDocument, readPictures } from './read'
import { WorkerNotice } from './WorkerNotice'

/** What was read, kept with the tab: one that comes back has it at once. */
export interface DocumentKept {
  text?: DocumentText | DocumentError
  pictures?: DocumentPictures | 'failed'
  /** What runs, shared by a tab that is left and comes back meanwhile. */
  reading?: Promise<DocumentText | DocumentError>
  readingPictures?: Promise<DocumentPictures | 'failed'>
}

const PROBLEMS: Record<Exclude<DocumentProblem, 'missing'>, [title: string, detail: string]> = {
  locked: ['This file has a password', 'Files with a password cannot be opened here.'],
  large: ['This file is too large to show', 'It has more in it than is read here.'],
  unknown: ['This kind of file cannot be shown', 'Its content is not a document that iii can read, whatever its name says.'],
  broken: ['This file could not be read', 'It is damaged or was not saved completely.'],
  silent: ['This file could not be read', 'The document worker did not answer. The file may be too much for it, or the worker was stopped.'],
  failed: ['This file could not be read', 'The document worker, which reads it, answered with an error.'],
}

export function DocumentPreview({
  host,
  blob,
  name,
  kept,
  state,
  note,
  waysOn,
}: {
  host: Host
  blob: Blob
  name: string
  kept: DocumentKept
  state: PreviewState
  /** One more thing to say above the text. */
  note?: string
  waysOn?: ReactNode
}) {
  const [, redraw] = useState(0)
  const [attempt, setAttempt] = useState(0)
  /** Whoever pressed the button to bring the worker goes on in the text. */
  const takeFocus = useRef(false)

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` reads again once the worker is there
  useEffect(() => {
    let gone = false
    const show = () => {
      if (!gone) redraw((count) => count + 1)
    }
    const read = async () => {
      kept.reading ??= readDocument(host, blob, name).catch(problemOf)
      kept.text = await kept.reading
      // Another look is another try: an error is not worth keeping.
      if (kept.text instanceof DocumentError) kept.reading = undefined
      if (gone) return
      show()
      if (kept.text instanceof DocumentError || kept.text.assets === 0) return
      kept.readingPictures ??= readPictures(host, blob, name).catch(() => 'failed' as const)
      kept.pictures = await kept.readingPictures
      if (kept.pictures === 'failed') kept.readingPictures = undefined
      show()
    }
    void read()
    return () => {
      gone = true
    }
  }, [host, blob, name, kept, attempt])

  const { text, pictures } = kept
  if (text === undefined) return <div className="shui-side-note">reading {name}…</div>
  if (text instanceof DocumentError) {
    if (text.problem === 'missing') {
      const again = (pressed: boolean) => {
        takeFocus.current = pressed
        setAttempt((count) => count + 1)
      }
      return <WorkerNotice host={host} name={name} reason={text} waysOn={waysOn} onReady={again} />
    }
    const [title, detail] = PROBLEMS[text.problem]
    return (
      <PaneNotice
        Icon={text.problem === 'locked' ? Lock : FileWarning}
        title={title}
        path={name}
        detail={text.problem === 'failed' ? `${detail} (${text.message.slice(0, 200)})` : detail}
        actions={waysOn}
      />
    )
  }
  if (text.body.trim() === '' && text.notes === '' && !text.cut && (text.assets === 0 || pictures !== undefined)) {
    if (pictures === undefined || pictures === 'failed' || pictures.total === 0) {
      const detail = pictures === 'failed' ? 'The pictures in this file could not be read.' : undefined
      return <PaneNotice Icon={FileText} title="There is no text in this file" path={name} detail={detail} actions={waysOn} />
    }
    if (pictures.sources.length === 0) {
      const detail = `None of its ${pictures.total.toLocaleString()} pictures can be shown here.`
      return <PaneNotice Icon={FileText} title="This file holds only pictures" path={name} detail={detail} actions={waysOn} />
    }
  }
  return (
    <Page name={name} state={state} takeFocus={takeFocus.current} note={`Simplified: what the file says, without its layout. Page headers, footers and comments are not shown.${text.cut ? ' It is long, so only the first part is shown.' : ''}${text.notesMissing ? ' Not all of its notes are here.' : ''}${note ? ` ${note}` : ''}`}>
      <DocumentBody text={text} name={name} state={state} />
      {text.assets > 0 ? <Pictures pictures={pictures} name={name} /> : null}
    </Page>
  )
}

/** A console without the renderer that does nothing by itself shows the text
    as it is: its other one looks up mentions and loads pictures. */
function DocumentMarkdown({ text }: { text: string }) {
  const InertMarkdown = ConsoleUi.InertMarkdown
  return InertMarkdown ? <InertMarkdown>{text}</InertMarkdown> : <pre className="shui-document-text">{text}</pre>
}

function DocumentBody({ text, name, state }: { text: DocumentText; name: string; state: PreviewState }) {
  const place = previewPlace<{ text: PartsPlace; notes: PartsPlace }>(state)
  const parts = useMemo(() => splitDocument(text.body), [text])
  const notes = useMemo(() => splitDocument(text.notes), [text])
  return (
    <>
      <Parts parts={parts} name={`${name}, table`} place={(place.text ??= {})} more="Show more text" />
      {notes.length > 0 ? (
        <section aria-label="Notes">
          <h2 className="shui-document-heading">Notes</h2>
          <Parts parts={notes} name={`${name}, table in the notes`} place={(place.notes ??= {})} more="Show more notes" />
        </section>
      ) : null}
    </>
  )
}

interface PartsPlace {
  /** How often more was asked for, and once. */
  views?: number
  grids?: Record<number, GridPlace>
}

/** Text and notes share a view. */
const PARTS_COST = VIEW_COST / 2
/** A grid draws the cells in view, whatever its size. */
const GRID_COST = 500

const partCost = (part: DocumentPart) => (part.kind === 'table' ? GRID_COST : markdownCost(part.text))
const nextParts = (parts: DocumentPart[], shown: number) => nextInView(parts, shown, partCost, PARTS_COST)

function Parts({ parts, name, place, more }: { parts: DocumentPart[]; name: string; place: PartsPlace; more: string }) {
  const [views, setViews] = useState(place.views ?? 1)
  const shown = useMemo(() => inViews(views, (at) => nextParts(parts, at)), [parts, views])
  const grids = (place.grids ??= {})
  return (
    <>
      {parts.slice(0, shown).map((part, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a saved document's parts do not move
        <Part key={index} part={part} name={name} place={(grids[index] ??= {})} />
      ))}
      {parts.length > shown ? (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          onClick={() => {
            place.views = views + 1
            setViews(place.views)
          }}
        >
          {more}
        </Button>
      ) : null}
    </>
  )
}

function Part({ part, name, place }: { part: DocumentPart; name: string; place: GridPlace }) {
  const layout = useMemo(() => (part.kind === 'table' ? columnLayout(part.table) : null), [part])
  if (part.kind === 'text' || layout === null) return part.kind === 'text' ? <DocumentMarkdown text={part.text} /> : null
  return (
    <div className="shui-document-grid">
      <DataGrid label={name} table={part.table} layout={layout} place={place} />
    </div>
  )
}

function Page({
  name,
  note,
  state,
  takeFocus,
  children,
}: {
  name: string
  note: string
  state: PreviewState
  takeFocus: boolean
  children: ReactNode
}) {
  const place = previewPlace<{ top: number }>(state)
  const scroller = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (scroller.current && place.top !== undefined) scroller.current.scrollTop = place.top
  }, [place])
  // Only when the button left nobody with the keyboard.
  useLayoutEffect(() => {
    if (takeFocus && document.activeElement === document.body) scroller.current?.focus({ preventScroll: true })
  }, [takeFocus])
  return (
    <div className="shui-document">
      <p className="shui-preview-note" role="note">
        {note}
      </p>
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region has to take the keyboard */}
      <div ref={scroller} className="shui-document-page" role="region" aria-label={name} tabIndex={0} onScroll={(event) => (place.top = event.currentTarget.scrollTop)}>
        <article>{children}</article>
      </div>
    </div>
  )
}

function Pictures({ pictures, name }: { pictures: DocumentKept['pictures']; name: string }) {
  if (pictures === undefined) return <p className="shui-document-left">Reading the pictures…</p>
  if (pictures === 'failed') return <p className="shui-document-left">The pictures in this file could not be read.</p>
  const { sources, total } = pictures
  if (total === 0) return null
  return (
    <section aria-label="Pictures in this file">
      <h2 className="shui-document-heading">Pictures in this file</h2>
      {sources.length < total ? (
        <p className="shui-document-left">
          {sources.length === 0 ? 'None' : `${sources.length.toLocaleString()} of ${total.toLocaleString()}`} can be shown here.
        </p>
      ) : null}
      {sources.map((source, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a saved file's pictures do not move
        <ImagePreview key={index} src={source} name={`${name}, picture ${index + 1}`} inline />
      ))}
    </section>
  )
}
