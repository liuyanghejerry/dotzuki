import { preferences } from '@kit.ArkData';
import { vibrator } from '@kit.SensorServiceKit';
import { i18n } from '@kit.LocalizationKit';
import { util } from '@kit.ArkTS';
import DotzukiContext from '../types/DotzukiContext';

const SAVE_STORE = 'dotzuki-game';
const SAVE_KEY = 'save-v1';
const PAD: number = 8;
const THUMB: number = 10;
const PAD_ARROWS: string[] = ['→', '←', '↑', '↓'];
const PAD_ARROW_X: number[] = [0.38, -0.38, 0, 0];
const PAD_ARROW_Y: number[] = [0, 0, -0.38, 0.38];

interface GamePanel {
  kind: string;
  text: string;
  rows: string[];
  selected: number;
  enabled: boolean;
  back: boolean;
  extra: string | null;
  advance: boolean;
}

interface Snapshot {
  revision: number;
  panel: GamePanel;
}

@Entry
@Component
struct Index {
  private native: DotzukiContext | undefined;
  private inputBits: number = 0;
  private saveTimer: number = -1;
  private panelTimer: number = -1;
  private revision: number = 0;
  private finger: number = -1;
  private startX: number = 0;
  private startY: number = 0;
  @State regions: number[] = [0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 0, 0];
  @State panel: GamePanel = {
    kind: 'idle', text: '', rows: [], selected: 0, enabled: false, back: false, extra: null, advance: false
  };
  @State pad: boolean = true;
  private saving: boolean = false;
  @StorageLink('touchInsets') @Watch('configure') insets: number[] = [0, 0, 0, 0];
  @StorageLink('gameActive') @Watch('updatePlayback') active: boolean = true;
  @State editing: boolean = false;
  @State controlScale: number = 1;
  @State inset: number = 0;
  @State lift: number = 0;
  @State controlOpacity: number = 0.35;
  @State mirrored: boolean = false;
  @State floating: boolean = false;
  @State haptics: boolean = false;
  @State viewWidth: number = 0;
  @State viewHeight: number = 0;
  private visible: boolean = true;
  private canvasReady: boolean = false;
  private saveStore: preferences.Preferences | undefined;
  private optionsStore: preferences.Preferences | undefined;
  private context2d: CanvasRenderingContext2D = new CanvasRenderingContext2D(new RenderingContextSettings(true));
  private lastSave: string = '';

  async startGame(context: DotzukiContext): Promise<void> {
    const host = this.getUIContext().getHostContext();
    if (!host) throw new Error('dotzuki cannot access the ability context');
    const pack = await host.resourceManager.getRawFileContent('game.dzpk');
    this.saveStore = await preferences.getPreferences(host, SAVE_STORE);
    const save = await this.saveStore.get(SAVE_KEY, '') as string;
    if (!context.start(pack, save)) {
      throw new Error('dotzuki native runtime failed to start');
    }
    this.native = context;
    this.revision = 0;
    this.refreshPanel();
    if (this.panelTimer !== -1) clearInterval(this.panelTimer);
    this.panelTimer = setInterval(() => {
      if (this.visible && this.active && !this.editing) this.refreshPanel();
    }, 33);
    this.optionsStore = await preferences.getPreferences(host, 'dotzuki-touch-v1');
    this.controlScale = this.optionsStore.getSync('scale', 1) as number;
    this.inset = this.optionsStore.getSync('inset', 0) as number;
    this.lift = this.optionsStore.getSync('lift', 0) as number;
    this.controlOpacity = this.optionsStore.getSync('opacity', 0.35) as number;
    this.mirrored = this.optionsStore.getSync('mirrored', false) as boolean;
    this.floating = this.optionsStore.getSync('floating', false) as boolean;
    this.haptics = this.optionsStore.getSync('haptics', false) as boolean;
    this.configure();
    this.updatePlayback();
    this.lastSave = save;
    if (this.saveTimer !== -1) clearInterval(this.saveTimer);
    this.saveTimer = setInterval(() => { this.persistSave(); }, 500);
  }

  async persistSave(): Promise<void> {
    const store = this.saveStore;
    if (!store || this.saving) return;
    const bytes = this.native?.exportSave();
    if (!bytes || bytes.length === 0) {
      return;
    }
    const decoder: util.TextDecoder = util.TextDecoder.create('utf-8');
    const save: string = decoder.decodeToString(bytes);
    if (save === this.lastSave) return;
    this.saving = true;
    try {
      await store.put(SAVE_KEY, save);
      await store.flush();
      this.lastSave = save;
    } finally { this.saving = false; }
  }

