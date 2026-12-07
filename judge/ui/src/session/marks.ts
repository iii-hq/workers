/**
 * The marks of the judges people know by their logo, painted the way the
 * model picker paints a provider's: as a CSS mask filled with the current
 * colour (or the brand's), so no script or style in the image can run and
 * the glyph follows the theme. A judge without a mark gets a glyph.
 *
 * The registry publishes no logos, so these ship with the picker: the same
 * OpenAI mark the openai provider declares to the router, Cloudflare's and
 * GitHub's marks (Simple Icons, CC0), laya's arc from its repository, and
 * TypeSafe's figure from its site icon, as a small alpha mask. Decider and
 * SemIf are open projects with no mark of their own, so they carry GitHub's.
 * A judge worker that one day declares its own mark would replace its entry
 * here.
 */

const OPENAI_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/></svg>'

const CLOUDFLARE_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M16.5088 16.8447c.1475-.5068.0908-.9707-.1553-1.3154-.2246-.3164-.6045-.499-1.0615-.5205l-8.6592-.1123a.1559.1559 0 0 1-.1333-.0713c-.0283-.042-.0351-.0986-.021-.1553.0278-.084.1123-.1484.2036-.1562l8.7359-.1123c1.0351-.0489 2.1601-.8868 2.5537-1.9136l.499-1.3013c.0215-.0561.0293-.1128.0147-.168-.5625-2.5463-2.835-4.4453-5.5499-4.4453-2.5039 0-4.6284 1.6177-5.3876 3.8614-.4927-.3658-1.1187-.5625-1.794-.499-1.2026.119-2.1665 1.083-2.2861 2.2856-.0283.31-.0069.6128.0635.894C1.5683 13.171 0 14.7754 0 16.752c0 .1748.0142.3515.0352.5273.0141.083.0844.1475.1689.1475h15.9814c.0909 0 .1758-.0645.2032-.1553l.12-.4268zm2.7568-5.5634c-.0771 0-.1611 0-.2383.0112-.0566 0-.1054.0415-.127.0976l-.3378 1.1744c-.1475.5068-.0918.9707.1543 1.3164.2256.3164.6055.498 1.0625.5195l1.8437.1133c.0557 0 .1055.0263.1329.0703.0283.043.0351.1074.0214.1562-.0283.084-.1132.1485-.204.1553l-1.921.1123c-1.041.0488-2.1582.8867-2.5527 1.914l-.1406.3585c-.0283.0713.0215.1416.0986.1416h6.5977c.0771 0 .1474-.0489.169-.126.1122-.4082.1757-.837.1757-1.2803 0-2.6025-2.125-4.727-4.7344-4.727"/></svg>'

/** laya's arc and dots (NandhaKishorM/laya, assets/logo-lockup-dark.svg), squared. */
const LAYA_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 10 44 44" fill="currentColor"><path d="M 22.141 13.458 A 21.0 21.0 0 1 0 42.500 50.187" fill="none" stroke="currentColor" stroke-width="5" stroke-linecap="round"/><circle cx="48.213" cy="42.609" r="2.782" opacity="0.977"/><circle cx="49.456" cy="33.958" r="2.527" opacity="0.939"/><circle cx="46.696" cy="26.535" r="2.291" opacity="0.893"/><circle cx="41.336" cy="21.918" r="2.067" opacity="0.839"/><circle cx="35.242" cy="20.694" r="1.852" opacity="0.78"/><circle cx="30.173" cy="22.422" r="1.642" opacity="0.716"/><circle cx="27.294" cy="25.889" r="1.438" opacity="0.648"/><circle cx="26.902" cy="29.558" r="1.239" opacity="0.576"/><circle cx="28.43" cy="32.075" r="1.043" opacity="0.5"/><circle cx="30.702" cy="32.69" r="0.85" opacity="0.42"/><circle cx="32" cy="32" r="2.35"/></svg>'

const GITHUB_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12"/></svg>'

