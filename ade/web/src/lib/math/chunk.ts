/**
 * Everything formulas need, in a chunk of its own: `load.ts` fetches it for
 * the first text with a formula on a device that has them on.
 */
import 'katex/dist/katex.min.css'
import { copyFormulasAsWritten } from './selection'

export { openMathAt, remarkMath } from './remark-math'
export { typeset } from './typeset'

document.addEventListener('copy', copyFormulasAsWritten)

/** The two faces nearly every formula uses. They come from the console. */
export async function fontsReady(): Promise<void> {
  try {
    await Promise.all(
      ['1em KaTeX_Main', 'italic 1em KaTeX_Math'].map((face) =>
        document.fonts?.load(face),
      ),
    )
  } catch {
    // Without them a formula is drawn in the browser's own.
  }
}
