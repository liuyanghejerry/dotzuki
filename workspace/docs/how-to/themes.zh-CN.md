# 主题与样式指南

> 本文是 `how-to/themes.md` 的中文翻译，同步至引擎版本 v0.13.0（源文档 commit 76f5dd1f096515ef6e9f84b2eefd1a946d202969）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: game authors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

在 `.theme` 与 `.style` 文件中声明颜色与可复用的样式集，为[运行器](../reference/glossary.md)的内置菜单与对话框换肤，并在 `.gui` 布局中引用调色板令牌。

开始前，请先阅读[主题与样式语法参考](../reference/dsl/theme-style.md)了解语法与 codegen 契约，并阅读 [UI 布局](./ui.md)了解界面布局编写方式。

## 文件类型与产物

主题与样式经[游戏 DSL](../reference/glossary.md) 编译为渲染器与运行器消费的 JSON。`dotzuki check` 在内存中校验它们而不写出中间文件；构建管线仅在指定输出目录时落盘生成 JSON 文件。

| 输入 | 要求 | 编译产物 |
|---|---|---|
| `dark.theme` | 至少一个 `@theme` 块 | 每个 `@theme <name>` → `<name>.json`（`{"name", "tokens"}`） |
| `battle.style` | 至少一个 `@style` 块 | 含已解析继承链的 `_auto_styles.json` |
| `.scene` 中的内联 `@theme` | — | `<scene name>_theme_<i>.json` |
| `.scene` 中的内联 `@style` | — | `<scene name>_styles.json` |

所有落盘产物都带有 `// @generated` 头部与 JSON 正文。

## 为零 Rust 项目的内置界面换肤

在[零 Rust 项目](../reference/glossary.md)中，把 `.theme` 文件放入任意 DSL 目录（`assets/ui/`、`assets/scenes/` 或 `data/maps/`），或在 `.scene` 文件内声明内联 `@theme` 块，即可无需编写 `.gui` 文件一次性为所有内置部件换肤。覆盖范围包括对话框、分支选项列表、启动标题菜单、大地图暂停/队伍/背包菜单、商店与战斗状态面板：

```dsl
@theme twilight {
    surface      = "#16213e"
    border       = "#c9a03d"
    text         = "#f2efe9"
    text_muted   = "#9aa5b4"
    accent       = "#ffd166"
}
```

当项目包含多个 `@theme` 声明时，可在[项目清单](../reference/glossary.md)的 `game.theme` 字段中指定启用主题：

```json
{
  "game": {
    "entryMap": "Town",
    "scenesDir": "assets/scenes",
    "theme": "twilight"
  }
}
```

未配置 `game.theme` 时，运行器依次匹配 `@theme default`、`@theme main`，否则选用首个编译出的 `@theme`。若 `game.theme` 指定的名称不存在于编译出的 DSL 主题中，`dotzuki check` 会报告错误。未声明任何 `@theme` 的项目保持经典调色板。

### 内置部件识别的主题令牌

| 令牌键名（按优先级依次查找） | 内置部件用途 |
|---|---|
| `panel_bg`, `surface`, `background`, `bg_color` | 对话框、菜单列表与 HUD 面板的内部填充色 |
| `panel_border`, `border`, `primary`, `ink`, `text` | 对话框、菜单列表与 HUD 面板的外边框颜色 |
| `ink`, `text` | 文本框与面板内的主文本颜色 |
| `text_muted`, `muted` | 队伍与战斗面板中的次级属性与详情行颜色 |
| `cursor_color`, `cursor`, `accent`, `primary` | 选择光标（`▶`）、翻页箭头（`▼`）与高亮标题颜色 |
| `text_mode` | `.gui` 界面的文本排版模式：`"tile"`（默认 8×8 网格）或 `"proportional"` |

## 在 `.gui` 布局中引用主题令牌

自定义 `.gui` 布局自动继承项目当前生效的 `@theme`，也可在界面头部绑定具名主题（`screen PauseMenu: twilight { ... }`）。在任意 `.gui` 属性中，`@theme.<key>` 会展开为对应主题的令牌值：

```dsl
screen PauseMenu: twilight {
    panel {
        rect = {tx: 26, ty: 1, tw: 13, th: 12}
        text(@t("MENU", "菜单")) {
            rect = {tx: 28, ty: 2, tw: 9, th: 1}
            color = "@theme.accent"
        }
        list("{items}") {
            rect = {tx: 28, ty: 4, tw: 10, th: 7}
            selected = "{cursor}"
        }
    }
}
```

## 相关页面

- [UI 布局](./ui.md)
- [主题与样式语法参考](../reference/dsl/theme-style.md)
- [GUI DSL 参考](../reference/dsl/gui.md)
- [DSL codegen 约定](../reference/dsl/codegen.md)
