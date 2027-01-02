// @vitest-environment jsdom
/**
 * Render tests of layout, content, inputs, collections, chrome and the overlays: real bundles in the
 * in-process VM, drawn into jsdom, with events going back to the script and its answers coming back.
 */
import { act } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import { type Rendered, renderApp } from './render-helpers'

let r: Rendered | null = null
afterEach(() => {
  r?.unmount()
  r = null
})

async function click(el: Element) {
  await act(async () => {
    ;(el as HTMLElement).click()
  })
  await r?.settle()
}

describe('layout and content', () => {
  it('draws columns, rows, text roles, pills and panels in the app look', async () => {
    r = await renderApp(`
      import { Badge, Column, Divider, EmptyState, Icon, Progress, Row, Spacer, Spinner, StatusDot, StatusPanel, Text, defineApp } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => (
        <Column gap={8} padding={16} testTag="col">
          <Text role="title" testTag="title">Hello</Text>
          <Text role="micro">Section</Text>
          <Text maxLines={1} overflow="middle" testTag="path">/a/very/long/path/to/some/file.tsx</Text>
          <Row gap={6} testTag="row" wrap>
            <Badge variant="ok" testTag="badge">Ready</Badge>
            <StatusDot tone="warn" pulse />
            <Icon name="not-an-icon" testTag="icon" />
            <Spinner size={12} />
          </Row>
          <Divider inset={16} />
          <Spacer size={4} />
          <Progress value={0.5} testTag="progress" />
          <StatusPanel variant="alert" headline="Failed" detail="It broke" />
          <EmptyState icon="inbox" title="Nothing here" description="Add one." />
        </Column>
      ) } })
    `)
    const col = r.byTag('col')
    expect(col.className).toContain('nui-column')
    expect(col.style.gap).toBe('8px')
    expect(col.style.padding).toBe('16px')
    expect(r.byTag('title').className).toContain('nui-t-title')
    expect(r.container.querySelector('.nui-t-micro')?.textContent).toBe('Section')
    expect(r.byTag('path').querySelector('.nui-middle-end')?.textContent).toBe('ome/file.tsx')
    expect(r.byTag('row').style.flexWrap).toBe('wrap')
    expect(r.byTag('badge').textContent).toBe('Ready')
    expect(r.container.querySelector('.nui-dot.nui-pulse')).not.toBeNull()
    // An unknown icon is a neutral square, logged once.
    expect(r.host.logs.some((l) => l.text.includes('unknown icon "not-an-icon"'))).toBe(true)
    expect(r.byTag('progress').getAttribute('aria-valuenow')).toBe('50')
    expect(r.container.querySelector('.nui-status-panel')?.textContent).toContain('It broke')
    expect(r.container.querySelector('.nui-empty-title')?.textContent).toBe('Nothing here')
  })

  /** The Rows the preview says a phone would give all the height, in these children of a Page. */
  const taken = async (body: string, page = `<Page>${body}</Page>`) => {
    r = await renderApp(`
      import { Badge, Button, Card, Column, createList, defineApp, defineWidget, List, Page, Row, Scroll, Text, Widget } from '@iii-dev/native-ui'
      const rows = createList({ key: 'id', items: [{ id: 1 }] })
      defineApp({ pages: { root: () => ${page} } })
    `)
    const said = r.host.logs.map((l) => l.text).filter((text) => text.includes('on a phone it takes'))
    r.unmount()
    r = null
    return said.map((text) => text.split(' stretches')[0])
  }

  it('says which Row a phone would give all the height there is', async () => {
    const row = (tag: string, more = '', inside = '<Text>Now</Text>') =>
      `<Row testTag="${tag}" align="stretch" ${more}>${inside}</Row>`
    expect(await taken(row('news'))).toEqual(['Row "news"'])
    expect(await taken('<Row align="stretch"><Text>Now</Text></Row>')).toEqual([
      expect.stringMatching(/^Row \(node \d+\)$/),
    ])
    // Whatever holds it, as long as there is an end; the inner of two only when the outer doesn't stretch.
    expect(await taken(`<Column><Card>${row('deep')}</Card></Column>`)).toEqual(['Row "deep"'])
    expect(await taken(`<Scroll><Column height={300}>${row('sized')}</Column></Scroll>`)).toEqual(['Row "sized"'])
    expect(await taken(`<Scroll axis="horizontal">${row('sideways')}</Scroll>`)).toEqual(['Row "sideways"'])
    expect(await taken(`<Row>${row('inner', 'weight={1}')}</Row>`)).toEqual(['Row "inner"'])
    expect(await taken(row('outer', '', row('inner')))).toEqual(['Row "outer"'])
    // One child that fills it is enough: a block, or what asks for it.
    expect(await taken(row('mixed', '', '<Badge>1</Badge><Text>Now</Text>'))).toEqual(['Row "mixed"'])
    expect(await taken(row('asks', '', '<Button text="Go" alignSelf="stretch" />'))).toEqual(['Row "asks"'])
  })

  it('says nothing of a Row that has a height, that nothing fills, or that has no end to fill up to', async () => {
    const row = (more = '', inside = '<Text>Now</Text>') => `<Row align="stretch" ${more}>${inside}</Row>`
    for (const body of [
      row('height={80}'),
      row('height={-1}'),
      row('weight={1}'),
      row('wrap'),
      '<Row><Text>Now</Text></Row>',
      row('', '<Badge>1</Badge><Button text="Go" />'),
      row('', '<Text height={20}>Now</Text><Text alignSelf="start">Now</Text><Text visible={false}>Now</Text>'),
      `<Scroll>${row()}</Scroll>`,
      `<Scroll><Column><Card>${row()}</Card></Column></Scroll>`,
      `<List source={rows} header={${row()}} templates={[() => ${row()}]} />`,
    ]) {
      expect(await taken(body), body).toEqual([])
    }
    // The root of a page has all of it, and is asked for nothing.
    expect(await taken('', row())).toEqual([])
  })
})

