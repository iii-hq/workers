import HAD from './had.json' with { type: 'json' }

/**
 * What the SDK has and a widget that an agent wrote doesn't, with what the
 * agent does instead. The compiler says these words (`src/check.rs`).
 *
 * This keeps a mistake from being drawn. What keeps a hostile script in is the
 * host, which lets a widget reach `widget::call` and `widget::feed` alone (see
 * the wire contract in cockpit/docs/widgets.md).
 */
const LEFT_OUT = {
  defineApp: 'End the file with the component: export default function Main() { … }',
  defineWidget: 'End the file with the component: export default function Main() { … }',
  defineMessage: 'End the file with the component: export default function Main() { … }',
  Message: 'The app draws the frame and the title: start with a Column.',
  Widget: 'The app draws the frame and the title: start with a Column.',
  useWidget: 'Main gets { place, width() } in its props.',
  useMessage: 'Main gets { place, width() } in its props.',
  useSurface: 'Main gets { place, width() } in its props.',
  usePage: 'Main gets { place, width() } in its props.',
  useNav: 'A widget is one page: show and hide parts of it with <Show>.',
  Page: 'A widget is one page, in the app\'s own frame: start with a Column.',
  ListDetail: 'A widget is one page: show the detail in the place of the list with <Show>.',
  Sheet: 'Nothing of a widget is over the app: show and hide parts of it with <Show>.',
  HtmlView: 'Draw with the components of the SDK.',
  RemoteScreen: 'A widget sees no other screen.',
  Video: 'A widget has no files of its own. Draw with the components of the SDK.',
  Canvas: 'A widget has no files of its own. Draw with the components of the SDK.',
  Compare: 'A widget has no files of its own. Draw with the components of the SDK.',
  applyProps: 'Write it as JSX.',
  applySlots: 'Write it as JSX.',
}

/** What a component takes in the SDK and not in a widget. */
const PROPS_LEFT_OUT = {
  'Image.file': 'A widget has no files of its own.',
}

/** The words a prop takes in the SDK and not in a widget. */
export const WORDS_LEFT_OUT = {
  TextField: { keyboard: ['password'] },
}

/** What else of the SDK's own a widget may import: every app has all that these need. */
const ALSO = [
  'CATALOG_VERSION',
  'FEATURES',
  'ICONS',
  'IiiError',
  'SDK_VERSION',
  'WIDGET_SIZES',
  'createList',
  'itemHandler',
  'lastPerKey',
  'param',
  'parseUrl',
  'regionAround',
  'valueAt',
  'withValueAt',
]

/**
 * `HAD` is what a widget may have, by the numbers of the SDK's catalogue: the last of the props that every component has,
 * and of each component the last prop of its own, the last slot and its events. A new prop or slot comes after the last; an
 * event has one number for all the components, and one of today's may come to another. The hosts go by the same file, and
 * stop a script that draws anything else (the wire contract). So what a later catalogue adds to the SDK is no widget's until
 * it is there: one that had it would ask for an app that there isn't.
 */
const NEWER = 'It came to the SDK after widgets did, and no app takes it from one yet. cockpit::widgets::guide says what there is.'

/** Why no widget has what the SDK itself exports as `name`, if none has. */
export const whyNot = (name) => LEFT_OUT[name] ?? (name in HAD.types || ALSO.includes(name) ? undefined : NEWER)

/** The prop that hears an event. */
const handler = (event) => `on${event[0].toUpperCase()}${event.slice(1)}`

/** The props that no widget has, with why: as `Component.prop`, or by the name alone where no component has it. */
export function propsNotHad({ types, commonProps, events }) {
  const number = Object.fromEntries(events.map(({ name, tag }) => [name, tag]))
  const common = commonProps.filter(({ tag }) => tag > HAD.commonProp).map(({ name }) => name)
  const own = types.flatMap((type) => {
    const had = HAD.types[type.name]
    if (!had) return []
    const later = [
      ...type.props.filter(({ tag }) => tag > had.prop).map(({ name }) => name),
      ...type.slots.filter(({ slot }) => slot > (had.slot ?? -1)).map(({ name }) => name),
      ...type.events.filter((event) => !had.events.includes(number[event])).map(handler),
    ]
    return later.map((prop) => `${type.name}.${prop}`)
  })
  return { ...Object.fromEntries([...common, ...own].map((name) => [name, NEWER])), ...PROPS_LEFT_OUT }
}
