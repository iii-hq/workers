/**
 * What the SDK has and a widget that an agent wrote doesn't, with what the
 * agent does instead. The compiler says these words (`src/compiler/check.rs`).
 *
 * This keeps a mistake from being drawn. What keeps a hostile script in is the
 * host, which lets a widget reach `widget::call` and `widget::feed` alone (see
 * the wire contract in ../../README.md).
 */
export const LEFT_OUT = {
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
export const PROPS_LEFT_OUT = {
  Image: ['file'],
}

/** The words a prop takes in the SDK and not in a widget. */
export const WORDS_LEFT_OUT = {
  TextField: { keyboard: ['password'] },
}
