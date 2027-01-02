/**
 * The clock the test host's watchdog looks at. Like a phone, it stops a step of the script that takes more than 250 ms,
 * and by the wall: on a busy machine a step waits for its turn, and a test fails by chance. Here that clock goes by the
 * script's own work and by nothing else. QuickJS looks at it once in 10,000 of its steps, and each look moves it on by
 * `LOOK`, on every machine and however busy it is. On a VPS with other work to do they took 1.3 ms, and under 2.7 nine
 * times in ten. What QuickJS does in one go, as reading a long JSON, counts for next to nothing.
 *
 * (The script's own clock, its timers and its `Date`, is another one: `host.tick` moves it.)
 */
export const LOOK = 2.5

/** From here on `Date.now` of this process is that clock. What it gives puts the machine's back. */
export function byWork(): () => void {
  const wall = Date.now
  let now = wall()
  Date.now = () => {
    now += LOOK
    return now
  }
  return () => {
    Date.now = wall
  }
}
