/** What takes long is done in parts, and the host has its turn between them. */

export const breath = (): Promise<void> => new Promise((go) => setTimeout(go, 0))

let last = Promise.resolve()
/** One after the other, whoever asks: answers that come together are each read in a step of its own. */
export const turn = (): Promise<void> => {
  last = last.then(breath)
  return last
}
