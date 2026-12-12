/** Where the site lives: behind the iii.dev proxy at /components (next.config.ts basePath). */
export const BASE_PATH = '/components'

/** The canonical origin (agent routes print absolute URLs). */
export const SITE_ORIGIN = 'https://iii.dev'

export const SITE_URL = `${SITE_ORIGIN}${BASE_PATH}`

export const SITE_NAME = 'iii native-ui components'

export const SITE_DESCRIPTION =
  'The catalogue of native-ui, the TSX a worker ships to draw its own screens in the iii app: every component with live examples, its props, events and slots, the icons, the protocol and the iii API.'