/** TypeSafe's figure, 48×48, white on transparent: an alpha mask. */
const TYPESAFE_PNG =
  'iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAYAAABXAvmHAAADXklEQVR42tVaMWhUQRC9wgMjIRwHQTkCprjCXBEhBE4JSAqbgNooKNgEtFDQNgQ0IGojcggRYhMQu4DaKFxjEQQL4QgmRWKR4gQTDIZDgiSBb/GdhVkYxpm9n5x//97C47i7/bv7Zmdn3u7+XBzHuRRRBpxOs4+0Gs4D7gC2ADuAB4C+biEwCqjH/5YGYCxkAn1o6Z1YL78BTwDHQyMwDliOk5d1wMUQCBwDTAtWbzA3WhTcKgLMAvqzInABsMQGtQ2YIu5ky0uysDfYM598E+hHy0VsIMbCQ6QeJ2B/LwFeMXfyRmACO6RlF3APLZxLQMDmB68EBgBzgH3S8R/AAmBEeeY5qfueEfRK4DKgyaz+EzCp1D8JmFdcrOybwCAbyD7ORLlN9tXKD1zkI74IUEv9wjUg1Rt2hMkZIcx+y4LAumL1G4LVzQCvskTXcCS1zAjMHkAqaFLDfD+fFQHuNiuAiqO9IWUm9tAYxawJ2Ahl5EVPAlfj5TOq2UwJUP1TxQX++gBCbw8j3YBvAjM4aJ6ld9lvRrXeZQv+Js4cX9wTPgmYznoxzkuuQndmUrtllBwRC8XjPgnQbPyB/LfGfNvVrsn8m0q73gh0KubqPgicYRqphi4UPIGCIg/s5mQ0ZAJVhySgmmkaM3JQBCKUCjzWmw7uA1qCrAiKALfyFNukVIQ8ECSBd5hdpfq9mKRaoRAoCRly2dGoUaEvhN1YLSsCmmuYAT7GcyFb7xyqUe5qD4VzUa8EqGt8ZwNcwr3xMxRhMdvIa642RuoZ2XEibQLUcvU2YXQTyeaF53vwP+6Wa2ygqRGw2v6WItjqyoY/CXnqlqkSsDiFlrPFdH5Usbp0WvEFn2kKbtn0QSDJVBtZ8VE5rSiSSLfgmJlMCJjBPRL00qJyyXEEcB3wNQQC5nOVDaIl7JOlo/palgSuoYCLhLuCapt2hh2uVvBFoKUcI7ou94p4sr0tnE4kOiv6nwSShlN6Wrcq7JunWYb3SmDLkcRybTZEh7rF7JTAWzaIJp6J5h3XUivCAj/0PXKnBErKXcAbPJqnKlW7lqqEcM16RbCsmY3bOCM8vm9gds6HdNFdUKzMQ+M8zlywrxpcEqKLVamT3fKyh4nvT3GPEOGWcrCb3laxOIszkloffwE82H2W2n4PzQAAAABJRU5ErkJggg=='

export interface JudgeMarkImage {
  /** The `mask-image` value. */
  mask: string
  /** The brand's colour, when the model picker would paint it so; else the text colour. */
  color?: string
}

const svgMask = (svg: string) => `url("data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}")`

const MARKS: Record<string, JudgeMarkImage> = {
  typesafe: { mask: `url("data:image/png;base64,${TYPESAFE_PNG}")`, color: '#e551ba' },
  openai: { mask: svgMask(OPENAI_SVG) },
  clef: { mask: svgMask(CLOUDFLARE_SVG), color: '#f38020' },
  laya: { mask: svgMask(LAYA_SVG), color: '#2a78d6' },
  decider: { mask: svgMask(GITHUB_SVG) },
  semif: { mask: svgMask(GITHUB_SVG) },
}

/** The judge's logo, when it has one people would know. */
export function judgeMarkImage(provider: string | undefined): JudgeMarkImage | undefined {
  return provider ? MARKS[provider] : undefined
}