  text(en: string, zh: string): string {
    return i18n.System.getSystemLanguage().startsWith('zh') ? zh : en;
  }

  saveOptions(): void {
    this.optionsStore?.putSync('scale', this.controlScale);
    this.optionsStore?.putSync('inset', this.inset);
    this.optionsStore?.putSync('lift', this.lift);
    this.optionsStore?.putSync('opacity', this.controlOpacity);
    this.optionsStore?.putSync('mirrored', this.mirrored);
    this.optionsStore?.putSync('floating', this.floating);
    this.optionsStore?.putSync('haptics', this.haptics);
    this.optionsStore?.flush();
    this.configure();
  }

  refreshPanel(): void {
    const json = this.native?.panel(this.revision);
    if (!json) return;
    const next = JSON.parse(json) as Snapshot;
    this.finger = -1;
    this.panel = next.panel;
    this.revision = next.revision;
    const pad = this.panel.kind === 'idle' || this.panel.kind === 'map';
    if (pad !== this.pad) {
      this.pad = pad;
      this.configure();
    }
  }

  panelTouch(event: TouchEvent, action: number): void {
    if (!this.active || !this.visible || this.editing || event.type === TouchType.Cancel ||
        event.touches.length > 1 || event.changedTouches.length !== 1) {
      this.finger = -1;
      return;
    }
    const p = event.changedTouches[0];
    // A press that starts in the crease must stay cancelled even if it
    // moves onto a button within the tap tolerance.
    if (p.windowX < this.regions[4] || p.windowX >= this.regions[4] + this.regions[6] ||
        p.windowY < this.regions[5] || p.windowY >= this.regions[5] + this.regions[7]) {
      this.finger = -1;
      return;
    }
    if (event.type === TouchType.Down) {
      this.finger = p.id;
      this.startX = p.windowX;
      this.startY = p.windowY;
      return;
    }
    if (this.finger !== p.id || Math.hypot(p.windowX - this.startX, p.windowY - this.startY) > 8) {
      this.finger = -1;
      return;
    }
    if (event.type === TouchType.Up) {
      this.finger = -1;
      this.native?.panelAction(this.revision, action);
    }
  }

  releaseAll(): void {
    this.finger = -1;
    this.native?.cancelPointer();
    this.native?.touchEvent(3, 0, 0, 0);
    this.inputBits = 0;
    this.native?.setInput(0);
    this.drawControls();
  }

  configure(): void {
    if (!this.native || this.viewWidth <= 0 || this.viewHeight <= 0) return;
    this.releaseAll();
    const left = this.getUIContext().px2vp(this.insets[0]);
    const top = this.getUIContext().px2vp(this.insets[1]);
    const right = this.getUIContext().px2vp(this.insets[2]);
    const bottom = this.getUIContext().px2vp(this.insets[3]);
    const geometry: number[] = [left, top, this.viewWidth - left - right,
      this.viewHeight - top - bottom, this.mirrored ? 1 : 0, 1, this.pad ? 1 : 0];
    for (let i = 4; i < this.insets.length; ++i) {
      geometry.push(this.getUIContext().px2vp(this.insets[i]));
    }
    this.regions = this.native.regions(geometry);
    const r = this.regions;
    this.native.touchConfigure([r[4], r[5], r[6], r[7], this.controlScale, this.inset, this.lift,
      this.mirrored ? 1 : 0, this.floating ? 1 : 0, r[5] + r[7]]);
    this.drawControls();
  }

  updatePlayback(): void {
    if (this.active && this.visible && !this.editing) this.native?.resume();
    else {
      this.releaseAll();
      this.native?.pause();
      this.persistSave();
    }
  }

  onPageShow(): void { this.visible = true; this.updatePlayback(); }
  onPageHide(): void { this.visible = false; this.updatePlayback(); }
  onBackPress(): boolean {
    if (!this.editing) return false;
    this.editing = false;
    this.releaseAll();
    this.updatePlayback();
    return true;
  }
  aboutToDisappear(): void {
    this.visible = false;
    this.updatePlayback();
    if (this.saveTimer !== -1) clearInterval(this.saveTimer);
    this.saveTimer = -1;
    if (this.panelTimer !== -1) clearInterval(this.panelTimer);
    this.panelTimer = -1;
  }

