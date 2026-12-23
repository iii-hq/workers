/** One scope: a table when its values share their fields, else its keys (board S7). */

import {
  Button,
  Column,
  createEffect,
  createSignal,
  Divider,
  IconButton,
  iii,
  type NodeRef,
  Page,
  Row,
  Show,
  usePage,
} from '@iii-dev/native-ui'
import { readable } from '../api'
import { setView, viewOf } from '../device'
import { exportRows } from '../export'
import { plural } from '../format'
import { KeysList, useKeys } from '../keys'
import { stale, useLive } from '../live'
import { go } from '../nav'
import { KeyPanel } from '../panel'
import { useScope } from '../scope'
import { tableLine } from '../shape'
import { ColumnsSheet, TableView, useTable } from '../table'
import { Failed, Loading, Named } from '../ui'

export function ScopePage() {
  useLive()
  const page = usePage()
  const scope = String(page.params.scope ?? '')
  const data = useScope(scope)
  const table = useTable(data)
  const keys = useKeys(data)
  const [picked, setPicked] = createSignal<string | null>(null)
  const [columns, setColumns] = createSignal(false)
  const wide = () => iii.env.windowClass === 'wide'
  const asTable = () => {
    const chosen = viewOf(scope).as
    // A scope with nothing to put in columns stays a list, whatever was chosen once.
    return data.shape().fields.length > 0 && (chosen ? chosen === 'table' : data.table())
  }
  const pick = (key: string | null) => {
    if (wide()) setPicked(key)
    else if (key !== null) go('key', { scope, key })
  }
  // Wide, a table opens with its first row beside it (board S7); closed, it stays closed.
  let opened = false
  createEffect(() => {
    if (opened || !wide() || !data.loaded() || !asTable()) return
    const first = table.rows()[0]
    if (!first) return
    opened = true
    if (picked() === null) setPicked(first.key)
  })
  const turn = () => {
    setView(scope, { as: asTable() ? 'list' : 'table' })
  }
  const create = () => go('new', { scope })
  const line = () => {
    if (!data.loaded()) return 'State'
    return asTable() ? tableLine(data.shape(), data.entries().length, data.total()) : plural(data.total(), 'key')
  }
  const canTurn = () => data.loaded() && data.shape().fields.length > 0
  let anchor: NodeRef | undefined
  const menu = async () => {
    const actions = [
      {
        label: asTable() ? 'Show as a list' : 'Show as a table',
        icon: asTable() ? 'list' : 'table-2',
        on: canTurn(),
        run: turn,
      },
      { label: 'Columns', icon: 'columns-3', on: asTable(), run: () => setColumns(true) },
      { label: 'New key', icon: 'plus', on: true, run: create },
      { label: 'Follow it live', icon: 'activity', on: true, run: () => go('live', { scope }) },
      { label: 'Export what is shown', icon: 'download', on: data.entries().length > 0, run: () => void save() },
    ].filter((action) => action.on)
    const at = await iii.ui.actionMenu(anchor ?? null, {
      title: scope,
      actions: actions.map(({ label, icon }) => ({ label, icon })),
    })
    actions[at]?.run()
  }
  /** The rows on screen as one JSON file, and what it lacks in words. */
  const save = async () => {
    // More keys may come while the file is made: it has these.
    const rows = asTable() ? table.rows() : keys.search.found()
    const complete = data.complete()
    try {
      const file = await exportRows(rows, () => new Promise((go) => setTimeout(go)))
      if (!file) return iii.ui.toast('It is too large to export from here', 'error')
      const { path } = await iii.saveFile({
        data: file.data,
        mime: 'application/json',
        filename: `${scope.replace(/[^\w.-]+/g, '-') || 'scope'}.json`,
      })
      const lacks = [
        complete ? '' : 'only the keys read so far',
        file.left ? `without ${plural(file.left, 'value')} too large` : '',
        file.rounded ? 'with some numbers rounded' : '',
      ].filter(Boolean)
      iii.ui.toast([`Saved to ${path}`, ...lacks].join(', '), 'success')
    } catch (err) {
      iii.ui.toast(`It was not saved. ${readable(err)}`, 'error')
    }
  }
  return (
    <Page
      title={scope || '(no name)'}
      subtitle={[line(), stale() ?? (data.old() ? 'not live' : null)].filter(Boolean).join(' · ')}
      actions={
        <>
          <Show when={wide()}>
            <Show when={asTable()}>
              <Button testTag="columns" small kind="outline" icon="columns-3" onPress={() => setColumns(true)}>
                Columns
              </Button>
            </Show>
            <Button
              testTag="export"
              small
              kind="outline"
              icon="download"
              enabled={data.entries().length > 0}
              onPress={() => void save()}
            >
              Export
            </Button>
            <Button testTag="new" small kind="outline" icon="plus" onPress={create}>
              New key
            </Button>
          </Show>
          <IconButton
            ref={(node) => (anchor = node)}
            testTag="scope-menu"
            icon="ellipsis"
            label="More"
            onPress={() => void menu()}
          />
        </>
      }
    >
      <Show
        when={data.loaded()}
        fallback={
          <Show when={data.error()} fallback={<Loading />}>
            {(why) => <Failed what="The scope could not be read" why={why()} retry={data.retry} />}
          </Show>
        }
      >
        <Show
          when={asTable()}
          fallback={
            <Row weight={1}>
              <Column weight={1}>
                <KeysList state={keys} picked={wide() ? picked() : null} open={pick} />
              </Column>
              <Named name={wide() ? picked() : null}>
                {(name) => (
                  <>
                    <Divider vertical />
                    <Column weight={1}>
                      <KeyPanel data={data} name={name} close={() => setPicked(null)} />
                    </Column>
                  </>
                )}
              </Named>
            </Row>
          }
        >
          <TableView state={table} picked={picked()} pick={pick} />
        </Show>
      </Show>
      <ColumnsSheet state={table} open={columns()} close={() => setColumns(false)} />
    </Page>
  )
}
