// @vitest-environment jsdom
/** MessageField (catalogue 13) in the browser: what is typed, written, pressed, composed, pasted and dropped, and how its looks are drawn. */
import { act } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import type { Json } from '../src/host/catalog'
import { piecesOf } from '../src/render/field'
import { type Rendered, renderApp } from './render-helpers'

const APP = `
import {
  Button, Card, Column, createSignal, defineApp, For, iii, MessageField, type MessageText, type PickedFile, replaceRange, Text, type TextRange,
} from '@iii-dev/native-ui'
const NAMES = ['Bia', 'Bianca', 'Caio']
function Root() {
  const [value, setValue] = createSignal<string | MessageText>('')
  const [caret, setCaret] = createSignal<TextRange>([0, 0])
  const [log, setLog] = createSignal<string[]>([])
  const say = (line: string) => setLog((all) => [...all, line])
  const text = () => { const v = value(); return typeof v === 'string' ? v : v.text }
  const typed = () => {
    const found = /@(\\w*)$/.exec(text().slice(0, caret()[1]))
    const names = found ? NAMES.filter((n) => n.toLowerCase().startsWith(found[1].toLowerCase())) : []
    return found && names.length ? { range: [caret()[1] - found[0].length, caret()[1]] as const, names } : null
  }
  const write = (next: MessageText & { caret: TextRange }) => { setValue(next); setCaret(next.caret) }
  const look = () => [...text().matchAll(/@(?:Bianca|Bia|Caio)/g)].map((m) => ({ from: m.index, to: m.index + m[0].length, as: 'name' as const }))
  return (
    <Column>
      <Card kind="raised" testTag="card">
        <MessageField
          testTag="field"
          a11yLabel="Message to General"
          placeholder="Write"
          padding={[14, 18, 8, 18]}
          value={value()}
          look={look()}
          keys={typed() ? ['arrowup', 'arrowdown', 'enter', 'tab', 'escape'] : null}
          takesFiles={{ accept: ['.pdf', 'image/*'], maxBytes: 1000 }}
          onChange={(t, c) => { setValue(t); setCaret(c); say(JSON.stringify([t, ...c])) }}
          onKey={(key) => {
            say('key ' + key)
            const now = typed()
            if (now && key === 'enter') write(replaceRange(text(), now.range, '@' + now.names[0] + ' '))
          }}
          onSubmit={(t) => { say('send ' + t); write({ text: '', caret: [0, 0] }) }}
          onFocus={(on) => say('focus ' + on)}
          onFiles={(files, refused) => {
            say('files ' + JSON.stringify([files, refused]))
            for (const f of files) {
              void f.sendTo({ fn: 'test::add', args: { name: '$name', data: '$data', last: '$last' } }).then((r) => say('sent ' + r))
            }
          }}
        />
        <Button testTag="fill" onPress={() => write({ text: 'one @Bia two', caret: [3, 3] })}>Fill</Button>
        <Button testTag="pick" onPress={() => void iii.files.pick({ accept: ['.pdf'], max: 2 }).then((r) => say('picked ' + r.files.map((f: PickedFile) => f.name).join()))}>Pick</Button>
        <Button testTag="focus" onPress={() => say('pressed')}>Press</Button>
      </Card>
      <For each={typed()?.names}>{(n) => <Text testTag={'name-' + n}>{n}</Text>}</For>
      <Text testTag="log">{log().join('\\n')}</Text>
    </Column>
  )
}
defineApp({ catalog: 13, pages: { root: Root } })
`

let app: Rendered
afterEach(() => app?.unmount())

const area = () => app.byTag('field').querySelector('textarea') as HTMLTextAreaElement
const log = () => (app.byTag('log').textContent ?? '').split('\n').filter((l) => l && !l.startsWith('focus'))
const drawn = () => app.byTag('field').querySelector('.nui-msg-drawn') as HTMLElement
const said = () => app.host.wire.filter((w) => w.dir === 'toVm').flatMap((w) => JSON.parse(w.text) as Json[][])

