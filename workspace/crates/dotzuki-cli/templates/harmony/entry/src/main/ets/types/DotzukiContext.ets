export default interface DotzukiContext {
  regions(input: number[]): number[];
  hostEvent(event: string): boolean;
  hostData(channel: number, after: number): ArrayBuffer | undefined;
  panel(after: number): string | undefined;
  panelAction(revision: number, action: number): void;
  touchConfigure(values: number[]): void;
  touchLayout(): number[];
  touchEvent(kind: number, id: number, x: number, y: number): number;
  start(pack: Uint8Array, save: string): boolean;
  cancelPointer(): void;
  pointerClick(x: number, y: number): void;
  setInput(inputBits: number): void;
  pause(): void;
  resume(): void;
  exportSave(): Uint8Array | undefined;
}
