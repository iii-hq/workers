/* A CSV or TSV file as a table, with one line above it that says how much of
   the file is there. What cannot be a table says so and offers the text. */

import { FileSpreadsheet } from '@iii-workers/icons'
import { DataGrid, type GridPlace } from './DataGrid'
import { columnLayout, type DelimitedTable, readDelimited } from './delimited'
import { LOSSY_NOTE, PreviewNotice } from './PreviewNotice'
import { type PreviewFile, previewModel, previewPlace } from './preview-state'

const count = (value: number, one: string) => `${value.toLocaleString()} ${value === 1 ? one : `${one}s`}`

/** The line above the table: its size, then what is missing or odd. */
export function tableNote(table: DelimitedTable, file: Pick<PreviewFile, 'firstLines' | 'lossy'>): string {
  const notes: string[] = []
  if (table.moreRows) notes.push(`Showing only the first ${count(table.rows.length, 'row')}.`)
  if (table.moreColumns) notes.push(`Showing only the first ${count(table.columns, 'column')}.`)
  if (file.firstLines !== undefined) notes.push(`This file is large, so only its first ${count(file.firstLines, 'line')} were read.`)
  // A file cut off after its first lines may end inside a quoted cell.
  else if (table.openQuoteLine !== null)
    notes.push(`A quote opened on line ${table.openQuoteLine.toLocaleString()} never closes, so everything after it is in one cell.`)
  if (file.lossy) notes.push(LOSSY_NOTE)
  const size = `${count(table.rows.length, 'row')}, ${count(table.columns, 'column')}`
  return notes.length === 0 ? size : [`${size}.`, ...notes].join(' ')
}

const PROBLEMS = {
  empty: ['This table is empty', 'The file has no rows yet.'],
  sheet: ['This file is not a table of text', 'Its name says it is one, but it holds a spreadsheet. It was probably saved under the wrong name.'],
  encoding: ['This table cannot be read', 'It is not UTF-8 text. If it is a table in another encoding, such as UTF-16, save it as UTF-8 to see it here.'],
  large: ['This table is too large to show', 'Not even its first line fits in what is read of a file at once.'],
} as const

export function DelimitedPreview({ path, contents, state, firstLines, lossy, onShowSource }: PreviewFile) {
  const read = previewModel(state, path, contents, () => {
    if (contents === '' && firstLines === 0) return { kind: 'large' as const }
    const out = readDelimited(path, contents)
    return out.kind === 'table' ? { ...out, layout: columnLayout(out.table) } : out
  })
  if (read.kind !== 'table') {
    const [title, detail] = PROBLEMS[read.kind]
    return <PreviewNotice Icon={FileSpreadsheet} title={title} path={path} detail={detail} onShowSource={onShowSource} />
  }
  return (
    <div className="shui-table-preview">
      <p className="shui-preview-note" role="note">
        {tableNote(read.table, { firstLines, lossy })}
      </p>
      <DataGrid label={path} table={read.table} layout={read.layout} place={previewPlace<GridPlace>(state)} />
    </div>
  )
}
