/**
 * The chrome (header, sidebar, chat pane, the shadcn sheets) once remapped
 * the console's ink and surface tokens onto Tailwind's raw neutral ramp
 * here. Every token now aliases the design-system palette in
 * `src/index.css` (`--background`, `--card`, `--muted`, …), so the chrome
 * reads it like everything else and there is nothing left to remap. The
 * name stays so a surface root can still carry it; it applies no classes.
 */
export const NEUTRAL_SURFACE = ''
