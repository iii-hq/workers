/* Load this with `import('@/components/ui/terminal')`, when a terminal is
   first shown: a static import from an always-loaded module would put the
   engine's code in the console's first visit. */
export { SharedTerminal, type SharedTerminalHandle } from './SharedTerminal'
