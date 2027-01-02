import type { Plugin } from 'vite'

/**
 * KaTeX's stylesheet names each font in three formats. Every browser the
 * console runs in takes the first, woff2; the other two would only add 0.8 MB
 * to the program.
 */
export function mathFonts(): Plugin {
  return {
    name: 'iii-math-fonts',
    enforce: 'pre',
    transform(code, id) {
      if (!/\/katex\/dist\/katex(\.min)?\.css(\?|$)/.test(id)) return
      return code.replace(
        /,\s*url\([^)]*\.(?:woff|ttf)\)\s*format\("(?:woff|truetype)"\)/g,
        '',
      )
    },
  }
}