/** The browser puts `text` in the field, and the caret at `at`. */
async function type(text: string, at = text.length): Promise<void> {
  await act(async () => {
    area().focus()
    area().value = text
    area().setSelectionRange(at, at)
    area().dispatchEvent(new Event('input', { bubbles: true }))
  })
  await app.settle()
}
/** Whether the browser may still do its own with the key. */
async function key(name: string, more: KeyboardEventInit = {}): Promise<boolean> {
  const event = new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true, ...more })
  await act(async () => {
    area().dispatchEvent(event)
  })
  await app.settle()
  return !event.defaultPrevented
}
async function press(testTag: string): Promise<void> {
  await act(async () => app.byTag(testTag).click())
  await app.settle()
}
/** What a paste or a drag has. */
function brings(files: File[], text = ''): DataTransfer {
  return {
    files,
    types: [...(files.length ? ['Files'] : []), ...(text ? ['text/plain'] : [])],
    getData: (type: string) => (type === 'text/plain' ? text : ''),
  } as unknown as DataTransfer
}
async function fire(on: Element, name: string, data: DataTransfer): Promise<boolean> {
  const event = new Event(name, { bubbles: true, cancelable: true })
  Object.assign(event, { clipboardData: data, dataTransfer: data })
  await act(async () => {
    on.dispatchEvent(event)
  })
  await app.settle()
  return !event.defaultPrevented
}

describe('a MessageField in the browser', () => {
  it('is a text field of several lines, by its name, with nothing around it', async () => {
    app = await renderApp(APP)
    expect(area().getAttribute('aria-label')).toBe('Message to General')
    expect(drawn().getAttribute('aria-hidden')).toBe('true')
    expect(app.byTag('field').textContent).toContain('Write')
    expect(app.byTag('field').style.maxHeight).toBe('214px')
    await type('a')
    expect(app.byTag('field').textContent).not.toContain('Write')
  })

  it('says what is typed with its caret, and draws what the script says of it', async () => {
    app = await renderApp(APP)
    await type('hi @Bia', 2)
    expect(log()).toEqual(['["hi @Bia",2,2]'])
    const name = drawn().querySelector('.nui-msg-name') as HTMLElement
    expect(name.textContent).toBe('@Bia')
    expect(name.dataset).toMatchObject({ fill: 'name', starts: 'true', ends: 'true' })
    expect(said().filter(([code]) => code === 4)).toEqual([[4, expect.any(Number), 1, 'hi @Bia', [2, 2]]])
    expect(app.host.logs.filter((l) => l.level === 'warn')).toEqual([])
  })

  it('says a caret that moved alone', async () => {
    app = await renderApp(APP)
    await type('hello')
    await act(async () => {
      area().focus()
      area().setSelectionRange(1, 3)
      // React says a selection after a key, a press or the browser's own word of it.
      area().dispatchEvent(new KeyboardEvent('keyup', { key: 'ArrowLeft', bubbles: true }))
    })
    await app.settle()
    expect(log().at(-1)).toBe('["hello",1,3]')
  })

  it('takes a write with its caret, and keeps its focus under a press', async () => {
    app = await renderApp(APP)
    await act(async () => area().focus())
    const down = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    app.byTag('fill').dispatchEvent(down)
    expect(down.defaultPrevented).toBe(true)
    await press('fill')
    expect([area().value, area().selectionStart, area().selectionEnd]).toEqual(['one @Bia two', 3, 3])
    expect(document.activeElement).toBe(area())
    expect(log()).toEqual([])
    // A press in the field itself is the browser's.
    const inside = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    area().dispatchEvent(inside)
    expect(inside.defaultPrevented).toBe(false)
  })

  it('gives the script its keys while a list is open, and Enter to submit otherwise', async () => {
    app = await renderApp(APP)
    expect(await key('ArrowDown')).toBe(true)
    await type('ask @bi now', 7)
    expect(app.byTag('name-Bianca')).toBeTruthy()
    expect(await key('ArrowDown')).toBe(false)
    expect(await key('ArrowDown', { shiftKey: true })).toBe(true)
    expect(await key('Enter')).toBe(false)
    expect([area().value, area().selectionStart]).toEqual(['ask @Bia  now', 9])
    expect(await key('Tab')).toBe(true)
    expect(await key('Enter')).toBe(false)
    expect(area().value).toBe('')
    expect(log().slice(1)).toEqual(['key arrowdown', 'key enter', 'send ask @Bia  now'])
  })

  it('makes a new line with Shift and Enter, and sends nothing while Enter is held', async () => {
    app = await renderApp(APP)
    await type('one two', 3)
    await key('Enter', { shiftKey: true })
    expect([area().value, area().selectionStart]).toEqual(['one\n two', 4])
    await key('Enter', { repeat: true })
    expect(area().value).toBe('one\n two')
    expect(log().some((l) => l.startsWith('send'))).toBe(false)
  })

  it('leaves a word that is composed alone, and takes a write once it ended', async () => {
    app = await renderApp(APP)
    await act(async () => {
      area().focus()
      area().dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }))
    })
    await type('に')
    expect(await key('Enter', { isComposing: true })).toBe(true)
    expect(log()).toEqual(['["に",1,1]'])
    const { id } = app.host.tree.roots.size ? { id: Number(app.byTag('field').dataset.nuiId) } : { id: 0 }
    expect(app.host.tree.nodes.get(id)?.field?.composing).not.toBeNull()
    // A press ends it, and what the script writes for the press lands.
    await press('fill')
    expect(area().value).toBe('one @Bia two')
    expect(app.host.tree.droppedWrites).toEqual([])
    expect(app.host.tree.nodes.get(id)?.field?.composing).toBeNull()
  })

  it('hears of its focus once, not for what the host does with it', async () => {
    app = await renderApp(APP)
    await act(async () => area().focus())
    await act(async () => area().blur())
    await app.settle()
    expect((app.byTag('log').textContent ?? '').split('\n')).toEqual(['focus true', 'focus false'])
  })
})

