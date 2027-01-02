import { catalog } from './catalog'

/** What a component page says beyond its props: how the host treats it, and what trips apps up. Markdown. */
export const NOTES: Record<string, string> = {
  Column: `
- A Column that stretches (\`align: 'stretch'\`, the default) fills its blocks across (text, rows, fields, lists); controls with a size of their own (a button, a pill, an icon) keep it unless they say \`alignSelf="stretch"\` or \`width={-1}\`.
- So in a Row a Column with no \`width\` and no \`weight\` takes all the width there is on a phone, and what comes after it has none left. Give it one, or another \`align\`.
- \`weight\` shares the height a Column has: give the scrolling part of a page \`weight={1}\`.
`,
  Row: `
- A child with \`weight\` takes the width the others leave; several weights share it in proportion.
- \`wrap\` flows the children onto more lines, \`gap\` apart both ways.
- With \`align="stretch"\` give it a height: a \`height\`, a \`weight\` in its Column. With none it takes all the height there is on a phone, and what comes after it has none left; on a desktop and in the preview here it is as tall as its tallest child. In a vertical Scroll there is no height to take, and on a phone each child keeps its own.
`,
  Box: `
- \`above\` (catalogue 13) lies over the page on top of the Box and moves nothing: names over the field they complete, a panel over its button. It has no ground of its own, so put a raised [Card](/card) in it, and a \`Scroll\` where it may be long. \`onDismiss\` is a press outside, Escape or Back: take it out then.
- \`hover\` (catalogue 13) shows at the Box's end while a pointer is over it, in a List's template too. A finger never sees it: have the same in a long press.
`,
  Scroll: `
- For content of a modest, known size. A long or growing collection belongs in a [List](/list), which is virtualized.
- \`onRefresh\` arms pull to refresh: the host shows the spinner at once and keeps it until the script sets \`refreshing\` false.
- A vertical Scroll inside another vertical scroller doesn't scroll on its own: it is drawn whole.
- \`snap\` (catalogue 6) makes a drag come to rest at a child, at its start or in the middle, and \`onSelect(index)\` says which, once, when it is another one than before (where the last children all rest at the end of the content, the last of them). \`at\` moves it to a child from the script; giving it the index \`onSelect\` gave is fine.
`,
  Text: `
- \`role\` picks one of the app's type styles; \`micro\` is the app's small uppercase label, faint unless a tone says otherwise.
- \`overflow="middle"\` cuts a path or an address in the middle, on one line.
- Text that isn't inside a \`Text\` (or one of the components whose children are their text) is not shown.
- \`size\` (catalogue 6) is for a figure larger than \`display\`: 16 to 120 dp, in the face and weight of \`role\`. It grows with the person's text size, wraps, and never shrinks to fit: leave it room. From catalogue 13 on it goes down to 10.
- \`fontWeight\` (catalogue 13) is \`regular\`, \`medium\` or \`semibold\` in place of the role's. (\`weight\` is a share of the room, as everywhere.)
`,
  Icon: `
- \`name\` is one of the [catalogue's icons](/icons); another name draws a neutral square and logs once.
`,
  Image: `
- Only a data URI (\`data:image/png|jpeg|webp;base64,…\`) of at most 512 KiB decoded: no URLs.
- **A picture the worker has goes in \`file\`** (catalogue 6): \`{ fn, payload?, key? }\`, a function of your namespace that the app itself calls for the bytes, part by part (\`{ offset, length }\` in, \`{ data, size, mime }\` out, \`data\` in base64), up to 8 MiB. The script never holds them. With a \`key\` (a hash, a commit) the app keeps them on the device for up to ${catalog.limits.fileKeepDays} days: the same \`fn\`, \`payload\` and \`key\` must be the same bytes for ever. **No \`key\` for a picture that shows private things**: then nothing is kept. With \`src\` too, \`src\` is drawn until the file is there.
- When \`file\` changes, the picture it has stays until the new one is there. For something else's picture draw a new Image (\`<Show keyed>\`), or the old one stands for it meanwhile.
- \`aspect\` (width over height, always the whole picture's) is the room it takes before its picture is there: without it the page jumps.
- \`region\` is a part of the picture, \`[x, y, w, h]\` in fractions of the whole from its top left; \`regionAround(x, y, w)\` makes one around a point and keeps it inside. \`point\` draws a pointer, in the same fractions.
- \`onPress(x, y)\` is where in the picture it was pressed; a press on the bars beside it is nothing. In a List template the place comes after the item: use \`itemHandler\`.
- \`zoom\` lets the person enlarge and move it, and \`onRegion\` says what is in view once it rests. Where they left it holds until \`region\` is set again. To go back to the same place, listen to \`onRegion\` and keep the region in a signal of its own that speaks each time it is set: \`createSignal(null, { equals: false })\`. One that is computed goes out only when it changes, so a render never pulls the picture back; never feed it what \`onRegion\` says. Ignored in a widget and in a List template.
- \`anchor="top"\` (catalogue 6) with \`fit="cover"\` keeps the top edge and cuts the bottom: a phone's screen in a small frame. \`region\` and \`zoom\` win over it.
`,
  Markdown: `
- The host draws CommonMark and GFM (tables, task lists, strikethrough, autolinks). Raw HTML is shown as text.
- **A link never opens by itself.** A tap is \`onLink(href)\`, with the href as the text wrote it (worker data, so \`javascript:\` too). Route your own scheme to \`iii.nav.push\` and hand the rest to \`iii.openUrl\`, which takes only http, https and mailto and asks first. Without \`onLink\`, links do nothing.
- Past 200,000 characters the host draws the start and a note.
- **Pictures** (catalogue 6): \`images\` gives one per address, exactly as the text writes it: \`{ src }\` or \`{ file }\`, with \`w\` and \`h\` for its shape before it is there, \`play\` for a video's still. An address with no entry is its alt text, and nothing is fetched from it. \`onOpen(address)\` makes each a button.
- \`names="person:"\` (catalogue 13) draws a link whose address begins so as a name, as in a [MessageField](/message-field): \`[@Ana](person:ana)\`. Its tap is \`onLink\` too. \`size\` is the running text's, 12 to 20, with all the rest in its measure.
`,
  CodeView: `
- The host colours the code in the app's editor theme for the \`language\` given (unknown or null: plain), and draws \`diff\` itself.
- \`select\` sends the line tapped, numbered from \`startLine\`.
- \`numbers\` (catalogue 6, with \`lineNumbers\`) gives each line the number to show, or null for none: a pull request's patch then shows the file's own lines. \`select\` and \`highlight\` still count from \`startLine\`.
- Past 200,000 characters the host cuts at a line end and says so.
`,
  Timestamp: `
- The VM has no \`Intl\` and no clock that ticks for the screen: the host formats the time in the person's locale and keeps it current (every second for \`elapsed\`, every minute for relative times).
- \`at\` is milliseconds since the epoch; null draws nothing.
- \`size\` (catalogue 6) makes \`elapsed\` a large clock that counts up: its digits' size, 16 to 120, shrunk to fit the width, as [Countdown](/countdown)'s. The other styles ignore it.
`,
  Avatar: `
- With no \`hue\`, the colour comes from the name: the same name is always the same colour, on every host.
- \`solid\` (catalogue 13) fills the face with the whole hue, under dark initials in both themes.
`,
  TextField: `
**The text belongs to the host.** Each edit of the person reaches \`onChange(text)\`; \`value\` is only a write, sent with the count of edits the field had seen, and the host drops it when the person typed again meanwhile (and never writes during IME composition). Keep \`value\` in a signal that \`onChange\` updates:

\`\`\`tsx
const [url, setUrl] = createSignal('')
<TextField value={url()} keyboard="url" imeAction="go" onChange={setUrl} onSubmit={(text) => go(text)} />
\`\`\`

- A single-line field with no \`imeAction\` submits on Enter (Done).
- \`iii.ui.focus(ref)\` gives it the focus; \`autofocus\` takes it once, when it first shows on the top card.
- A TextField can't sit in a List template.
- \`role\` (catalogue 6) writes the text in that role, over a plain line, with no box: a name edited in place. Label, hint and error stay.
`,
  MessageField: `
**The text belongs to the host, and so does the caret.** Each edit is \`onChange(text, [from, to])\`, and a caret that moves alone is one too, with the same text. Places count as a string's \`length\` does. \`value\` is a write, as [TextField](/text-field)'s: a string, or \`{ text, caret }\`. \`replaceRange(text, range, by)\` gives one with the caret after what came:

\`\`\`tsx
const [text, setText] = createSignal<string | MessageText>('')
const [caret, setCaret] = createSignal<TextRange>([0, 0])

const take = (name: string) => {
  const next = replaceRange(words(), asked().range, \`@\${name} \`)
  setText(next)
  setCaret(next.caret) // a write is never told back
}
\`\`\`

- **It is the words alone**, with no box, no line and nothing that shows its focus: put it in a [Card](/card), \`kind="raised"\`, with its buttons below it. A button pressed there leaves it its focus and what is selected.
- One line tall at rest, it grows to \`maxLines\` (8) and then scrolls.
- \`look\` says how parts of the text you were given look: \`mark\` (the signs themselves), \`strong\`, \`em\`, \`strike\`, \`code\`, \`link\`, \`name\`, \`quote\`. No app reads the text to find them. Until your next ones come, the app moves the ones it has with what is typed, so work them out from the text and nothing else. At most ${catalog.limits.maxFieldRuns}.
- \`keys\` are yours only while you ask for them: \`arrowup\`, \`arrowdown\`, \`enter\`, \`tab\` and \`escape\` while a list is open, each as \`onKey(key)\`. The person's own way with the arrows is back as soon as it is null.
- **Enter submits on a keyboard with keys, and Return makes a new line on one drawn on the screen**, so keep a button that sends. Shift and Enter is always a new line. \`onSubmit(text)\` comes for an empty text too, and empties nothing: write \`''\`.
- \`takesFiles\` takes what is pasted or dropped on its card, by the rules of [\`iii.files.pick\`](/api#the-persons-files), as \`onFiles(files, refused)\`. Send each with \`sendTo\`.
- A MessageField can't sit in a List template or in a widget. At most ${catalog.limits.maxFieldChars.toLocaleString('en-US')} characters: more is cut.
`,
  Switch: `
- The person's change shows at once; if the app doesn't take it (\`checked\` stays), the SDK sends the app's value back.
`,
  Segmented: `
- The choice shows at once; if the app keeps \`selected\`, the SDK puts it back.
`,
  Checkbox: `
- A tap on a mixed box (\`indeterminate\`) sends \`change [true]\`.
- \`strike\` draws a checked label struck through and muted: a done to-do.
`,
  List: `
A List has no node per item. Its items live on the host, sent in splices, and up to four templates describe a row, with props bound to item fields:

\`\`\`tsx
interface Tab { key: string; kind: 0 | 1; title: string; url?: string }
const tabs = createList<Tab>({ key: 'key', kind: 'kind' })

<List
  source={tabs}
  templates={[
    (row) => <ListRow title={row.title} subtitle={row.url} onPress={(item: Tab) => select(item.key)} />,
    (row) => <Text role="micro" text={row.title} />,
  ]}
  empty={<EmptyState title="No tabs" />}
/>
\`\`\`

- A template runs **once**: \`row.title\` is \`{"$item": "title"}\` on the wire. The host formats nothing, so compute the strings a row shows into the item.
- Handlers inside a template get the item first. A handler whose event has arguments (\`onLink\`, \`onChange\`) takes them only; wrap it in \`itemHandler\` to get the item too.
- \`createList({ key, kind? })\` has \`items()\`, \`set\`, \`splice\`, \`update(key, patch)\`, \`remove(key)\` and \`get(key)\`; only what changed travels. Keys must be unique.
- \`onEndReached\` fires as the last five items come into view, once per item count: load the next page there.
- \`anchor="bottom"\` opens at the end and stays there as items arrive (a chat), and a few of them stand at its bottom; \`onStartReached\` asks for older items, and the host keeps the rows in view where they are when you splice them in at 0.
- **Drag and drop**: Lists with the same \`dragGroup\` take each other's rows; the List under the drop hears \`onDrop(key, index, source)\`. The drop is optimistic: splice both lists in \`onDrop\` itself, then call the worker, and put the item back on a failure.
- \`TextField\`, \`List\`, \`RemoteScreen\`, \`Sheet\` and \`Lanes\` can't sit in a template: the host draws a placeholder there.
- \`fit\` (catalogue 4) is for a [Widget](/widget)'s body: no scrolling; the host draws the rows that fit in the List's box, then one "+N more" line. Outside a Widget it is ignored.
`,
  ListRow: `
- 56 tall with a subtitle, 48 without; \`subtitleMono\` draws an id or an address in Geist Mono, cut in the middle; any other subtitle is cut at its end.
- \`subtitleTone\` (catalogue 6) gives the subtitle a colour, for the reason under a name: "1 check failed" in danger. The words say it too, never the colour alone.
- \`leading\` replaces the icon; \`trailing\` holds badges, buttons or a timestamp.
- \`compact\` (catalogue 13) makes it 36 tall on a wide window, 48 with a subtitle, with round corners 8 from the sides: a list beside something. In a narrow one a row is touched, and stays as it is. \`titleWeight\` is \`semibold\` for the ones with news.
- \`titleLines\` (catalogue 6) lets a title that is a sentence take up to three lines before it is cut.
`,
  Card: `
- \`tone\` (catalogue 3) draws the edge and a faint fill in that tone: attention for a question waiting, danger for a failure, success, accent.
- With \`onPress\` the whole card is a button.
- \`kind\` (catalogue 13): \`quiet\` has no edge and a soft fill, for a quote or a thing inside of a thing; \`raised\` stands over the page with a shadow and no padding of its own, for a [MessageField](/message-field) or a list over it; \`plain\` has nothing to see but a ground under the pointer, for a message that is held or a row of your own.
- \`flush\` (catalogue 13) takes the padding away and cuts what is in it by the corners: a picture from edge to edge.
`,
  Lanes: `
- **The host decides the layout.** Columns side by side when at least two of \`laneWidth\` fit its width (sharing it when all fit), else one lane per page under tabs. Don't pick it from \`iii.env.windowClass\`: a ListDetail's list column is narrower than the window.
- In pages, \`onSelect\` says which lane the person moved to; in columns it doesn't come. Keep \`selected\` for the lane you want in view.
- Each lane is usually a List with a \`dragGroup\`, so cards move between lanes.
- \`folded\` (catalogue 8) makes strips of some lanes, side by side only. A tap on a strip is \`onSelect\`: set it back to false to open it. What folds a lane is yours, a button or a menu. A card dropped on a strip goes to the end of its List.
- \`marks\` (catalogue 8) stand before the titles: an icon in a tone, or a block in a state and a hue. The title says the same.
`,
  Chart: `
- Pressing or dragging along the plot shows the readout (with a mouse, hovering does); letting go sends \`select [index]\`.
- \`series\` is \`number[]\` or \`number[][]\`; \`null\` values are gaps. Past 8 series or 512 points the host keeps the first series and the last points.
- \`curve\` (catalogue 4) is how a line or an area joins its points: \`smooth\` (the default) is a monotone curve through every point that never overshoots them, so a flat run stays flat and a peak stays where the data is; \`straight\` is segments. A gap breaks the curve, a lone point is a dot, and bars ignore it.
- \`ahead\` (catalogue 6, bars) has the points still to come, in the shape of \`series\`: hollow bars after a line at now, on the same scale. \`onSelect\` counts them after those of \`series\`. With \`live\`, a bar turns solid when its time comes, by the host's clock; move it into \`series\` when you next send them.
- An area's fill fades from its line (about 52 %, 24 % with several series) down to the plot's bottom, the same in light and dark, and every line is drawn over every fill.
- \`zeros\` (catalogue 6, bars) draws a point of 0 as a small tick, so that "there was none" doesn't look like "not read" (null). Bars that share a slot have one tick, when all that was read there is 0. A bar that isn't 0 is then at least 3 dp tall, so that one error among sixty still shows. With \`live\`, the empty points that time adds have no tick until you send a 0 there.
- **The way ahead on a line** (catalogue 8): \`ahead\` goes on from the last point, dashed, and \`cone: { series, low, high }\` says how sure it is. \`marks\` stand on a line at \`x\`, a point of \`series\` and on into \`ahead\`, or between two: \`due\` a diamond, \`lands\` a disc. An app that declares less keeps the line without it.
- \`endLabels\` say where each line stands now, \`ticks\` name the axis (the months) while \`labels\` stay the readout's, and \`yLabels={false}\` leaves the range and its hairlines out.
- Bars take \`highlight\`, the first point in full, with the ones before it paler, and \`values\`, each number over its bar, all or none.
- An entry \`none\` in \`hues\` is as a missing one here. A thing with no colour takes the tone \`muted\`.
`,
  Stat: `
- The sparkline keeps the last 120 points; with \`onSelect\` it scrubs like a Chart. Its line or area is always smooth.
- \`chart="backdrop"\` (catalogue 4) puts the series behind the Stat, edge to edge, from just below the text down to the Stat's bottom edge: the text never sits on the chart. The Stat takes the height its parent gives it (a weighted child, a Row with \`align="stretch"\`, a Widget's body) and the chart takes what the text leaves; at its natural height it is 32 tall, and with less than about 24 left it is not drawn and the text stays. \`seriesKind\` still picks line, area or bars.

\`\`\`tsx
<Row gap={8} height={120} align="stretch">
  <Stat weight={1} label="CPU" value="24" unit="%" hue="blue" series={cpu} chart="backdrop" />
  <Stat weight={1} label="Memory" value="18.4" unit="GB" hue="purple" series={ram} seriesKind="line" chart="backdrop" />
</Row>
\`\`\`

- On a page it needs \`catalog: 4\`; in a widget's view it needs nothing more (a widget is catalogue 4). A host of catalogue 3 draws the sparkline under the text instead.
`,
  Steps: `
- \`select\` sends the step tapped. Horizontal steps scroll sideways and keep the active one in view.
- \`end\` in an item (catalogue 6) is a few words at the end of its title's line, a time as \`14:22\`, in the vertical form that isn't \`compact\`.
`,
  Waveform: `
- With \`onSelect\`, a tap or a drag moves the playhead; letting go sends \`select [fraction]\`, 0 to 1.
- \`source="mic"\` (catalogue 6) draws the app's own recording while it runs ([iii.mic](/api#the-microphone)): \`peaks\`, \`progress\`, \`markers\` and \`onSelect\` are ignored, and with no recording it is a row of dots.
`,
  Badge: `
- \`solid\` (catalogue 13) with a \`hue\` fills it with the whole hue, under a dark number in both themes: how many are new. Without a hue it changes nothing.
`,
  Chip: `
- \`count\` (catalogue 13) stands after the text, in the code face: how many chose it. A screen reader hears it after the text.
`,
  Page: `
- \`onPress\` (catalogue 13) is a press on the title with its subtitle: what the page is about.
- A Page is a page as a card's root (or a ListDetail's detail): the top bar has the chevron on a pushed page, an X on a modal one, nothing at the root.
- \`top\` and \`bottom\` stay put while the body scrolls: a search field, a composer.
- Elsewhere a Page draws only its body.
- \`shortcuts\` (catalogue 6) are keys for whoever has a keyboard: \`[{ id, keys, label }]\`, \`keys\` as \`j\`, \`shift+j\`, \`mod+enter\` (\`mod\` is Cmd on Apple's systems, Ctrl elsewhere), and \`onShortcut(id)\`. A key is the character it writes in the person's layout, and one without \`mod\` or \`alt\` does nothing while a field has the focus. A press counts once: a key held down doesn't repeat it, but for the bare arrows (\`arrowdown\`), which move. With a [ListDetail](/list-detail) side by side, those of the Page around it and of the detail's Page both work, the detail's first. A phone shows nothing of them: never the only way to do something.
`,
  ListDetail: `
- **Wide**: the list (360 wide) beside the detail, or \`emptyDetail\` while nothing is open. With \`listFill\` the list takes the whole width until a detail opens.
- **Compact**: the list; \`showDetail\` puts the detail over it, and Back closes it with \`onDismiss\` (set \`showDetail\` false there).
`,
  Sheet: `
- Shown while \`open\`; the person closing it is \`onDismiss\` (set \`open\` false there). It opens again only on a later \`open\`.
- The host brings the inset at the sides: a content with a padding of its own there sits further in than the title.
`,
  Message: `
What the Chat shows where a function of the worker ran, in place of the row of the call, whichever agent ran it. Declare it with \`defineMessage\` and list it in \`defineApp({ messages })\`:

\`\`\`tsx
const report = defineMessage({
  id: 'report',
  of: ['reports::render'],
  reads: ['reports::cover'],
  params: ({ input, output }) => {
    const made = output as { id?: string } | null
    return made?.id ? { id: made.id, name: String(input.name) } : null
  },
  text: (all) => (all.length === 1 ? \`Made \${all[0].name}\` : \`Made \${all.length} reports\`),
  view: () => {
    const m = useMessage<typeof report>()
    return (
      <Band padding={16} gap={8}>
        <Image file={{ fn: 'reports::cover', payload: { id: m.items()[0].id } }} aspect={1.6} />
        <For each={m.items()}>{(r) => <Text role="strong">{r.name}</Text>}</For>
      </Band>
    )
  },
})

defineApp({ pages: { root: Root }, messages: [report] })
\`\`\`

- **One answer, one message**, where the first of its calls was. \`params\` runs in the worker's VM on each call that is over (\`when: 'started'\`: from its first moment) and \`items()\` has what it made of them, equal ones once; null leaves a call out. That one, and a call that failed, keep their rows.
- **\`text\`** is the message in words: found, copied, read aloud, and shown where the view can't be. With nothing of either, the rows of the calls are there as ever.
- **The host draws the frame**: rounded corners that cut the body, 300 to 660 dp wide, as tall as its body up to ${catalog.limits.maxMessageHeight} dp, where it is cut. On Android the limit grows with the person's letters, up to twice (${2 * catalog.limits.maxMessageHeight}). The padding is the view's. Nothing scrolls, and another height comes at once with other calls, else at most once a second, never under a finger.
- **\`useMessage()\`** gives \`items()\`, \`width()\` and \`session\`; \`useSurface()\` says where a view that a [Widget](/widget) also uses is drawn.
- **By itself it changes nothing**: it starts because somebody reads a conversation. What it calls, and the function of an [Image](/image)'s, a [Compare](/compare)'s or a [Video](/video)'s file, is named in \`reads\`, and only reads; any other is \`forbidden\` until a touch, which counts for 5 s. So are words for the clipboard, and a file of the person's that begins to go (\`sendTo\`); one that began on a page goes on. A file is judged by the message it is in; a call can't be, since a worker has one script: it has the \`reads\` of all its messages, and waits for nothing while a page or a widget of the worker's is open. A [RemoteScreen](/remote-screen) isn't drawn in a message.
- **It asks nothing**, as a widget, but for a link: within 5 s of a touch \`iii.openUrl\` asks and opens the web, and opens an address of the worker's own (\`iii://<ns>/…\`) where the app shows it, without a question.
- At most four are live in a conversation, the ones on screen; the others are their last picture.
- The build writes the declarations next to the bundle (\`native.messages.json\`) for the worker's descriptor. An app of an older catalogue shows the rows of the calls.
`,
  Band: `
- The colour and the ink are the worker's tile's, in the light and in the dark theme: text, icons and buttons in it need no tone. The tones that mean something (danger, success) are the ink too, so say it in words.
- A \`primary\` Button in it is filled with the ink, its words white on black or black on white, never the worker's colour; the others are a wash of the ink.
- A Band in a Band is a shade deeper. One, at the foot of a [message](/message), is enough.
- \`ground="black"\` is for words over a picture or a [FileFace](/file-face): near-black with light ink in both themes, as wide as its words with \`alignSelf="start"\`.
- \`fill="#F68D1F"\` (catalogue 13) is a colour of your own, the same in both themes: the answers of a question, each in its own. The ink is black or white, whichever is read better on it. For corners put it in a \`Card flush\`.
`,
  FileFace: `
- It fills the box it is in, so give that a height: a \`Column\`, a \`Box\`, a piece of a [Mosaic](/mosaic).
- With a \`key\` in \`file\` the app keeps what it read, and the face is there at once the next time. \`size\` saves a call for a log and a sound, and for what is too large to read at all.
- Its colours are the kind's, the same in both themes. Words over it go on a \`Band\` with \`ground="black"\`.
- \`pictures\` are lighter copies of a picture, or a frame of a film: without one a film shows its ending and a play sign.
- It says nothing when it can't read: the ending and the name stand there, as they do until it has.
- **What may hold keys is never read**: \`.env\`, \`id_rsa\`, \`server.pem\`, \`credentials.json\` and the other names of \`face.secretNames\` are their ending and their name, also when the page calls the file something else and its \`payload\` has such a \`key\`, \`path\` or \`name\`.
`,
  FileView: `
- \`key\` in \`file\` says which version it is: the etag, or the size and the time it was last written, together. By a name alone the app would show yesterday's file. Give the version in \`payload\` too where the function takes one.
- One reads on a page, the first; another one is its file's icon and name. It fills the box it is in, so give it \`weight\` or a height.
- \`rest\` is for one beside a list: nothing is read until the arrow keys have stopped for 300 ms.
- A PDF of up to 100 MB is copied before its first page, with how far it is and a Stop; a text has its first megabyte, and up to ten when the person asks.
- It shows a file whose name says that it may hold keys, because the person opened it, and keeps nothing of it. A [FileFace](/file-face) never reads one.
- Your script hears of a step (\`onStep\`) and of a failure (\`onError\`), never of what is in the file. A picture is an [Image](/image), a recording a [Video](/video), a text that you made a [CodeView](/code-view).
`,
  Mosaic: `
- The rule says how large the first pieces are, one by one, and the rows after them, over and over. \`row\` is a part of the Mosaic's height on a computer, and of a column on a phone.
- The items are a \`createList\`'s, as a [List](/list)'s: \`splice\` one in and only that one goes out.
- A press on a piece that isn't the first is \`onSelect\`: set \`lead\` to it, and it goes to the first place. A press on the first is \`onOpen\`. Without \`onSelect\` every press opens.
- What comes while the person is further down waits behind a small button (\`arrived\`): nothing moves away under them.
- Few things, each in its own place, are [Tiles](/tiles); things of one size are a List.
`,
  Head: `
- For a [message](/message) that is about a thing with a name. The glyph and the name are the worker's when nothing is given.
- It brings its own height and padding: put it first in a \`Column\` with no gap, and the rest under it.
- \`onPress\` makes a link of the code alone, the way to the thing's own page: \`iii.openUrl('iii://<ns>/…')\`.
- One small control fits at its end: a \`small\` Button, or an IconButton.
`,
  Places: `
- \`onSelect(index)\` turns each other place into a button. Ask the worker to move the thing there, and set \`at\` when it answered: the sheet goes to it by itself.
- Name the places as people do, in the order things go through them, and only the few that say where the thing stands: before, now and after.
- The children are its title at the top and one line at the foot, who has it or what comes next.
`,
  Crew: `
- An i that is there is done, the outline of one is to come, a cross in the place of its head failed. \`active\` nods: use it for what runs now, and only that.
- The figures don't say how many there are: say it in words beside them (4 of 5 checks passed), and in \`label\`.
- With \`axis\` they stand on a line with its hours under it, and their own labels aren't drawn.
`,
  Widget: `
A widget is a small view of a worker on the iii app's Home, next to its pages. Declare it with \`defineWidget\` and list it in \`defineApp({ widgets })\`; its view renders one \`Widget\`, the way a page renders one \`Page\`:

\`\`\`tsx
const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory and temperature',
  sizes: ['S', 'M', 'L'],
  params: {
    metrics: param.many(['cpu', 'ram', 'temp'], { label: 'Metrics', default: ['cpu', 'ram'], max: { S: 1, M: 2, L: 3 } }),
    window: param.one(['1m', '15m', '1h'], { label: 'History', default: '15m' }),
  },
  view: () => {
    const w = useWidget<typeof machine>()
    return (
      <Widget subtitle={w.params().window} badge="24%">
        <For each={w.params().metrics.slice(0, w.max('metrics'))}>{(m) => <Stat label={m} value="24" unit="%" />}</For>
      </Widget>
    )
  },
})

defineApp({ catalog: 3, pages: { root: Root }, widgets: { machine } })
\`\`\`

- **Sizes.** S is one cell (1 × 1), M two side by side (2 × 1), L a square of four (2 × 2), XL four columns by two, only where Home has four columns or more (elsewhere the host draws it as L). \`size\` is the one it is added at (default M, or its first size).
- **The host draws the frame.** The header is the declaration's icon, then \`title\` (default: the declaration's), \`subtitle\` and \`badge\`. \`tone\` colours the badge, and the frame too when it is attention or danger. A tap opens \`open\` (default \`root\`) with \`openParams\`, on the worker's app.
- **Nothing scrolls.** The body fills the rest of the cell and is cut at its edge: a Scroll there is a plain column. Use a [List](/list) with \`fit\` for rows: the host draws the ones that fit, then "+N more".
- **\`useWidget()\`** gives \`size()\`, \`box()\` (the body's box under the header, in dp), \`params()\` (filled in from the declaration's defaults) and \`max(key)\`, a many parameter's limit at the current size. A new size or new parameters come in place, without a remount.
- **Parameters** are the widget's form on Home: \`param.one\`, \`param.many\` (ordered, with \`min\` and a \`max\` per size), \`param.toggle\`, \`param.text\`, \`param.number\` and \`param.from(fn)\`, whose options come from a function of the worker's own namespace answering \`{ options: [{ value, label, detail? }] }\`, called when the form opens. \`when: { key: value }\` shows a parameter only while another is shown and has that value (or, a many, contains it); \`sizes: ['L', 'XL']\` shows it only at those of the widget's sizes, the one it is at or the one the form is setting. A parameter the form hides keeps its value, and the view still gets it, so the view decides what a value means at a size:

\`\`\`tsx
layout: param.one(['tiles', 'chart'], { label: 'Layout', default: 'tiles', sizes: ['L', 'XL'] }),
threshold: param.number({ label: 'Warn at', unit: '%', default: 85, when: { layout: 'chart' } }), // hidden with layout at S and M
\`\`\`

- An invalid \`sizes\` fails the build: it must be a non-empty list of the widget's sizes, in S M L XL order, without repeats. So does a \`when\` that leads back to its own parameter.
- **A widget asks nothing.** Home draws no dialog: \`iii.ui.confirm\`, \`actionMenu\` and \`prompt\`, \`iii.openUrl\`, \`iii.share\` and \`iii.saveFile\` from a widget are \`forbidden\` at once, in every catalogue. Open a page that asks (\`open\`, or \`iii.nav.push\` in an app of catalogue 6), or ask on the button itself: the first press turns its text into the question, the second says yes. A request is a widget's when no page of the app is open. The one question a widget may lead to is the app's own about the microphone, before [iii.mic](/api#the-microphone) records.
- The same widget can be on Home several times with other parameters: each one is its own mount.
- The build writes the declarations next to the bundle (\`native.widgets.json\` beside \`native.js\`) for the worker's descriptor, so Home lists the widgets before the app runs; an invalid declaration fails the build.
- A widget is catalogue 4 whatever the app's pages declare: a host of catalogue 3 shows the app's pages and no widgets.
`,
  RemoteScreen: `
- Configured only from the script: frames and gestures go between the worker and the native view, never through the VM. \`wire\` names the functions (\`frames\` is the one the host observes); each must be in the app's namespace.
- \`region\`, \`point\` and \`zoom\` (catalogue 6) are the [Image](/image)'s, on the device only: the remote notices nothing. A tap still goes to the place it touches.
- With \`mode="view"\` and no \`zoom\`, in an app of catalogue 6 on, it takes no touch unless it has \`onLongPress\`: a drag scrolls the page and a tap is its Card's press.
- When the worker refuses a gesture, the app shows its words: the same ones at most once in 5 s, other ones at once, in the place of the last.
- **What the person does reaches the worker in the order it was done**, from the iii app that draws catalogue 6 on, as does the next point. Keys and text wait for the answer of everything before them; a press, a long press or a scroll for that of the keys and text before it. So a function of \`input\` answers as soon as the act is done, not when its page has loaded.
- **An \`input\` answers with an error only when the act didn't happen**: an error throws away everything that already waits behind it, or what was typed after a press on a field would land in another one. An act that never left does the same: nothing goes out more than 15 s after the person did it, and a long press so late isn't told. The app says so once, and what the person does from then on goes as ever. The error is one that the function itself answers, its own \`timeout\` too. A call that got no answer in 15 s, lost its connection once it had left or was ended by the engine may have happened: the app says that once, and it counts as answered and drops nothing.
- \`foot\` (catalogue 9) leaves the lowest dp of the node to a bar of yours: the page is laid out that much shorter, and under it the app goes on with the colours of its lowest row. \`onDrag(way)\` says which way a finger scrolls the page, for a bar that makes room. \`mark\` outlines a part of the picture, in fractions, and dims the rest, as on an [Image](/image).
- From the iii app that draws catalogue 9 on, one that is scrolled out of sight stops by itself and starts again as it comes near, its last picture there meanwhile.
- **The web previews here don't stream a remote browser**: they draw a placeholder frame where the screen would be.
`,
  Slider: `
- \`onChange\` follows the finger (a slow script gets the latest value, not a backlog) and \`onCommit\` comes once, when it lets go: show in the first, save in the second. While the finger holds it, the host ignores \`value\`.
- With neither handler it takes no touch: a level to read. Arrow keys and a screen reader step by \`step\`, each a change and a commit.
`,
  TimePicker: `
- The value is a wall-clock string with no zone: \`HH:mm\`, \`YYYY-MM-DD\` or \`YYYY-MM-DDTHH:mm\`, and \`onChange\` gives the same. The worker turns it into an instant, in the zone of the schedule or \`iii.env.timeZone\`.
- The platform's own picker, open in the page (not a button that opens one); a desktop host types the parts and shows a month for a date.
`,
  Sentence: `
- A gap is \`{ id, text, label? }\`; a tap on it is \`onSelect(id)\`. Open your editor under the Sentence (chips, a TimePicker) and set \`active\` to the gap being edited.
- Without \`onSelect\` it is text to read, with the gaps underlined.
- \`step: true\` on a gap (catalogue 8) puts a minus and a plus around it: \`onChange(id, by)\` says which, -1 or 1, once for each tap. Nothing moves until you set the new \`text\`; \`min\` and \`max\` turn a sign off. \`{ text, tone }\` with no \`id\` is a word in a tone.
- It wraps at spaces, inside a slot too. Write a slot that is to stay whole with no-break spaces (\`\\u00a0\`).
`,
  DataGrid: `
- Its rows come as a List's do: a \`createList\` as \`source\`, so only what changed travels. A column's \`value(row)\` reads its cell (default: the field \`id\`); a list is drawn as how many items it has, an object as its keys.
- The script sorts (\`onSort(column)\`, then the \`sort\` prop) and filters (\`onFilter(column, value)\`, then the summary's \`selected\`), on the worker when it holds more rows than the app.
- **A compact window has no header**: each row is a card with the first three columns. Put the sort and the filters above the grid (a Meter, a menu) when \`iii.env.windowClass\` is \`compact\`.
- Not for a List template.
- \`checked\` (catalogue 6) has the keys of the rows marked: give an array, empty at first, and each row has a box. A box shows at once, then \`onCheck(keys)\` has all of them, also those a filter hides: set \`checked\` to what you keep. Shift and a click mark a range; the header's box marks what is loaded (a wide window).
- \`tone(row)\` in a column (catalogue 6) gives the cell a colour, from the row alone as \`value\` does. When it depends on more, a limit the person sets or the time, give a new function when that changes: every row is asked again and only the ones that changed go out. Columns made anew with the same functions ask no row. The cell's words say what is wrong, never the colour alone.
`,
  Countdown: `
- **Send the moment, not the text.** \`until\` is epoch ms; the host counts down on its own clock, only while the node is on screen and the app in front, and works it out again when the app comes back.
- \`onEnd\` comes once per \`until\`, when it reaches zero; not for an \`until\` that had already passed (a script that reloads on end would loop).
`,
  Timeline: `
- Marks are \`{ id?, at, for?, state? }\`: solid once past, hollow before, turning by themselves; \`state\` says \`failed\`, \`running\` or \`missed\`. Colour is never the only sign.
- A schedule too frequent to draw takes \`band: { every }\`, with only its failures as marks.
- Times of day and days are the \`zone\`'s (an IANA name; none = the device's). **Don't work out a day's start in the script**: the VM has no time zones, so ask the worker, with \`iii.env.timeZone\`.
- \`labelWidth\` lines the lanes up with a Chart under them.
- \`muted: true\` on a track (catalogue 6) draws all of it in the muted ink, whatever its hue: a job that is switched off, a monitor that is silenced. Say so in its \`detail\` too: a screen reader doesn't.
- \`nowLabel\` (catalogue 6) puts words in now's chip in place of the time, and \`detailTone\` on a track colours its detail, for the lane that asks for attention.
- **\`spans\`** on a track (catalogue 8) are stretches of work: \`{ id, from, to, due?, lands?, parts?, label?, detail?, who? }\`, a capsule with what is done of it. \`lands\` after \`due\` is a dashed tail in the late tone. With \`items\` it is a block for each ticket instead, as in [Blocks](/blocks), and an \`id\` that asks in two lanes is joined by a line.
- Spans that overlap go on lines of their own and the lane grows: give the Timeline no height inside a Scroll, or a \`weight\` and it scrolls under its axis.
- In a track with spans \`onSelect\` has three arguments, \`(track, span, item)\`, each null when the tap wasn't on one.
- \`end\`, \`parts\`, \`lead\`, \`detailIcon\`, \`asks\` and \`n\` (catalogue 8) say in the column of labels how far a track is and who waits. \`months\` names the months over the days; steps of days count from the first midnight not before \`from\`, so begin on a Monday to read Mondays.
`,
  Dial: `
- \`value\` is minutes from midnight (0 to 1439). Without it and with \`now\`, the hand is the clock's.
- With \`onChange\` or \`onCommit\` the person turns the hand, in steps of 5 minutes; arrow keys and a screen reader move it by 15.
- Marks at the same minute stack inwards, on up to four rings.
`,
  HeatGrid: `
- A cell is \`{ r, c, level?, dots?, tone?, label?, dim? }\`; one not named is empty. \`label\` is what a screen reader and the readout say: write it, as a cell's colour says nothing to them.
- \`onSelect(row, column)\` comes for any cell, an empty one too.
- \`cell\` (catalogue 8) is the small form: squares at least that wide, with no words. When the weeks don't all fit the first ones are left out, so put the newest last. \`ink\` draws \`level\` in the ink, for a count of things that have a colour each, and \`ahead\` in a cell is a day that hasn't come.
`,
  ValueView: `
- **\`undefined\` is not set, \`null\` is JSON's null**: the value travels in a box of one (the \`value\` type), so the host tells them apart.
- \`onEdit(path, value)\` gives a path as an array of keys and indexes (a key may hold a dot); \`withValueAt(value, path, next)\` applies it and \`valueAt(value, path)\` reads a place. The value keeps the JSON type it had.
- The host never guesses a date or a choice: say so with \`hints\` (\`kind: 'time'\`, \`options\`, \`decimals\`, \`note\`); \`null\` in a hint's path is every item of a list.
- No keys or items are added or removed here: give the person a button for that.
- \`tone\` in a hint (catalogue 6) colours the value while it is read, not while it is edited: put what is wrong in its \`note\`.
`,
  Diff: `
- The host finds the changes: send both values whole. Not set on one side is a key created or deleted; \`null\` is a value.
- \`max\` lines, then how many more; \`path\` compares only what is under it.
- \`kind="words"\` (catalogue 6) is for texts people wrote: one text with what went struck through and what came marked, word by word, in the size \`role\` gives. Where the new word comes right after the old one, the host draws a space between them that neither text has. Past 2,000 words of difference, all of the old goes and all of the new comes.
`,
  Treemap: `
- The layout is squarified, the same on every host. An item of value 0 has no tile but stays in what a screen reader reads.
- A tap selects (\`onSelect\`); a tap on the selected tile, or a double tap, is \`onOpen\`: show what is inside.
- \`heat\` (0 to 1) is how strong the hue is, never the only sign of anything: say it in \`detail\` too.
`,
  Flow: `
- Two or three columns of nodes, and links from a node to one of the next column; a ribbon is as wide as its \`value\`.
- A \`selected\` node lights its own links and the nodes at their other ends: what a third node did with it is not known.
- Narrower than 560 dp it shows one node at a time, with what comes in and what goes out.
`,
  Divider: `
- \`now\` (catalogue 5) is the line of the present between the rows of a schedule, with the current time in a chip, kept current by the host.
`,
  Button: `
- \`onHold(phase)\` (catalogue 6) is for a button that works while it is held: \`start\` after 250 ms, \`out\` when the finger slides away (letting go now cancels), \`back\`, and at the end \`release\` or \`cancel\`, always one of them. A shorter press is \`onPress\`, as always; a held one sends neither \`onPress\` nor \`onLongPress\`.
- With a keyboard, Enter or Space held does the same, and Escape cancels; a screen reader has Hold, then Let go and Cancel, as actions.
- When the button leaves the page while it is held, hides (\`visible\`), loses its row or stops listening, the handler gets its \`cancel\` all the same.
- \`keys\` (catalogue 6) writes the key that does the same at the button's end, on the desktop only. It is a hint: the Page's [shortcuts](/page) do the work.
`,
  IconButton: `
- \`onHold\` (catalogue 6) works as on [Button](/button#notes): a round button to hold and talk is an IconButton with a \`size\`.
`,
  Video: `
- \`src\` is a file of the worker, as [Image](/image#notes)'s \`file\`: \`{ fn, payload?, key? }\`, up to 100 MiB, asked for by the app in parts and in any order (a bar moved along skips ahead). MP4 with H.264 plays everywhere; WebM where the device does.
- **Nothing is fetched before the person taps it**, or before \`at\` asks for a moment: give a \`poster\` (a data URI) and \`seconds\`, so they know what it is.
- \`marks\` are the moments worth going to, ticks on the bar: \`{ at, label?, tone? }\`, in seconds.
- \`at\` goes to a moment, loading the recording if it never played. Give it the mark somebody picked, **never what \`onTime\` says**: the bar would be pulled back while the person watches. For the same mark twice, listen to \`onTime\` and keep it in a \`createSignal(null, { equals: false })\`.
- One Video plays at a time, and none in the background. In a widget it is its poster. Not for a List template.
- **In a [message](/message)** it plays too, and one without a \`poster\` shows its key frame nearest to 1 s, for which the app reads the start of the file (at most ${catalog.limits.maxCoverBytes / 1024 / 1024} MiB of it) once the message has been on screen for a moment. When no frame comes there is a dark box with the file's type.
`,
  HtmlView: `
- **Sealed**: the page's own script and style run, and nothing else: no connection to anywhere, no cookies or storage, no camera, no files, no navigation, and no way to the iii app or its engine. What a page needs has to be in it (a data URI, an inline script).
- \`onLink(href)\` is a link the person pressed, as the page wrote it; it goes nowhere by itself. Hand it to \`iii.openUrl\`, which asks first. A link to a place in the same page (\`#costs\`) scrolls there and says nothing.
- \`html\` for a page the script has, \`src\` (a file of the worker) for one it doesn't need to read: at most ${catalog.limits.maxHtmlChars.toLocaleString('en-US')} characters either way.
- \`onError\` says \`stopped\` when the page doesn't answer and \`crashed\` when it died: the app goes on, with a Try again in the box.
- **A page can go and come back.** Six live at once in view, in the whole app; one more shows its \`label\` and Show. Up to two more live on out of view, the last two seen, and a device may let go of them after a minute; one let go of opens again as new. Nothing should live only in the page.
- **Out of sight it is silent**, whatever its script starts, Web Audio too, and what sounded goes on when it is back. No page has \`speechSynthesis\`, and on an iPhone or an iPad a frame inside the page has no Web Audio.
- **Its history is its own**: \`pushState\` and \`replaceState\` keep their state, also with a query or a place as the address (\`?tab=2\`, \`#costs\`; another path isn't promised), and back and forward go along them. On an iPhone or an iPad \`location\` stays \`about:blank\`: a report with tabs reads where it is from \`history.state\`.
- It is told the app's light or dark (\`prefers-color-scheme\`) and is white until it draws. It is 400 dp high with neither \`height\` nor \`weight\`.
- **Don't count on typing in it**: on Android a page can still have a name looked up, which could carry a word out, so there it takes no text from the person. Buttons and filters by taps work everywhere; what the person writes goes in a [TextField](/text-field).
- For text an agent wrote, [Markdown](/markdown) looks like the rest of the app and scrolls with it: keep this for pages with a script.
- **\`page\`** (catalogue 7) lays it out at a size of its own, \`{ w, h?, radius? }\` in dp, whatever the box's, and draws it as large as fits, never larger than its size: \`innerWidth\` and the media queries read \`w\`. With no \`h\` it is as tall as the box lets it. A new value doesn't load the page again.
- **\`resize\`** (catalogue 7) gives it a handle at each side, between \`min\` and \`max\`, that stops by itself near a stop's \`w\`. \`onFrame(w, h, scale)\` says the size as it is, also while a handle moves; \`onEnd(w, h)\` once, where it was let go. What the person set stays until \`page\`'s signal is set again, also to the value it had: make the object anew.
- \`cover\` (catalogue 7) is a picture of the page, drawn until its first frame. \`fold\` draws the soft shadow of a foldable's middle.
`,
  Meter: `
- With \`onSelect\` (catalogue 5) a tap on a segment, or on its legend entry, sends its index, also for the one already selected: the script decides whether that takes the filter off. \`selected\` keeps its colour and dims the others.
- \`tones\` (catalogue 6) puts a segment in a tone over its hue, its dot in the legend too.
- \`states\` (catalogue 8) draws each segment as a part of one thing: give them all the same hue and \`max\` the total, and what they leave is to do. A thing with no colour takes \`tones\` of \`muted\`.
`,
  Canvas: `
- **The app has the camera.** The script never hears of a frame: \`onRegion(x, y, w, h, zoom)\` says where the surface came to rest, whoever moved it. Places are in units, dp at zoom 1; \`x\` grows to the right in every language.
- **A tap selects nothing by itself**: \`onPress(board, x, y)\` has the board (null for none) and where on it, in fractions; set \`selected\`. \`onSelect(id)\` is a title, an arrow key or a label; \`onOpen(pin)\` a pin, a \`done\` one smaller and as easy to tap; \`onPlay(board)\` the arrow in the title of a \`playable\` board, for you to set \`playing\` (without it the arrow is part of the title). A double tap goes to the board, or to all, and still says its first tap.
- **\`view\`** goes to all of it, to some boards, to a part of the world, or a step larger (\`{ by: 1.35 }\`), **each time its signal is set**, to the same place too: make the object anew. One made in the JSX goes out when it changes. It holds until the person moves the surface: all stays all as boards come, and the room made for \`bar\` stays when the selection goes. A new Canvas with none shows all.
- **\`files\`** is one picture at several widths, each with \`w\`, its own width in px: the app fetches the narrowest that is wide enough, once the surface rests. Three or four, each twice as wide as the last, with a \`key\` each.
- Boards are told apart by \`id\`: one that is there with another place slides to it. For another drawing draw a new Canvas (\`<Show keyed>\`), with its \`view\` signal inside, or its boards walk from one to the other.
- \`bar\` is a row of buttons the app keeps by the selected board, and out of the way while the surface moves. \`inset\` is the room taken by what you draw over the surface: what is placed goes in what is left.
- \`playing\` puts a board's live page in its place, sealed as an [HtmlView](/html-view#notes)'s, while the surface rests. A tap beside it is \`onPress\` and Escape \`onDismiss\`; the script stops it with null, and then the page is gone. A board that starts to play out of view, or with its page under half its size, is gone to: no \`view\` is needed.
- \`mode="point"\` while the person says where: a crosshair, and every tap at once. \`mode="still"\` for a few boards inside a page that scrolls: it takes taps and no drag.
- Up to ${catalog.limits.maxCanvasBoards.toLocaleString('en-US')} boards, ${catalog.limits.maxCanvasLabels} labels and ${catalog.limits.maxCanvasPins} pins. It is 400 dp high with neither \`height\` nor \`weight\`. In a widget and in a List template: its label.
`,
  Compare: `
- \`before\` and \`after\` are files of the worker, as [Image](/image#notes)'s \`file\`. The frame takes the after's shape; \`aspect\` is the room before it is there: without it the page jumps.
- No event says where the line is: \`at\` puts it somewhere, and where the person left it stays until \`at\` is another value. A drag up or down belongs to what holds it.
- \`fold\` on a foldable held as a book: the before on one page, the after on the other, whatever \`mode\` says.
- \`region\` ([x, y, w, h] in fractions of a picture) shows a part of both, in a frame of its shape: begin at what changed, with a button that sets it to null for all of it. It moves there; the line stays where the person put it.
- With a \`height\`, \`fit="cover"\` fills it from the picture's top: a phone's screen in a low frame. In a widget it is the after alone.
`,
  Blocks: `
- \`label\` is required: a screen reader hears it and none of the blocks. Say the count in words beside it too.
- More than fit, or than ${catalog.limits.maxBlocks}: the last ones give way to +N. It takes no touch: put it in a Card or a row.
- It draws well in a [widget](/widget) and in a List template.
- With a \`hue\` (catalogue 8) it is a block per ticket: \`done\` full, \`review\` lighter, \`doing\` with diagonal lines, \`todo\` the empty track. \`hue="none"\` is a hue too, the muted one; without \`hue\` it is as in catalogue 7, in the ink.
- \`size="square"\` wraps to as many rows as it needs, each block \`side\` dp wide. One block alone is a project's colour beside its name.
- With \`onSelect\` (catalogue 8) a tap picks the block with an \`id\` under it, or the nearest. \`ask\` draws a line around the one that waits for the person, \`live\` a dot in the one somebody is on; give both a \`label\`, which the readout and a screen reader say.
`,
  Pin: `
- \`state\`: \`draft\` (a ring), \`waiting\` (dashed), \`doing\` (an arc that goes round), \`done\` (full, with a check in place of the number). \`hue\` takes the ink's place.
- It takes no touch: the row does. On a [Canvas](/canvas) the same numbers are \`pins\`, and \`onOpen\` says which was tapped.
- \`size\` (catalogue 8) is 16 to 40 dp: a milestone's number beside its name, the same one as on its arc of a [Ring](/ring).
`,
  Ring: `
- \`label\` is required and has to say it all: in a small Ring \`detail\` goes first, then the number, and a screen reader hears no arc's length.
- \`parts\` are \`{ state, value }\`, in any order. What they leave of \`total\` is to do, and nothing that is there is too small to be seen.
- An arc is as long as its own \`total\`, or as \`value\` when it has one: for the steps of a plan, give each 1. \`arcs={[]}\` is a dotted circle (none yet), and no \`arcs\` no outside at all.
- \`onSelect(id)\` is a tap on an arc and \`onSelect(null)\` one in the middle. The middle says what you write in \`text\`, \`unit\` and \`detail\`.
- \`numbers\` puts each arc's \`n\` on it from 160 dp on, as a [Pin](/pin) does beside its name.
- It draws well in a [widget](/widget) and in a List template, where it takes no touch.
`,
  Road: `
- Dates are epoch ms, and the words are yours: write them with the worker's or the app's own formatter, and say in \`label\` that it is late.
- Late is by days, never by hours. On the same day the diamond stands for both. With no \`due\` there is no day to be late for, and the disc is in the ink.
- When \`due\` and \`lands\` are near each other their words move apart, and \`due\` is cut before \`lands\` is.
- It takes no touch, and draws well in a [widget](/widget) and in a List template.
`,
  Tiles: `
- **It goes by its own width**, not the window's: don't ask \`iii.env.windowClass\`. The last layout whose \`from\` fits holds, so begin with the narrowest.
- \`ids\` are one per child, in the order of the children, so a \`For\` in the middle needs its ids in the middle. A child that a layout doesn't name isn't drawn and keeps its state.
- Give it a \`weight\` or a \`height\` and the rows with \`grow\` share what is left; it scrolls when nothing is. In a Scroll it is as tall as its tiles.
- The Tab key and a screen reader follow the layout, not the order of the children.
- Not in a List template. In a [widget](/widget) it is cut, never scrolled.
`,
  Spine: `
- The order is yours: the host knows no dates here. \`items\` are one per child, in the order of the children.
- The child stays a child: a Card with buttons, a line of text, a whole [Blocks](/blocks). Put it in a Scroll, as it is as tall as its rows.
- \`mark\` is said in words to a screen reader: due, done, waits for you, now. \`dot\` says nothing.
- It is the [Timeline](/timeline) of a phone: show one or the other by \`iii.env.windowClass\`.
`,
}