describe('inputs', () => {
  it('sends presses, and shows a checkbox, a switch and a segment at once', async () => {
    r = await renderApp(`
      import { Button, Checkbox, Column, Segmented, Switch, Text, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [log, setLog] = createSignal('none')
        const [done, setDone] = createSignal(false)
        const [on, setOn] = createSignal(false)
        const [seg, setSeg] = createSignal(0)
        return (
          <Column>
            <Text testTag="log">{log()}</Text>
            <Button testTag="press" kind="primary" onPress={() => setLog('pressed')}>Press</Button>
            <Checkbox testTag="todo" checked={done()} text="Write tests" strike onChange={(v: boolean) => { setDone(v); setLog('todo ' + v) }} />
            <Switch testTag="wifi" label="Wi-Fi" checked={on()} onChange={(v: boolean) => { setOn(v); setLog('wifi ' + v) }} />
            <Segmented testTag="seg" options={['Day', 'Week', 'Month']} selected={seg()} onSelect={(i: number) => { setSeg(i); setLog('seg ' + i) }} />
          </Column>
        )
      }
      defineApp({ catalog: 3, pages: { root: Root } })
    `)
    const button = r.byTag('press')
    expect(button.dataset.kind).toBe('primary')
    await click(button)
    expect(r.byTag('log').textContent).toBe('pressed')

    const todo = r.byTag('todo')
    expect(todo.getAttribute('aria-checked')).toBe('false')
    await click(todo)
    expect(todo.getAttribute('aria-checked')).toBe('true')
    expect(todo.querySelector('[data-struck]')).not.toBeNull()
    expect(r.byTag('log').textContent).toBe('todo true')

    await click(r.byTag('wifi'))
    expect(r.byTag('wifi').getAttribute('aria-checked')).toBe('true')
    expect(r.byTag('log').textContent).toBe('wifi true')

    const month = r.byTag('seg').querySelectorAll('[role="radio"]')[2]
    await click(month)
    expect(month.getAttribute('aria-checked')).toBe('true')
    expect(r.byTag('log').textContent).toBe('seg 2')
  })

  it('keeps a TextField to the text handshake and submits', async () => {
    r = await renderApp(`
      import { Column, Text, TextField, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [value, setValue] = createSignal('')
        const [sent, setSent] = createSignal('nothing')
        return (
          <Column>
            <TextField testTag="name" label="Name" hint="Lowercase" value={value()} onChange={(t: string) => setValue(t.toLowerCase())} onSubmit={(t: string) => setSent(t)} clearable />
            <Text testTag="sent">{sent()}</Text>
          </Column>
        )
      }
      defineApp({ pages: { root: Root } })
    `)
    const input = r.byTag('name').querySelector('input') as HTMLInputElement
    expect(r.byTag('name').querySelector('.nui-field-label')?.textContent).toBe('Name')
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
      setter?.call(input, 'AbC')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await r.settle()
    // The script's write (count 1, the host's count) lands.
    expect(input.value).toBe('abc')
    await act(async () => {
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    })
    await r.settle()
    expect(r.byTag('sent').textContent).toBe('abc')
    await click(r.byTag('name').querySelector('.nui-field-clear') as Element)
    expect(input.value).toBe('')
  })
})

