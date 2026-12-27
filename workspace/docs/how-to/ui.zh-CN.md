# UI 布局

在 8×8 tile 网格上编写 `.gui` 布局：面板与文本、模板绑定、双语标签、内置系统界面覆盖、自定义组件，以及预览-检查循环。

> 本文是 `how-to/ui.md` 的中文翻译，同步至引擎版本 v0.13.0（源文档 commit 76f5dd1f096515ef6e9f84b2eefd1a946d202969）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: game authors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

开始前，请先阅读 [GUI DSL 参考](../reference/dsl/gui.md)查看完整的组件与属性目录。布局与[主题](./themes.md)、[双语文本](./i18n.md)配套使用；文件发现规则见[项目清单](../reference/project-manifest.md)。

## 布局文件放在哪里

一个 `.gui` 文件包含一个顶层布局 `screen`，前面可声明任意多个 `component`。布局文件存放在[项目清单](../reference/glossary.md)的 `ui` [活动](../reference/glossary.md)下：其 `config.guiRoot`（相对项目根目录）指定布局目录，`dotzuki check` 会编译其中的全部 `.gui` 文件：

```json
{ "id": "ui", "type": "ui", "config": { "guiRoot": "assets/ui", "extension": ".gui" } }
```

一个文件也可以仅包含 `component` 声明——共享前奏模式，按惯例命名为同目录下的 `components.gui`。此外，`.scene` 文件内的 `ui { }` 块可声明内联布局，随场景一起编译为 `<SceneName>_ui.json`（见[编写场景](./scenes.md)）。所有形式都会编译为渲染器消费的 schema-v2 JSON。

## tile 网格

定位以 8×8 像素 tile 为单位。在 160×144 视口上网格为 20×18 tile；在[运行器](../reference/glossary.md)默认的 320×240 视口上网格为 40×30 tile。每个组件都带有一个 `rect`：

```dsl
screen Box {
    panel {
        rect = {tx: 0, ty: 12, tw: 20, th: 6}
    }
}
```

- `tx` / `ty` —— 左上角的 tile 列 / 行（从 0 起算）。
- `tw` / `th` —— 宽 / 高（以 tile 为单位）。

## 对话框

屏幕底部文本框由带边框的 `panel`、`text` 子元素与光标 `tile` 组合而成：

```dsl
screen Dialog {
    panel {
        rect = {tx: 0, ty: 12, tw: 20, th: 6}
        style = "default"
        text("{text}") {
            rect = {tx: 1, ty: 13, tw: 18, th: 4}
            wrap = "word"
        }
        tile(31) {
            rect = {tx: 18, ty: 16, tw: 1, th: 1}
        }
    }
}
```

`style` 选择边框（`"default"`、`"single"`、`"double"` 或自定义 tile id 对象）；`wrap = "word"` 让文本在 `rect` 内自动换行。编译器输出 schema-v2 JSON：

```json
{
    "schema_version": 2,
    "screen": "Dialog",
    "elements": [
        {"type": "border", "rect": {"tx": 0, "ty": 12, "tw": 20, "th": 6}, "style": "default", "children": [
            {"type": "text", "rect": {"tx": 1, "ty": 13, "tw": 18, "th": 4}, "value": "{text}", "wrap": "word"},
            {"type": "tile", "rect": {"tx": 18, "ty": 16, "tw": 1, "th": 1}, "tile_id": 31}
        ]}
    ]
}
```

## 模板变量

字符串内的 `{name}` 原样通过编译器，并在绘制时按运行时数据上下文解析。绑定适用于文本值、`rect` 坐标与 `visible` 可见性条件：

```dsl
screen StatusCard {
    text("{player_name}") {
        rect = {tx: 1, ty: 1, tw: 7, th: 1}
    }
    tile("{sprite_index}") {
        rect = {tx: 15, ty: 2, tw: 2, th: 2}
        visible = "{has_sprite}"
    }
    text("L{level}") {
        rect = {tx: 14, ty: 1, tw: 3, th: 1}
        color = "DarkGray"
    }
}
```

菜单采用同样模式：`list("{items}")` 或 `flex_list("{members}")` 绑定行列表，`selected = "{cursor}"`（或独立的 `cursor` 元素）跟随当前选中行。

## 覆盖内置系统界面

在[零 Rust 项目](../reference/glossary.md)中，运行器为标题、对话、菜单、商店与战斗提供默认部件。若要在保留运行器输入控制、音效提示与游戏状态逻辑的同时替换内置界面的视觉布局，可在 `guiRoot` 下放置匹配以下 8 个标准界面名称（或 snake_case 文件名）的 `.gui` 文件：

