/** What a component page says beyond its props: how the host treats it, and what trips apps up. Markdown. */
export const NOTES: Record<string, string> = {
  Column: `
- A Column that stretches (\`align: 'stretch'\`, the default) fills its blocks across (text, rows, fields, lists); controls with a size of their own (a button, a pill, an icon) keep it unless they say \`alignSelf="stretch"\` or \`width={-1}\`.
- \`weight\` shares the height a Column has: give the scrolling part of a page \`weight={1}\`.
`,
  Row: `
- A child with \`weight\` takes the width the others leave; several weights share it in proportion.
- \`wrap\` flows the children onto more lines, \`gap\` apart both ways.
`,
  Scroll: `
- For content of a modest, known size. A long or growing collection belongs in a [List](/list), which is virtualized.
- \`onRefresh\` arms pull to refresh: the host shows the spinner at once and keeps it until the script sets \`refreshing\` false.
- A vertical Scroll inside another vertical scroller doesn't scroll on its own: it is drawn whole.
`,
  Text: `
- \`role\` picks one of the app's type styles; \`micro\` is the app's small uppercase label, faint unless a tone says otherwise.
- \`overflow="middle"\` cuts a path or an address in the middle, on one line.
- Text that isn't inside a \`Text\` (or one of the components whose children are their text) is not shown.
`,
  Icon: `
- \`name\` is one of the [catalogue's icons](/icons); another name draws a neutral square and logs once.
`,
  Image: `
- Only a data URI (\`data:image/png|jpeg|webp;base64,…\`) of at most 512 KiB decoded: no URLs, nothing fetched. Fetch bytes in the worker and send the data URI.
`,
  Markdown: `
- The host draws CommonMark and GFM (tables, task lists, strikethrough, autolinks). Raw HTML is shown as text.
- **A link never opens by itself.** A tap is \`onLink(href)\`, with the href as the text wrote it (worker data, so \`javascript:\` too). Route your own scheme to \`iii.nav.push\` and hand the rest to \`iii.openUrl\`, which takes only http, https and mailto and asks first. Without \`onLink\`, links do nothing.
- Past 200,000 characters the host draws the start and a note.
`,
  CodeView: `
- The host colours the code in the app's editor theme for the \`language\` given (unknown or null: plain), and draws \`diff\` itself.
- \`select\` sends the line tapped, numbered from \`startLine\`.
- Past 200,000 characters the host cuts at a line end and says so.
`,
  Timestamp: `
- The VM has no \`Intl\` and no clock that ticks for the screen: the host formats the time in the person's locale and keeps it current (every second for \`elapsed\`, every minute for relative times).
- \`at\` is milliseconds since the epoch; null draws nothing.
`,
  Avatar: `
- With no \`hue\`, the colour comes from the name: the same name is always the same colour, on every host.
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
- \`anchor="bottom"\` opens at the end and stays there as items arrive (a chat); \`onStartReached\` asks for older items, and the host keeps the rows in view where they are when you splice them in at 0.
- **Drag and drop**: Lists with the same \`dragGroup\` take each other's rows; the List under the drop hears \`onDrop(key, index, source)\`. The drop is optimistic: splice both lists in \`onDrop\` itself, then call the worker, and put the item back on a failure.
- \`TextField\`, \`List\`, \`RemoteScreen\`, \`Sheet\` and \`Lanes\` can't sit in a template: the host draws a placeholder there.
`,
  ListRow: `
- 56 tall with a subtitle, 48 without; \`subtitleMono\` draws an id or an address in Geist Mono, cut in the middle.
- \`leading\` replaces the icon; \`trailing\` holds badges, buttons or a timestamp.
`,
  Card: `
- \`tone\` (catalogue 3) draws the edge and a faint fill in that tone: attention for a question waiting, danger for a failure, success, accent.
- With \`onPress\` the whole card is a button.
`,
  Lanes: `
- **The host decides the layout.** Columns side by side when at least two of \`laneWidth\` fit its width (sharing it when all fit), else one lane per page under tabs. Don't pick it from \`iii.env.windowClass\`: a ListDetail's list column is narrower than the window.
- In pages, \`onSelect\` says which lane the person moved to; in columns it doesn't come. Keep \`selected\` for the lane you want in view.
- Each lane is usually a List with a \`dragGroup\`, so cards move between lanes.
`,
  Chart: `
- Pressing or dragging along the plot shows the readout (with a mouse, hovering does); letting go sends \`select [index]\`.
- \`series\` is \`number[]\` or \`number[][]\`; \`null\` values are gaps. Past 8 series or 512 points the host keeps the first series and the last points.
`,
  Stat: `
- The sparkline keeps the last 120 points; with \`onSelect\` it scrubs like a Chart.
`,
  Steps: `
- \`select\` sends the step tapped. Horizontal steps scroll sideways and keep the active one in view.
`,
  Waveform: `
- With \`onSelect\`, a tap or a drag moves the playhead; letting go sends \`select [fraction]\`, 0 to 1.
`,
  Page: `
- A Page is a page as a card's root (or a ListDetail's detail): the top bar has the chevron on a pushed page, an X on a modal one, nothing at the root.
- \`top\` and \`bottom\` stay put while the body scrolls: a search field, a composer.
- Elsewhere a Page draws only its body.
`,
  ListDetail: `
- **Wide**: the list (360 wide) beside the detail, or \`emptyDetail\` while nothing is open. With \`listFill\` the list takes the whole width until a detail opens.
- **Compact**: the list; \`showDetail\` puts the detail over it, and Back closes it with \`onDismiss\` (set \`showDetail\` false there).
`,
  Sheet: `
- Shown while \`open\`; the person closing it is \`onDismiss\` (set \`open\` false there). It opens again only on a later \`open\`.
`,
  RemoteScreen: `
- Configured only from the script: frames and gestures go between the worker and the native view, never through the VM. \`wire\` names the functions (\`frames\` is the one the host observes); each must be in the app's namespace.
- **The web previews here don't stream a remote browser**: they draw a placeholder frame where the screen would be.
`,
}
