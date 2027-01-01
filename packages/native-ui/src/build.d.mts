import type { Plugin } from 'esbuild'

/** A worker namespace (`browser`), as the app accepts it. */
export declare const NS_PATTERN: RegExp

export interface ReadyInfo {
  sdk: string
  catalog: number
  features: string[]
  pages: { name: string; modal: boolean; fullScreen: boolean }[]
  /** Catalogue 4: the widget declarations (absent when the app has none). */
  widgets?: WidgetDeclaration[]
  /** Catalogue 10: the message declarations (absent when the app has none). */
  messages?: MessageDeclaration[]
}

/** A widget as `ready.widgets`, `native.widgets.json` and the descriptor carry it. */
export interface WidgetDeclaration {
  id: string
  title: string
  icon: string
  blurb: string
  /** Absent, as `size`, for one with no place on the Dashboard. */
  sizes?: ('S' | 'M' | 'L' | 'XL')[]
  size?: 'S' | 'M' | 'L' | 'XL'
  catalog: number
  params: Record<string, unknown>[]
  /** Catalogue 10, absent for the Dashboard alone. */
  places?: ('dashboard' | 'context')[]
  context?: { of: string; on?: string; pip?: true; reads?: string[] }
}

/** A message as `ready.messages`, `native.messages.json` and the descriptor carry it. */
export interface MessageDeclaration {
  id: string
  of: string[]
  when: 'done' | 'started'
  catalog: number
  reads?: string[]
}

/** `native.js` → `native.widgets.json`. */
export declare function widgetsFileOf(outfile: string): string
/** `native.js` → `native.messages.json`. */
export declare function messagesFileOf(outfile: string): string

export interface BuildResult {
  /** Absolute path of the bundle written. */
  outfile: string
  /** Its size in UTF-8 bytes. */
  bytes: number
  /** sha256 of its UTF-8 bytes, lower-case hex (the descriptor's `bundle.hash`). */
  sha256: string
  /** Size warnings (above limits.bundleWarnBytes, and above limits.bundleFailBytes with a `failBytes` of its own). */
  warnings: string[]
  /** The `ready` the bundle sent in the smoke run (null with `smoke: false`). */
  ready: ReadyInfo | null
  /** The widget declarations (empty without widgets or without the smoke run). */
  widgets: WidgetDeclaration[]
  /** Where they were written (`widgetsFileOf(outfile)`), or null when the app has none. */
  widgetsFile: string | null
  /** The message declarations (empty without messages or without the smoke run). */
  messages: MessageDeclaration[]
  /** Where they were written (`messagesFileOf(outfile)`), or null when the app has none. */
  messagesFile: string | null
}

export interface BuildOptions {
  /** The app's entry (TSX/TS), which calls `defineApp`. */
  entry: string
  /** Where the bundle goes, e.g. `dist/native.js`. */
  outfile: string
  /** The worker's function namespace (`browser`): calls and observers are limited to it. */
  ns: string
  /** Default true. */
  minify?: boolean
  /** Run the bundle in the test harness before writing it (default true). */
  smoke?: boolean
  /**
   * The size this app's build fails above, in bytes: for one that is really
   * bigger. Default limits.bundleFailBytes; at most limits.maxBundleBytes.
   */
  failBytes?: number
  /**
   * Leave `testTag` out of the bundle on the SDK's elements that only show
   * something and listen to nothing (Text, Row, Column…). Default false:
   * every tag ships. An app's tests build their own bundle without it.
   * A list does that too, and takes it off the app's own components of these
   * names: those that hand it on to nothing but such an element.
   */
  dropTestTags?: boolean | readonly string[]
  /**
   * Write what JSX hands a component in fewer bytes: about 14 for its
   * children, about 7 for each other prop that is read by a getter. They are
   * the getters JSX would have, defined as the component is made, which
   * takes a few percent more time to draw; where a prop is read by a getter
   * and another isn't, `Object.keys` gives the plain ones first. A choice
   * between two values written out has no memo around its condition, and
   * letters outside ASCII are written as themselves (the bundle is UTF-8).
   * Default false.
   */
  shortChildren?: boolean
  /**
   * Leave the catalogue's tables (props, slots, what each catalogue added)
   * of the components that aren't in the bundle out of it: about 200 bytes
   * each. A component is in it when the app's code
   * can come to it: in JSX, in a map of components, or any of them through
   * `import * as Ui`. One that is made by its name alone
   * (`createElement('Video')` of `@iii-dev/native-ui/renderer`, `<video>`)
   * fails the build, with that name. Default false.
   */
  dropUnusedTypes?: boolean
  /**
   * Write a string that is in the bundle many times (`"center"`) once, and
   * read it by a short name elsewhere, where that saves 100 bytes or more in
   * all: 15 KiB of an app of 640, whose first start takes 2 % longer. The
   * build fails if the bundle doesn't read the same, node by node, with each
   * string back at its place, and where it has a direct `eval` or a `with`.
   * Not for code that reads a function's own text (`f.toString()`): that is
   * another one, and the build can't see it. Default false.
   */
  shareStrings?: boolean
  /**
   * This app never asks for the person's files, though it has the words
   * `files` and `pick` for something else: the code of `iii.files` (0.9 KiB)
   * stays out of the bundle. The build fails if the app has `iii.files` or
   * `files.pick` in it. Default false: without both words it is left out anyway.
   */
  dropFiles?: boolean
  /** Keep rebuilding on changes; pairs with the worker's III_<NS>_NATIVE_UI_WATCH poller. */
  watch?: boolean
  log?: Pick<Console, 'info' | 'warn' | 'error'>
}

export declare function buildNativeUi(options: BuildOptions & { watch?: false }): Promise<BuildResult>
export declare function buildNativeUi(options: BuildOptions & { watch: true }): Promise<{ stop(): Promise<void> }>
export declare function buildNativeUi(options: BuildOptions): Promise<BuildResult | { stop(): Promise<void> }>

/** The size limits and the smoke run on a built bundle; throws when it must not ship. */
export declare function checkBundle(
  source: string,
  options?: { ns?: string; smoke?: boolean; failBytes?: number; checkIcons?: boolean },
): Promise<{ bytes: number; warnings: string[]; ready: ReadyInfo | null }>

/** The esbuild plugin of the build (JSX through babel-preset-solid, universal). */
export declare function nativeUiPlugin(
  options?: Pick<BuildOptions, 'dropTestTags' | 'shortChildren' | 'dropUnusedTypes' | 'dropFiles'>,
): Plugin
