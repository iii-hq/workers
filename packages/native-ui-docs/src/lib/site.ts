/** Where the site lives: iii.dev/components (next.config.ts basePath). */
export const BASE_PATH = '/components'

/** The canonical origin (agent routes print absolute URLs). */
export const SITE_ORIGIN = 'https://iii.dev'

export const SITE_URL = `${SITE_ORIGIN}${BASE_PATH}`

/** The build iii.dev serves, the only one with its analytics. Read it on the server: a client's bundle has no such variable. */
export const MEASURED = process.env.NATIVE_UI_DOCS_EXPORT === '1'

export const SITE_NAME = 'iii native-ui components'

export const SITE_DESCRIPTION =
  'The catalogue of native-ui, the TSX a worker ships to draw its own screens in the iii app: every component with live examples, its props, events and slots, the icons, the protocol and the iii API.'
