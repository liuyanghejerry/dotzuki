import type { WindowHost } from './web-host.js'
export interface Panel {
  cancel(): void
  update(): void
  reshape(): void
  bits(): number
}
export function installPanel(runner: object, canvas: HTMLCanvasElement, menu: HTMLButtonElement,
  cancel: () => void, zh: boolean, host: WindowHost,
  preview: { root: HTMLElement, hint: string, metrics():object, onLayout(value:unknown):void }
): Panel
