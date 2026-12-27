# 架构概览

> 本文是 `explanation/architecture.md` 的中文翻译，同步至引擎版本 v0.13.0（源文档 commit 76f5dd1f096515ef6e9f84b2eefd1a946d202969）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: rust developers, engine contributors
> - **Type**: explanation
> - **Status**: active
> - **Last verified**: v0.13.0

引擎各 crate、运行器、CLI 与编辑器如何组合在一起，以及一个零 Rust 项目如何从 DSL
文件走到可运行的游戏。

本页取代旧版 `archive/developer-guide-legacy.md`，成为当前架构的导读。

## 分层

```
game project (zero-Rust)          editor (Vue/Vite + Play via WASM runner)
  manifest + data/ + gfx/ + assets/        │
        │                                  │
        ▼                                  ▼
 dotzuki-runner ◄───────────── dotzuki-runner-web (WASM)
        │  loads manifest/DSL/maps/collision/tilesets
        ▼
 dotzuki-engine ── dotzuki-rules ── dotzuki-engine-dsl ── dotzuki-engine-script
        │            (RON → stacks)  (.scene/.gui/.theme/.style)  (Boa JS)
        ├── dotzuki-engine-tiled (Tiled .tmx → engine types)
        ├── dotzuki-renderer (GB-style tiles/text, CJK fonts) + dotzuki-ui (Painter trait)
        ├── dotzuki-audio (GB-APU emulation + sequencer + fade/volume manager + device output)
        └── dotzuki-app (window/loop) / dotzuki-tui (terminal) / dotzuki-web
```

- 游戏是**零 Rust** 的：引擎从不探查游戏的数据目录。Rust 游戏通过
  `compiler::compile_dirs` / `loader::register_compiled` 嵌入编译产物；零 Rust
  项目由运行器加载。
- 游戏仓库以 crates.io 依赖或 tag 固定的 git 依赖消费引擎（见仓库 `README.md`）。

## 双内核模型

工作区在同一套共享底座之上并行维护两个运行时内核：

- **`dotzuki-engine`（编译期 Rust SDK）**——面向独立 Rust 游戏仓库与 `no_std`
  裸机目标（例如 GBA），通过 [`GameData`](../reference/glossary.md#engine)
  泛型关联类型、静态标识符与零平台 I/O 契约运行。
- **`dotzuki-runner`（动态零 Rust 运行时）**——无需编译期游戏枚举，直接从
  [项目清单](../reference/glossary.md#project--authoring)、JSON
  [数据表](../reference/glossary.md#project--authoring)与 `.dzpk` 资源包启动
  [零 Rust 项目](../reference/glossary.md#project--authoring)，覆盖桌面、Web、
  移动端与小程序外壳。

两个内核复用同一套机制层 crate，避免重复实现领域规则：战斗
[效果栈](../reference/glossary.md#engine)（`dotzuki_engine::battle::stack`）、
[`rules.ron`](../reference/glossary.md#engine) 规则编译（`dotzuki-rules`）、
[游戏 DSL](../reference/glossary.md#project--authoring) 编译器与原生 AST 解释器
（`dotzuki-engine-dsl`）、大地图角色与寻路原语、渲染层（`dotzuki-renderer`、
`dotzuki-ui`）以及音频层（`dotzuki-audio`）。

## 从 DSL 到可运行的游戏

`.scene` / `.gui` / `.theme` / `.style` 文件经 `dotzuki-engine-dsl` 编译：

- 零 Rust 运行器用原生 AST 解释器执行符合条件的 `.scene` 文件。
  如果场景需要 JavaScript，例如包含原始 `@run` 块，Boa 会执行整个场景生成的脚本。
  具体条件见[场景参考](../reference/dsl/scene.zh-CN.md)。
- `.gui` → 由渲染器布局引擎消费的 JSON。
- `.theme` / `.style` → JSON token/样式表文件（见
  [theme 与 style 参考](../reference/dsl/theme-style.md)）。

`dotzuki check` 在内存中编译项目 DSL，`dotzuki run` 加载项目目录。导出包保留源文件。
通过校验且含有 DSL 文件的项目还会将[预编译场景数据](../reference/glossary.md#compiled-scene-assets)
写入 `game.dzpk`。

## 战斗 = 效果栈

实时战斗回合经由 `dotzuki_engine::battle::stack::StackDriver` 运行：事件、效果与
处理器构成一个栈，`dotzuki-rules` 把声明式的 `rules.ron` 编译成这些运行时栈。该
模型及其 RNG 确定性的理由见[效果栈页面](effect-stack.md)；编写方式见[战斗规则指南](../how-to/battles.md)。

## Provider 模式

游戏数据通过 `GameData` trait 到达引擎。所有标识符类型（Map、Item、Species 等）
都是该 trait 上的泛型关联类型，因此引擎 crate 中没有任何具体游戏数据，也没有平台
调用（`dotzuki-engine` 中没有 I/O、GPU 或窗口）。

## 职责对照表

| 关注点 | Crate | 文档页面 |
|---|---|---|
| 战斗栈 + 核心类型 | `dotzuki-engine` | [效果栈](effect-stack.md) |
| 战斗规则编写 | `dotzuki-rules` | [战斗规则](../reference/battle-rules.md) |
| Tiled 地图导入 | `dotzuki-engine-tiled` | [地图指南](../how-to/maps.md) |
| 脚本编写 | `dotzuki-engine-script` | [i18n 指南](../how-to/i18n.md) |
| DSL 编译 | `dotzuki-engine-dsl` | [codegen 约定](../reference/dsl/codegen.md) |
| 渲染 | `dotzuki-renderer` / `dotzuki-ui` | [GUI 参考](../reference/dsl/gui.md) |
| 音频 | `dotzuki-audio` | [音频指南](../how-to/audio.md) |
| 零 Rust 运行时 | `dotzuki-runner` | [项目清单](../reference/project-manifest.md) |
| CLI | `dotzuki-cli` | [CLI 参考](../reference/cli.md) |
| 编辑器 | `tools/dotzuki-editor` | [编辑器 README](https://github.com/liuyanghejerry/dotzuki/blob/master/workspace/tools/dotzuki-editor/README.md) |

## 相关页面

- [GameData provider 设计](game-data.md)
- [存档兼容性](save-compatibility.md)
- [术语表](../reference/glossary.md)