describe('collections', () => {
  it('draws a List from its items with the template bound to each, and sends item events', async () => {
    r = await renderApp(`
      import { Column, List, ListRow, Text, createList, createSignal, defineApp } from '@iii-dev/native-ui'
      interface Tab { id: string; title: string; url: string }
      const tabs = createList<Tab>({ key: 'id' })
      tabs.set([
        { id: 'a', title: 'Alpha', url: 'alpha.dev' },
        { id: 'b', title: 'Beta', url: 'beta.dev' },
      ])
      function Root() {
        const [picked, setPicked] = createSignal('none')
        return (
          <Column weight={1}>
            <Text testTag="picked">{picked()}</Text>
            <List testTag="list" weight={1} source={tabs} dividers templates={[
              (row) => <ListRow title={row.title} subtitle={row.url} chevron onPress={(t: Tab) => { setPicked(t.id); tabs.update(t.id, { title: t.title + '!' }) }} />,
            ]} />
          </Column>
        )
      }
      defineApp({ pages: { root: Root } })
    `)
    const rows = r.byTag('list').querySelectorAll('.nui-list-row')
    expect([...rows].map((x) => x.querySelector('.nui-t-strong')?.textContent)).toEqual(['Alpha', 'Beta'])
    expect(r.byTag('list').querySelectorAll('.nui-divider').length).toBe(1)
    await click(rows[1])
    expect(r.byTag('picked').textContent).toBe('b')
    expect(r.byTag('list').querySelectorAll('.nui-list-row')[1].querySelector('.nui-t-strong')?.textContent).toBe(
      'Beta!',
    )
  })

  it('draws Lanes as tabs when narrow and sends select', async () => {
    r = await renderApp(`
      import { Column, Lanes, Text, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [lane, setLane] = createSignal(0)
        return (
          <Lanes testTag="lanes" titles={['Todo', 'Doing']} counts={['3', '1']} selected={lane()} onSelect={(i: number) => setLane(i)}>
            <Column><Text>First</Text></Column>
            <Column><Text testTag="second">Second</Text></Column>
          </Lanes>
        )
      }
      defineApp({ catalog: 2, pages: { root: Root } })
    `)
    const tabs = r.byTag('lanes').querySelectorAll('[role="tab"]')
    expect(tabs.length).toBe(2)
    expect(tabs[0].textContent).toBe('Todo3')
    await click(tabs[1])
    expect(tabs[1].getAttribute('aria-selected')).toBe('true')
  })

  it('draws a Card with a tone and takes its press', async () => {
    r = await renderApp(`
      import { Card, Text, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [n, setN] = createSignal(0)
        return <Card testTag="card" tone="attention" onPress={() => setN(n() + 1)}><Text testTag="n">{String(n())}</Text></Card>
      }
      defineApp({ catalog: 3, pages: { root: Root } })
    `)
    const card = r.byTag('card')
    expect(card.getAttribute('role')).toBe('button')
    expect(card.style.borderColor).toContain('--nui-attention')
    await click(card)
    expect(r.byTag('n').textContent).toBe('1')
  })
})

