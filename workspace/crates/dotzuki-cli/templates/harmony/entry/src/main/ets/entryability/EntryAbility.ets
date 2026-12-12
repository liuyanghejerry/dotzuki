import { UIAbility } from '@kit.AbilityKit';
import { display, window } from '@kit.ArkUI';

export default class EntryAbility extends UIAbility {
  private mainWindow: window.Window | undefined;

  // Keep the system's crease location. Subtract the window origin once,
  // before the page converts all geometry from physical pixels to vp.
  private activeCreases(): number[] {
    const result: number[] = [];
    if (!this.mainWindow || !display.isFoldable()) return result;
    try {
      const status = display.getFoldStatus();
      const first = status === display.FoldStatus.FOLD_STATUS_HALF_FOLDED ||
        status === display.FoldStatus.FOLD_STATUS_HALF_FOLDED_WITH_SECOND_EXPANDED ||
        status === display.FoldStatus.FOLD_STATUS_HALF_FOLDED_WITH_SECOND_HALF_FOLDED;
      // FOLDED_WITH_SECOND_HALF_FOLDED displays only the outer screen.
      const second = status === display.FoldStatus.FOLD_STATUS_EXPANDED_WITH_SECOND_HALF_FOLDED ||
        status === display.FoldStatus.FOLD_STATUS_HALF_FOLDED_WITH_SECOND_HALF_FOLDED;
      if (!first && !second) return result;
      const region = display.getCurrentFoldCreaseRegion();
      const properties = this.mainWindow.getWindowProperties();
      if (region.displayId !== properties.displayId) return result;
      const origin = properties.windowRect;
      for (let i = 0; i < Math.min(2, region.creaseRects.length); ++i) {
        if (region.creaseRects.length > 1 && !(i === 0 ? first : second)) continue;
        const rect = region.creaseRects[i];
        result.push(rect.left - origin.left, rect.top - origin.top, rect.width, rect.height);
      }
    } catch {
      // A display can disappear while switching between inner and outer screens.
      return [];
    }
    return result;
  }

  private updateInsets = (): void => {
    if (!this.mainWindow) return;
    const types: window.AvoidAreaType[] = [window.AvoidAreaType.TYPE_SYSTEM,
      window.AvoidAreaType.TYPE_CUTOUT, window.AvoidAreaType.TYPE_NAVIGATION_INDICATOR];
    let left = 0; let top = 0; let right = 0; let bottom = 0;
    for (const type of types) {
      const area = this.mainWindow.getWindowAvoidArea(type);
      left = Math.max(left, area.leftRect.width);
      top = Math.max(top, area.topRect.height);
      right = Math.max(right, area.rightRect.width);
      bottom = Math.max(bottom, area.bottomRect.height);
    }
    AppStorage.setOrCreate('touchInsets', [left, top, right, bottom].concat(this.activeCreases()));
  };

  onWindowStageCreate(stage: window.WindowStage): void {
    this.mainWindow = stage.getMainWindowSync();
    AppStorage.setOrCreate('gameActive', true);
    this.mainWindow.setWindowLayoutFullScreen(true);
    this.mainWindow.setWindowSystemBarEnable([]);
    this.updateInsets();
    this.mainWindow.on('avoidAreaChange', this.updateInsets);
    this.mainWindow.on('windowRectChange', this.updateInsets);
    if (display.isFoldable()) {
      display.on('foldStatusChange', this.updateInsets);
      display.on('foldDisplayModeChange', this.updateInsets);
      display.on('change', this.updateInsets);
    }
    stage.on('windowStageEvent', (event: window.WindowStageEventType) => {
      if (event === window.WindowStageEventType.INACTIVE || event === window.WindowStageEventType.HIDDEN) {
        AppStorage.setOrCreate('gameActive', false);
      } else if (event === window.WindowStageEventType.ACTIVE) {
        AppStorage.setOrCreate('gameActive', true);
        this.updateInsets();
      }
    });
    stage.loadContent('pages/Index');
  }

  onForeground(): void { AppStorage.setOrCreate('gameActive', true); }
  onBackground(): void { AppStorage.setOrCreate('gameActive', false); }
  onWindowStageDestroy(): void {
    this.mainWindow?.off('avoidAreaChange', this.updateInsets);
    this.mainWindow?.off('windowRectChange', this.updateInsets);
    if (display.isFoldable()) {
      display.off('foldStatusChange', this.updateInsets);
      display.off('foldDisplayModeChange', this.updateInsets);
      display.off('change', this.updateInsets);
    }
    this.mainWindow = undefined;
    AppStorage.setOrCreate('gameActive', false);
  }
}