describe('files in the browser', () => {
  const pdf = (name = 'plan.pdf', content = 'a plan') => new File([content], name, { type: 'application/pdf' })
  const got: Json[] = []
  const calls = {
    'test::add': (payload: Json) => {
      got.push(payload)
      return got.length
    },
  }

  it('that are pasted go to the script by their names, and to the worker in pieces', async () => {
    got.length = 0
    app = await renderApp(APP, { calls })
    expect(await fire(area(), 'paste', brings([pdf()], 'plan.pdf'))).toBe(false)
    await app.settle()
    const files = [{ id: 1, name: 'plan.pdf', mime: 'application/pdf', size: 6 }]
    expect(log()[0]).toBe(`files ${JSON.stringify([files, []])}`)
    expect(got).toEqual([{ name: 'plan.pdf', data: btoa('a plan'), last: true }])
    expect(log()[1]).toBe('sent 1')
  })

  it('that don’t fit are refused, and a text beside a picture is the text', async () => {
    app = await renderApp(APP, { calls })
    await fire(
      area(),
      'paste',
      brings([new File(['x'], 'a.txt', { type: 'text/plain' }), pdf('big.pdf', 'x'.repeat(1001))]),
    )
    await app.settle()
    const refused = [
      { name: 'a.txt', why: 'type' },
      { name: 'big.pdf', why: 'too_big' },
    ]
    expect(log()).toEqual([`files ${JSON.stringify([[], refused])}`])
    // The browser puts the words in by itself.
    expect(await fire(area(), 'paste', brings([pdf('image.png')], 'Prices'))).toBe(true)
  })

  it('are dropped on the card around it, whose edge says so', async () => {
    app = await renderApp(APP, { calls })
    const over = brings([pdf()])
    expect(await fire(app.byTag('card'), 'dragover', over)).toBe(false)
    expect(app.byTag('field').dataset.over).toBe('true')
    expect(await fire(app.byTag('card'), 'drop', over)).toBe(false)
    await app.settle()
    expect(app.byTag('field').dataset.over).toBeUndefined()
    expect(log()[0]).toContain('plan.pdf')
    expect(await fire(app.byTag('card'), 'dragover', brings([], 'words'))).toBe(true)
  })

  it('are chosen with the browser’s own dialog', async () => {
    app = await renderApp(APP, { calls })
    await press('pick')
    const input = document.querySelector('input[type=file]') as HTMLInputElement
    expect([input.accept, input.multiple]).toEqual(['.pdf', true])
    Object.defineProperty(input, 'files', { value: [pdf('/tmp/one.pdf'), pdf('two.pdf')] })
    await act(async () => {
      input.dispatchEvent(new Event('change'))
    })
    await app.settle()
    expect(log()).toEqual(['picked one.pdf,two.pdf'])
    expect(document.querySelector('input[type=file]')).toBeNull()
  })
})