describe('requests and chrome', () => {
  it('pushes a page as a card with a chevron that pops it with no result', async () => {
    r = await renderApp(`
      import { Button, Column, Page, Text, createSignal, defineApp, iii } from '@iii-dev/native-ui'
      function Root() {
        const [got, setGot] = createSignal('none')
        return (
          <Page title="Home">
            <Text testTag="got">{got()}</Text>
            <Button testTag="open" onPress={async () => { const res = await iii.nav.push('detail', { id: 7 }); setGot(String(res)) }}>Open</Button>
          </Page>
        )
      }
      function Detail(props: { params: { id: number } }) {
        return <Page title={'Item ' + props.params.id}><Column><Text>Detail</Text></Column></Page>
      }
      defineApp({ pages: { root: Root, detail: Detail } })
    `)
    await click(r.byTag('open'))
    const cards = r.container.querySelectorAll('.nui-card-page')
    expect(cards.length).toBe(2)
    const top = r.container.querySelector('.nui-card-page[data-top]') as HTMLElement
    expect(top.querySelector('.nui-top-title')?.textContent).toBe('Item 7')
    await click(top.querySelector('.nui-top-back') as Element)
    expect(r.container.querySelectorAll('.nui-card-page').length).toBe(1)
    expect(r.byTag('got').textContent).toBe('null')
  })

  it('answers a toast with no button at once, and goes on', async () => {
    r = await renderApp(
      `import { Column, Button, Text, createSignal, defineApp, iii } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => {
        const [state, setState] = createSignal('before')
        return (
          <Column>
            <Button testTag="save" onPress={async () => { await iii.ui.toast('Saved'); setState('after') }}>Save</Button>
            <Text testTag="state">{state()}</Text>
          </Column>
        )
      } } })`,
    )
    await click(r.byTag('save'))
    expect(r.container.querySelector('.nui-toast')?.textContent).toContain('Saved')
    expect(r.byTag('state').textContent).toBe('after')
  })

  it('shows a toast with an action and a confirm, and answers the script', async () => {
    r = await renderApp(`
      import { Button, Column, Text, createSignal, defineApp, iii } from '@iii-dev/native-ui'
      function Root() {
        const [state, setState] = createSignal('idle')
        return (
          <Column>
            <Text testTag="state">{state()}</Text>
            <Button testTag="archive" onPress={async () => { setState('archived'); if (await iii.ui.toast('Archived', { kind: 'success', action: 'Undo' })) setState('undone') }}>Archive</Button>
            <Button testTag="delete" onPress={async () => setState((await iii.ui.confirm({ title: 'Delete?', confirm: 'Delete', destructive: true })) ? 'deleted' : 'kept')}>Delete</Button>
          </Column>
        )
      }
      defineApp({ catalog: 3, pages: { root: Root } })
    `)
    await click(r.byTag('archive'))
    expect(r.container.querySelector('.nui-toast')?.textContent).toContain('Archived')
    await click(r.container.querySelector('.nui-toast-action') as Element)
    expect(r.byTag('state').textContent).toBe('undone')

    await click(r.byTag('delete'))
    const dialog = r.container.querySelector('[role="alertdialog"]') as HTMLElement
    expect(dialog.textContent).toContain('Delete?')
    await click(dialog.querySelector('[data-kind="destructive"]') as Element)
    expect(r.byTag('state').textContent).toBe('deleted')
  })

  it('opens a Sheet and closes it with dismiss', async () => {
    r = await renderApp(`
      import { Button, Column, Sheet, Text, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [open, setOpen] = createSignal(false)
        const [log, setLog] = createSignal('')
        return (
          <Column>
            <Text testTag="log">{log()}</Text>
            <Button testTag="open" onPress={() => setOpen(true)}>Open</Button>
            <Sheet open={open()} title="Filters" onDismiss={() => { setOpen(false); setLog('dismissed') }}>
              <Text>Inside</Text>
            </Sheet>
          </Column>
        )
      }
      defineApp({ pages: { root: Root } })
    `)
    expect(r.container.querySelector('.nui-sheet')).toBeNull()
    await click(r.byTag('open'))
    expect(r.container.querySelector('.nui-sheet')?.textContent).toContain('Inside')
    await click(r.container.querySelector('.nui-sheet-layer .nui-scrim') as Element)
    expect(r.container.querySelector('.nui-sheet')).toBeNull()
    expect(r.byTag('log').textContent).toBe('dismissed')
  })

  it('shows a ListDetail detail over the card on compact, and its chevron sends dismiss', async () => {
    r = await renderApp(`
      import { Button, ListDetail, Page, Text, createSignal, defineApp } from '@iii-dev/native-ui'
      function Root() {
        const [show, setShow] = createSignal(false)
        return (
          <Page title="Inbox">
            <ListDetail listTitle="Inbox" showDetail={show()} onDismiss={() => setShow(false)}
              list={<Button testTag="open" onPress={() => setShow(true)}>Open</Button>}
              detail={<Page title="Message"><Text testTag="body">Hello</Text></Page>} />
          </Page>
        )
      }
      defineApp({ pages: { root: Root } })
    `)
    await click(r.byTag('open'))
    const detail = r.container.querySelector('.nui-detail-card') as HTMLElement
    expect(detail.querySelector('.nui-top-title')?.textContent).toBe('Message')
    await click(detail.querySelector('.nui-top-back') as Element)
    expect(r.container.querySelector('.nui-detail-card')).toBeNull()
  })

  it('draws a placeholder frame for RemoteScreen', async () => {
    r = await renderApp(`
      import { RemoteScreen, defineApp } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => <RemoteScreen testTag="remote" session="s1" wire={{ frames: 'docs::frames' }} /> } })
    `)
    expect(r.byTag('remote').textContent).toContain('Remote screen')
    act(() => {})
  })
})