  touch(event: TouchEvent): void {
    if (!this.native || !this.pad || this.editing || !this.active) return;
    if (event.type === TouchType.Cancel) { this.releaseAll(); return; }
    const kind = event.type === TouchType.Down ? 0 : event.type === TouchType.Up ? 2 : 1;
    let result = this.inputBits;
    let openSettings = false;
    // changedTouches carries the departing ID; touches does not on Up.
    for (const point of event.changedTouches) {
      result = this.native.touchEvent(kind, point.id, point.x, point.y);
      const r = this.regions;
      if ((result & 512) !== 0 && r[2] > 0 && r[3] > 0) {
        this.native.pointerClick((point.x - r[0]) / r[2], (point.y - r[1]) / r[3]);
      }
      openSettings = openSettings || (result & 256) !== 0;
    }
    const next = result & 255;
    if (this.haptics && (next & ~this.inputBits) !== 0) {
      vibrator.startVibration({ type: 'time', duration: 10 }, { usage: 'touch' }).catch(() => {});
    }
    this.inputBits = next;
    this.native.setInput(next);
    this.drawControls();
    if (openSettings) {
      this.editing = true;
      this.updatePlayback();
    }
  }

  drawControls(): void {
    if (!this.canvasReady || !this.native) return;
    const ctx = this.context2d;
    ctx.clearRect(0, 0, this.viewWidth, this.viewHeight);
    if (!this.pad) return;
    const layout = this.native.touchLayout();
    for (let i = 0; i < layout.length; i += 5) {
      const id = layout[i];
      const x = layout[i + 1]; const y = layout[i + 2];
      const w = layout[i + 3]; const h = layout[i + 4];
      if (w <= 0) continue;
      const pressed = id === THUMB ? (this.inputBits & 240) !== 0 : id < 8 && (this.inputBits & (1 << id)) !== 0;
      const shrink = id <= 1 ? (pressed ? 4 + w * 0.04 : 4) : 0;
      ctx.beginPath();
      if (id === THUMB || id === PAD || id <= 1) ctx.arc(x + w / 2, y + h / 2, w / 2 - shrink, 0, Math.PI * 2);
      else ctx.rect(x, y + 4, w, h - 8);
      ctx.fillStyle = id === THUMB ? `rgba(135,184,209,${pressed ? 0.86 : 0.55})` :
        `rgba(17,24,35,${pressed ? 0.72 : this.controlOpacity})`;
      ctx.fill();
      ctx.strokeStyle = pressed ? '#8CDFFF' : 'rgba(225,235,245,0.6)';
      ctx.lineWidth = pressed ? 2 : 1.2;
      ctx.stroke();
      if (id === PAD) {
        for (let n = 0; n < 4; n++) {
          this.drawLabel(PAD_ARROWS[n], x + w / 2 + PAD_ARROW_X[n] * w, y + h / 2 + PAD_ARROW_Y[n] * h,
            w * 0.13, (this.inputBits & (1 << (n + 4))) !== 0);
        }
      } else if (id !== THUMB) {
        const title = id === 0 ? 'A' : id === 1 ? 'B' : id === 2 ? 'SELECT' : id === 3 ? 'START' : '⚙';
        this.drawLabel(title, x + w / 2, y + h / 2, id === 2 || id === 3 ? 11 : 24, pressed);
      }
    }
  }

  drawLabel(value: string, x: number, y: number, size: number, pressed: boolean): void {
    this.context2d.font = `bold ${size}vp sans-serif`;
    this.context2d.textAlign = 'center';
    this.context2d.textBaseline = 'middle';
    this.context2d.fillStyle = pressed ? '#8CDFFF' : '#F0F5FA';
    this.context2d.fillText(value, x, y);
  }

