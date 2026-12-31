/** Whether hours are read as "3 PM". `chosen` is of the whole console; `system`, or none, leaves it to the browser. */
export const twelveHours = (chosen: string | undefined, browser: boolean | undefined) =>
  chosen === '12h' || (chosen !== '24h' && browser === true)