describe('the pieces of a text', () => {
  it('are cut where runs begin and end, each with all that lies over it', () => {
    const [mark, strong, code, name] = [0, 1, 4, 6]
    expect(
      piecesOf('**a `b`** @Bia', [
        [0, 2, mark],
        [2, 7, strong],
        [4, 7, code],
        [7, 9, mark],
        [10, 14, name],
      ]),
    ).toEqual([
      { from: 0, text: '**', className: 'nui-msg-mark' },
      { from: 2, text: 'a ', className: 'nui-msg-strong' },
      { from: 4, text: '`b`', className: 'nui-msg-strong nui-msg-code', fill: 'code', starts: true, ends: true },
      { from: 7, text: '**', className: 'nui-msg-mark' },
      { from: 9, text: ' ', className: '' },
      { from: 10, text: '@Bia', className: 'nui-msg-name', fill: 'name', starts: true, ends: true },
    ])
    expect(piecesOf('', [])).toEqual([])
    expect(
      piecesOf('ab', [
        [0, 1, code],
        [0, 2, name],
      ]).map((p) => [p.fill, p.starts, p.ends]),
    ).toEqual([
      ['name', true, false],
      ['name', false, true],
    ])
  })
})

describe('what catalogue 13 added to other pieces', () => {
  const PIECES = `
  import { Avatar, Badge, Card, Chip, Column, createSignal, defineApp, iii, ListRow, Markdown, Page, Text } from '@iii-dev/native-ui'
  function Root() {
    const [said, setSaid] = createSignal('')
    const menu = async () => {
      const actions = [{ label: 'Reply', divider: true }, { label: 'Quote' }, { label: 'Delete', divider: true }]
      setSaid('took ' + (await iii.ui.actionMenu(null, { actions })))
    }
    return (
      <Page title="General" subtitle="4 people" onPress={() => setSaid('page')}>
        <Column>
          <Text testTag="text" fontWeight="semibold" size={11}>Small</Text>
          <Badge testTag="badge" solid hue="teal">3</Badge>
          <Badge testTag="plain" solid>3</Badge>
          <Avatar testTag="avatar" name="Bia" hue="rose" solid />
          <Chip testTag="chip" count="12" selected onPress={() => {}}>Threads</Chip>
          <Markdown testTag="md" size={15} names="person:" text="Ask [@Bia](person:1) or [this](https://iii.dev)" onLink={setSaid} />
          <ListRow testTag="row" compact titleWeight="semibold" title="Design" />
          <Card testTag="quiet" kind="quiet"><Text>Quoted</Text></Card>
          <Card testTag="raised" kind="raised"><Text>Above</Text></Card>
          <Card testTag="flush" flush><Text>A picture</Text></Card>
          <Card testTag="plain-card" kind="plain" onLongPress={menu}>
            <Markdown testTag="words" text="Held for its *menu*" />
          </Card>
          <Text testTag="said">{said()}</Text>
        </Column>
      </Page>
    )
  }
  defineApp({ catalog: 13, pages: { root: Root } })`

  it('is drawn', async () => {
    app = await renderApp(PIECES, { env: { windowClass: 'wide' } })
    const css = (tag: string) => app.byTag(tag).style
    expect([css('text').fontWeight, css('text').fontSize]).toEqual(['600', '11px'])
    expect((app.byTag('badge').firstChild as HTMLElement).style.background).toBe('var(--nui-solid-teal)')
    expect((app.byTag('plain').firstChild as HTMLElement).className).toBe('nui-pill')
    expect(app.byTag('avatar').innerHTML).toContain('var(--nui-solid-rose)')
    expect(app.byTag('chip').textContent).toBe('Threads12')
    expect(app.byTag('chip').querySelector('.nui-chip-count')).toHaveProperty('dataset.selected', 'true')
    expect([css('md').lineHeight, css('md').getPropertyValue('--nui-md-k')]).toEqual(['23px', String(15 / 14)])
    const links = [...app.byTag('md').querySelectorAll('a')].map((a) => a.className)
    expect(links).toEqual(['nui-md-name', 'nui-md-link'])
    expect([css('row').minHeight, css('row').marginInline, css('row').paddingInline]).toEqual(['36px', '8px', '10px'])
    expect(css('quiet').padding).toBe('7px 11px')
    expect([app.byTag('raised').dataset.kind, css('raised').padding]).toEqual(['raised', ''])
    expect([css('flush').padding, app.byTag('flush').dataset.flush]).toEqual(['', 'true'])
    expect([css('plain-card').padding, css('plain-card').background]).toEqual(['', ''])
    expect(app.host.logs.filter((l) => l.level === 'warn')).toEqual([])
    await act(async () => (app.container.querySelector('.nui-top-press') as HTMLElement).click())
    await app.settle()
    expect(app.byTag('said').textContent).toBe('page')
    await act(async () => (app.byTag('md').querySelector('.nui-md-name') as HTMLElement).click())
    await app.settle()
    expect(app.byTag('said').textContent).toBe('person:1')
  })

  /** A right click on the words, from where a mouse or a finger was last. */
  const hold = async (pointerType: string) => {
    app = await renderApp(PIECES)
    const words = app.byTag('words').querySelector('em') as HTMLElement
    const at = { bubbles: true, clientX: 120, clientY: 90 }
    await act(async () => {
      words.dispatchEvent(Object.assign(new MouseEvent('pointermove', at), { pointerType }))
      words.dispatchEvent(new MouseEvent('contextmenu', { ...at, cancelable: true }))
    })
    await app.settle()
    return app.container.querySelector('.nui-menu') as HTMLElement
  }

  it('is held anywhere in a plain card, and its menu opens at the mouse with lines between the groups', async () => {
    const menu = await hold('mouse')
    expect([menu.style.left, menu.style.top]).toEqual(['8px', '90px'])
    const items = [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')]
    expect(items.map((i) => [i.textContent, i.dataset.divider])).toEqual([
      ['Reply', undefined],
      ['Quote', undefined],
      ['Delete', 'true'],
    ])
    await act(async () => items[2].click())
    await app.settle()
    expect(app.byTag('said').textContent).toBe('took 2')
  })

  it('has its menu as a sheet where there is no mouse', async () => {
    expect((await hold('touch')).style.position).toBe('')
  })

  it('has a list as wide as it says beside the detail', async () => {
    app = await renderApp(
      `
      import { Button, Column, createSignal, defineApp, ListDetail, Text } from '@iii-dev/native-ui'
      const [shown, setShown] = createSignal(true)
      const [width, setWidth] = createSignal(288)
      defineApp({ catalog: 13, pages: { root: () => (
        <ListDetail listFill showDetail={shown()} listWidth={width()} detail={<Text>Detail</Text>} list={<Column>
          <Button testTag="narrow" onPress={() => setWidth(100)}>Narrow</Button>
          <Button testTag="close" onPress={() => setShown(false)}>Close</Button>
        </Column>} />
      ) } })`,
      { env: { windowClass: 'wide' } },
    )
    const press = async (tag: string) => {
      await act(async () => app.byTag(tag).click())
      await app.settle()
    }
    const width = () => (app.container.querySelector('.nui-list-detail-list') as HTMLElement).style.width
    expect(width()).toBe('288px')
    await press('narrow')
    expect(width()).toBe('200px')
    await press('close')
    expect(width()).toBe('')
  })

  it('is a row as any other in a narrow window', async () => {
    app = await renderApp(PIECES)
    expect(app.byTag('row').style.minHeight).toBe('48px')
    expect(app.byTag('row').dataset.compact).toBeUndefined()
  })
})