describe('a ListRow and an Icon, as they are given', () => {
  it('draws an icon in its tone or its hue, the glyphs that fill themselves too', async () => {
    r = await renderApp(`
      import { Column, Icon, defineApp } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => (
        <Column>
          <Icon testTag="hand" name="hand" tone="attention" />
          <Icon testTag="alert" name="triangle-alert" tone="danger" />
          <Icon testTag="hue" name="hand" tone="danger" hue="teal" />
        </Column>
      ) } })
    `)
    const glyph = (tag: string) => r?.byTag(tag).querySelector('svg') as SVGElement
    expect(glyph('hand').style.color).toBe('var(--nui-attention)')
    expect(glyph('alert').style.color).toBe('var(--nui-destructive-text)')
    expect(glyph('hue').style.color).toBe('var(--nui-hue-teal)')
  })

  it('wraps a title to its lines and colours the reason under it', async () => {
    r = await renderApp(`
      import { Column, ListRow, defineApp } from '@iii-dev/native-ui'
      defineApp({ catalog: 6, pages: { root: () => (
        <Column>
          <ListRow testTag="two" title="A long one" titleLines={2} subtitle="1 check failed" subtitleTone="danger" />
          <ListRow testTag="nine" title="A long one" titleLines={9} />
          <ListRow testTag="plain" title="A long one" subtitle="a sentence that is cut at its end" />
          <ListRow testTag="mono" title="A long one" subtitle="src/render/collections.tsx" subtitleMono />
        </Column>
      ) } })
    `)
    const title = (tag: string) => r?.byTag(tag).querySelector<HTMLElement>('.nui-t-strong') as HTMLElement
    expect(title('two').style.webkitLineClamp).toBe('2')
    expect(r.byTag('two').querySelector<HTMLElement>('.nui-t-small')?.style.color).toBe('var(--nui-destructive-text)')
    expect(title('nine').style.webkitLineClamp).toBe('3')
    expect(title('plain').className).toContain('nui-one-line')
    expect(r.byTag('plain').querySelector('.nui-middle')).toBeNull()
    expect(r.byTag('plain').querySelector<HTMLElement>('.nui-t-small')?.style.color).toBe('')
    expect(r.byTag('mono').querySelector('.nui-middle-end')?.textContent).toBe('llections.tsx'.slice(-12))
    expect(r.host.logs.filter((l) => l.text.includes('is not drawn'))).toEqual([])
  })

  it('has a column for the time, a stroke in its hue, a level and a chevron that turns', async () => {
    r = await renderApp(
      `
      import { Column, ListRow, defineApp } from '@iii-dev/native-ui'
      const at = Date.UTC(2026, 11, 15, 9, 5)
      defineApp({ catalog: 5, pages: { root: () => (
        <Column>
          <ListRow testTag="nine" title="Nine" time={at} zone="Etc/UTC" timeTone="warning" hue="rose" expandable />
          <ListRow testTag="none" title="No colour" time={at} zone="America/Sao_Paulo" />
          <ListRow testTag="open" title="Open" depth={2} expandable expanded onPress={() => {}} />
          <ListRow testTag="shut" title="Shut" depth={20} expandable />
        </Column>
      ) } })
    `,
      { env: { locale: 'en-US' } },
    )
    const part = (tag: string, name: string) => r?.byTag(tag).querySelector<HTMLElement>(`.nui-list-row-${name}`)
    expect(part('nine', 'time')?.querySelector('time')?.textContent).toMatch(/^9:05\sAM$/)
    expect(part('nine', 'time')?.style.color).toBe('var(--nui-warning)')
    expect(part('nine', 'stroke')?.style.background).toBe('var(--nui-hue-rose)')
    // A schedule is no tree.
    expect(part('nine', 'opens')).toBeNull()
    expect(part('none', 'time')?.querySelector('time')?.textContent).toMatch(/^6:05\sAM$/)
    expect(part('none', 'stroke')?.style.background).toBe('')
    expect(part('open', 'opens')?.dataset.open).toBe('true')
    expect(r.byTag('open').getAttribute('aria-expanded')).toBe('true')
    expect(r.byTag('open').textContent).toContain('level 3')
    expect(part('shut', 'opens')?.dataset.open).toBeUndefined()
    expect(r.byTag('shut').textContent).toContain('level 9')
  })
})