  @Builder
  settingsPanel() {
    Scroll() {
      Column({ space: 8 }) {
        Text(this.text('Touch controls', '触控布局')).fontColor('#F0F5FA').fontSize(20).fontWeight(FontWeight.Bold)
        Text(this.text('Size', '大小')).fontColor('#F0F5FA')
        Slider({ value: this.controlScale, min: 0.85, max: 1.2, step: 0.01 }).height(48)
          .onChange((value: number) => { this.controlScale = value; this.saveOptions(); })
        Text(this.text('Opacity', '不透明度')).fontColor('#F0F5FA')
        Slider({ value: this.controlOpacity, min: 0.2, max: 0.7, step: 0.01 }).height(48)
          .onChange((value: number) => { this.controlOpacity = value; this.saveOptions(); })
        Text(this.text('Move inward', '向内移动')).fontColor('#F0F5FA')
        Slider({ value: this.inset, min: 0, max: 48, step: 1 }).height(48)
          .onChange((value: number) => { this.inset = value; this.saveOptions(); })
        Text(this.text('Vertical offset', '垂直位置')).fontColor('#F0F5FA')
        Slider({ value: this.lift, min: -48, max: 48, step: 1 }).height(48)
          .onChange((value: number) => { this.lift = value; this.saveOptions(); })
        Row() {
          Text(this.text('Swap sides', '左右交换')).fontColor('#F0F5FA').layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.mirrored })
            .onChange((value: boolean) => { this.mirrored = value; this.saveOptions(); })
        }.height(48)
        Row() {
          Text(this.text('Floating direction pad', '浮动方向盘')).fontColor('#F0F5FA').layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.floating })
            .onChange((value: boolean) => { this.floating = value; this.saveOptions(); })
        }.height(48)
        Row() {
          Text(this.text('Touch feedback', '触觉反馈')).fontColor('#F0F5FA').layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.haptics })
            .onChange((value: boolean) => { this.haptics = value; this.saveOptions(); })
        }.height(48)
        Row({ space: 16 }) {
          Button(this.text('Reset', '恢复默认')).height(48).onClick(() => {
            this.controlScale = 1; this.controlOpacity = 0.35; this.inset = 0; this.lift = 0;
            this.mirrored = false; this.floating = false; this.haptics = false;
            this.saveOptions();
          })
          Button(this.text('Done', '完成')).height(48).onClick(() => {
            this.editing = false; this.releaseAll(); this.updatePlayback();
          })
        }
      }.padding(24).width('100%')
    }
    .width(this.regions[6]).height(this.regions[7])
    .position({ x: this.regions[4], y: this.regions[5] })
    .backgroundColor('#F01B2433').borderRadius(20)
  }

  @Builder
  command(label: string, action: number, selected: boolean, enabled: boolean) {
    Button({ type: ButtonType.Normal }) {
      Text(label).fontSize(18).fontColor(selected ? Color.White : '#213E37')
        .padding(12).width('100%')
    }
    .constraintSize({ minHeight: 48 }).width('100%').borderRadius(10)
    .backgroundColor(selected ? '#216858' : '#FFFDF6').enabled(enabled)
    .onTouch((event: TouchEvent) => { this.panelTouch(event, action); })
  }

  @Builder
  commands() {
    Column({ space: 6 }) {
      Scroll() {
        Column({ space: 6 }) {
          if (this.panel.advance) {
            this.command(this.panel.text, -1, false, true)
          } else {
            if (this.panel.text.length > 0 && this.regions[10] === 0) {
              Text(this.panel.text).fontColor('#213E37').fontSize(18).padding(10)
            }
            ForEach(this.panel.rows, (row: string, i: number) => {
              this.command(row, i, this.panel.enabled && this.panel.selected === i, this.panel.enabled)
            }, (row: string, i: number) => i.toString() + row)
          }
          if (this.panel.extra !== null) {
            this.command(this.panel.extra ?? '', -3, false, true)
          }
        }.width('100%')
      }.layoutWeight(1).width('100%')
      if (this.panel.advance) {
        this.command(this.text('Continue  ▸', '继续  ▸'), -1, true, true)
      } else if (this.panel.back) {
        this.command(this.text('Back', '返回'), -2, false, true)
      }
    }.backgroundColor('#FBF4DF').padding(8)
    .width(this.regions[6]).height(this.regions[7])
    .position({ x: this.regions[4], y: this.regions[5] })
  }

  build() {
    Stack({ alignContent: Alignment.Center }) {
      XComponent({ id: 'dotzuki', type: XComponentType.SURFACE, libraryname: 'entry' })
        .width(this.regions[2]).height(this.regions[3]).backgroundColor(Color.Black)
        .position({ x: this.regions[0], y: this.regions[1] })
        .onLoad((context) => { this.startGame(context as DotzukiContext); })
      Canvas(this.context2d)
        .width('100%').height('100%')
        .onReady(() => { this.canvasReady = true; this.configure(); })
        .onAreaChange((_old: Area, area: Area) => {
          this.viewWidth = Number(area.width); this.viewHeight = Number(area.height); this.configure();
        })
        .onTouch((event: TouchEvent) => { this.touch(event); })
      if (this.regions[10] > 0 && this.panel.text.length > 0) {
        Scroll() {
          Text(this.panel.text).fontColor('#213E37').fontSize(20).padding(12)
        }.backgroundColor('#FBF4DF').width(this.regions[10]).height(this.regions[11])
          .position({ x: this.regions[8], y: this.regions[9] })
      }
      if (!this.pad) { this.commands() }
      if (this.editing) { this.settingsPanel() }
    }
    .width('100%').height('100%').backgroundColor(Color.Black)
    .expandSafeArea([SafeAreaType.SYSTEM, SafeAreaType.CUTOUT], [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])
  }
}
