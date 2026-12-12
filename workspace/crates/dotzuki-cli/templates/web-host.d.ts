export interface WindowHost {
  send(value: object): boolean
  update(): void
  preview(name: string): void
  cancel(): void
  dispose(): void
}
export function installWindowHost(runner: object, root: HTMLElement, canvas: HTMLCanvasElement,
  options: {preview: boolean, zh: boolean, rotate(value:string):void, inspect(value:unknown):void, focus(active:boolean):void}
): WindowHost | null