| 界面名 / 文件名 | 接管的运行器界面 | 核心运行时绑定变量 |
|---|---|---|
| `Title` (`title.gui`) | 绘制在 `gfx/title.png` 之上的启动标题覆盖层 | `{title}`, `{items}`, `{cursor}`, `{view}`, `{note}`, `{has_note}` |
| `DialogBox` (`dialog_box.gui`) | 对话框、战败黑屏提示与菜单通知 | `{text}`, `{line1}`, `{line2}`, `{portrait}`, `{has_portrait}` |
| `ChoiceBox` (`choice_box.gui`) | `@choice` 提示语与分支选项列表 | `{prompt}`, `{has_prompt}`, `{options}`, `{items}`, `{cursor}` |
| `PauseMenu` (`pause_menu.gui`) | Start 根菜单与存档槽位选择 | `{view}`, `{header}`, `{prompt}`, `{items}`, `{cursor}`, `{money}`, `{map_name}` |
| `PartyMenu` (`party_menu.gui`) | 队伍检视、道具目标选择与装备栏 | `{view}`, `{items}`, `{detail_lines}`, `{members}`, `{cursor}`, `{selected_name}`, `{selected_hp}`, `{selected_max_hp}` |
| `BagMenu` (`bag_menu.gui`) | 大地图背包物品列表 | `{items}`, `{bag_table}`, `{cursor}`, `{money}`, `{money_label}` |
| `ShopMenu` (`shop_menu.gui`) | `openShop` 根菜单、购买与出售视图 | `{mode}`, `{prompt}`, `{note}`, `{has_note}`, `{items}`, `{cursor}`, `{money}` |
| `BattleHud` (`battle_hud.gui`) | 战斗状态面板、指令提示与行动菜单 | `{phase}`, `{in_menu}`, `{message}`, `{menu_items}`, `{cursor}`, `{player_name}`, `{player_hp}`, `{player_max_hp}`, `{player_mp}`, `{enemy_name}`, `{enemy_hp}`, `{enemy_max_hp}` |

覆盖行为说明：

- `Title` 绘制在 `gfx/title.png` 之上。布局包含可见的 `list` 或 `flex_list` 时会接管默认菜单框；绑定 `{note}` 时会抑制默认的底部提示框。
- `PartyMenu` 把每名队员单行摘要绑定到 `{items}`（与 `{cursor}` 一一对应），把换行属性拆解行绑定到 `{detail_lines}`，并把二维表绑定到 `{members}` 供多列 `flex_list` 使用（`BagMenu` 同样提供二维格式的 `{bag_table}`）。
- 系统 `.gui` 覆盖作用于标准手柄与键盘帧缓冲视图；触屏宿主面板（`touch_ui` 与外部移动外壳）保留专用的触控点击控件。

剧情脚本还可在运行时通过 `showScene("QuestTracker")`、`updateUI("QuestTracker", ...)` 与 `hideScene("QuestTracker")` 挂载任意自定义 HUD 覆盖层。

## 双语标签

把任意 `text(...)` 或 `button(...)` 参数包进[`@t("en", "中文")`](../reference/glossary.md)，即可生成按语言索引的对象；渲染器选择当前语言并回退到 `en`：

```dsl
screen Options {
    text(@t("TEXT SPEED", "文字速度")) {
        rect = {tx: 1, ty: 1, tw: 16, th: 1}
    }
    button(@t("CANCEL", "取消")) {
        rect = {tx: 2, ty: 16, tw: 8, th: 1}
    }
}
```

`@t` 可与模板变量组合——`@t("MONEY {money}", "金钱 {money}")`。运行时语言规则见[双语文本（i18n）](./i18n.md)。

## 自定义组件

内置元素覆盖面板、文本、图片、像素矩形、tile、列表与光标。Rust SDK 游戏还可在共享前奏文件中声明游戏专属部件（例如自定义量表），由编译器校验每个使用点：

```dsl
// components.gui — 所有布局共享的属性 schema
component hp_bar {
    current: expr required
    max: expr required
}
```

```dsl
// custom_hud.gui
screen CustomHud {
    hp_bar {
        rect = {tx: 13, ty: 3, tw: 6, th: 1}
        current = "{hp}"
        max = "{max_hp}"
    }
}
```

编译出的元素类型为 `custom:hp_bar`。缺少必填属性、属性类型不匹配或属性未声明都会产生编译错误，Rust 宿主在 `ElementRegistry` 上注册对应的 `custom:*` 渲染实现。

## 预览-检查循环

1. **编辑** —— 在 **dotzuki-editor > UI**（`title.gui` 则在 **Title Screen**）中编辑布局。预览面板会编译源码、应用主题、绑定模拟数据并实时光栅化画面。
2. **检查** —— 运行 `dotzuki check`：编译 `guiRoot` 下的每个布局与所有内联 `ui { }` 块，报告语法或结构错误。
3. **试玩** —— 在 **dotzuki-editor > Play** 或 `dotzuki run` 中运行项目：`dotzuki run --watch` 会在游戏运行期间热重载磁盘上的 `.gui`、`.theme` 与 `.style` 修改；**dotzuki-editor > Play** 则在重新启动试玩会话时加载最新更改。
