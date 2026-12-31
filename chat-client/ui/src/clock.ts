/** Whether times are written as 9:00 AM: as the person chose for the whole console, else (`system`) as here. */
export const twelveHours = (clock: string, here: boolean | undefined): boolean =>
  clock === 'system' ? here === true : clock === '12h'
