/**
 * The outlines of Latin letters and digits, and of what stands between digits, of Inter in the weight 600 (SIL Open Font License), as many-sided shapes.
 * For each: its width, then its lines with a blank between two of them, a pair of signs for each corner. A capital is
 * 58 steps tall and stands on step 8. A sign is as many steps as it comes after `#`, and `!` is the backslash.
 */
const ORDER = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+.:h'
const SHAPES =
  "]9e%+0+59K9P+[+Fe HB8B@]~X)e)+C+I,M.Q1S6T:T?RBPFHJMLQQRXO^JbEe ?4343EBDFCH@I<H7E5 >L3L3!A!D[FYGUFPCM~^4.>*I+R/U3X7Z>P>M9J6D4>4:5784<2@1J3Q6W;[A!G!LXPRZRYWV!S`McDf>f9d0_*V(Q'J(=,501~]3e)e)+?+H-M/Q3T7W<YHWTTYQ]JbAe 343!?!EZJVMONEL=I8D5?4~S)e)+O+O4343DLDLM3M3!O!Oe~R)e)+3+3BKBKK3K3!N!Ne~_4.9,>*I+M,R0X7Z?ZICICAPAP=N9J6F4@4965;2A1J3Q6W;[A!F!LYORZRYXV!R`McDf>f9d4b0_*X(S'L(?*:,501~^)e)+3+3DNDN+Y+YeNeNM3M3e~9)e)+3+3e~Q+/1+;*D-I1J5K:KeAeA<@6;35335170?&?'6(3~[)e)+3+3<;EM+Y+BLYeLe:Q3G3e~P)e)+M+M4343e~m)e)+3+3[8IC+L+WI]!!+g+geWeLGH7DG8e~`)e)+3+3X;JN+Z+ZeOeP8JC5e~`4.>*I+R0V3Y8[=!C!L[SYXV]R`NcDf9d4b0_*X(S'L(?*:,501 J6D4<4783>1F3Q6W<!C!H[MWPRRJQAO;~V)e)+3+3?C?G@LBOFRJSOSVQ[O_Gd@e 3G3!@!FYHVHRHNFJ@G~aS0Y8[=!C[QZVW[QaGe<e3a/^+Z)U'O'F(?*:,5107,B*L,Q&[& H>>>F4C4=496694=2E2O5V;[A!G!MXPSRJQCP>M8~W)e)+3+3@>@I+U+IBOFRMSVO^KbEd 3I3!A!D[FYHVHRGNFK@I~W1,<*F+M/R5S:S?QCOFHJ7O4Q3T3W5Z8!=]B!E[GXHURURZP^LbGd?f5e-`)[(V)R*N,K3GDAG?I<H8F6B4=39455281<'<(7*2-/~X&e&!8!8+C+C!T!Te~^4-=*G+O.U4W8X>XeMeM=K9I6E4@3<486594=3e)e);-3/0~]%e:+G+[ePeFG@3;G0e~t%e5+A+ILLYNLW+c+rege_E!5YDQeFe>E;58E0e~!:I%+1+@BN+Z+FIYeMe@P3e'e~!:A:+E+EAZeNe@J1e%e~W(1(+S+S444R^Re(e(!F!~X1.5,:*D+H-L0Q8S=TFRUPZM_IbEd<f4d._)V'J(=+5 D5?394582?2J3S6Z;]@]D[GWHQIJI@G:~E?+?e3e'!'R5!5+~U(2(+P+P474IGNOOTNZL_HbAe7e0c*])Y(T2T2X4[7];]?]C[EXETDPAK~V1,;*E+M0Q6R=OCKGEIJKNOPUOZK`De=f4d-`)Z(U2U3Y6!:]>]C[EWERBO=M6M6E@DCBF@G:D6@3:3462;';(6*2-/~XC6C+M+M6T6T>M>Me@e'>'6 C>2>BY~T1,:*B+I/N5P;OBMHIMDP>Q8P2M4!M!Me+e(G2F7I>ICEF?E;D7A4=39355271;';(6*2-/~V5,?*G,M1Q9R@QFNKHOBQ<Q6N1I2P3V6Z:!?]C!FYGUQUP[M`HcCe9e1b,[(R'D)9+4.0 C4?3:365482<3A5E8H=IAIDGGDH?H;F7~QC!*+5+N!Ne&e&!~V1,;*E+M0Q6R<PBKGFIKLNPPUOZKaDe;f4d-`*Z)U+P.L3I.G*C'>'8*1 B3?2:245282;2?4B8D<EADEBG>G9F6 AN;M8N5P4S3V4Y6!9]>^A]D[EXFSDP~V2,6+;*@+E,I/L2P;RHQVL_HbCe:f2d,_(Y'R(K+F0A7?>@CBHGG@F:C6?4:364372;(;+2./ @H<G8H4J2N1R2V5[8]=]@!DZFVGRFNDJ~Y9>9.B.B>Q>QFBFBV9V9F*F*>~5'+1+15'5~5'+1+15'5 'I1I1S'S~R(+2+2F5K;MAKCFC+M+MGJQCV<V6T2P2e(e".split(
    '~',
  )

/** How tall a capital is, and how far it is to the foot of the line. */
export const CAPITAL = 58
const FOOT = 8

export interface Letter {
  width: number
  /** Closed lines of x, y, x, y…, from the foot of the line up. */
  lines: number[][]
}

const steps = (sign: string) => (sign === '!' ? 57 : sign.charCodeAt(0) - 35)

/** Null: there is no shape for one of them. */
export function letters(words: string): Letter[] | null {
  const found = [...words].map((sign) => SHAPES[ORDER.indexOf(sign)])
  if (found.some((shape) => !shape)) return null
  return found.map((shape) => ({
    width: steps(shape[0]),
    lines: shape
      .slice(1)
      .split(' ')
      .map((line) => [...line].map((sign, i) => steps(sign) - (i % 2 ? FOOT : 0))),
  }))
}
