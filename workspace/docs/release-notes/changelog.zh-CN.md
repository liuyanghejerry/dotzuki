# 变更日志

> 本文是 `release-notes/changelog.md` 的中文翻译，同步至引擎版本 v0.16.0
>（源文档 commit 9587f83586afd19020c6221355e6221fe5dfe0d8）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: rust developers, game authors
> - **Type**: reference
> - **Status**: active
> - **Last verified**: v0.16.0

引擎版本历史。版本号跟随 workspace 版本（`workspace/Cargo.toml`，所有
`dotzuki-*` crate 共享）；每个 release 都附带一份 `migration/` 目录下的迁移指
南（每个 release 各建一份）。

## 格式

- 每个版本先列出 **breaking changes**（附其迁移指南的链接），然后是值得注意
  的新增与修复。
- 文档正文不提及 "since vX.Y"——本页是版本历史的唯一所在（doc-standard §10）。

## v0.16.0

### Rust API 不兼容变更

- **`dotzuki-runner`**：移除 `battle::hooks::PoolBaseline` 与
  `battle::hooks::sync_from_mirror_delta`，改用无损 1:1 `u32` 的
  `sync_to_mirror` / `sync_from_mirror`。`dotzuki-runner` 无条件启用
  `dotzuki-engine/battle-u32`（包括 `--no-default-features`）。
- **Cargo 特性统一说明（`dotzuki-engine` / `dotzuki-rules`）**：两个 crate 默认
  保持 `BattleValue = u16`，独立构建的 GBA、`pokered` 和 `wuxia` 结构体布局与二进
  制存档不变。若与 `dotzuki-runner` 处于同一 Cargo 构建图中，特性统一会将全图
  `BattleValue` 变为 `u32`；同时编入的自定义 `BattleProvider` / `RuleBindings`
  实现请改用 `BattleValue`，不要写死 `u16`。

升级步骤见[迁移指南](migration/v0.16.0.zh-CN.md)。

### 可选 32 位战斗数值与规则宏对齐

- `dotzuki-engine` 新增默认关闭的 `battle-u32` 特性（`dotzuki-rules/battle-u32`
  负责转发），在 `BattlerState`、`ResourcePool`、`DamageResult`、`EffectResult`、
  `BattleProvider::move_cost`、`TurnEvent`、`RelayVar::Damage`、`MoveContext`
  及 `dotzuki-rules` 模型与绑定中统一使用 `dotzuki_engine::battle::BattleValue`。
  资源 ID、持续回合、等级及 `party::monster` 存储仍为 `u16`。
- 移除 `dotzuki-runner` 中全部 `u16::MAX` 战斗钳制，`ron_moves` 对费用求和做饱和
  运算，`sync_from_mirror` 保留 HP/MP 的 `max` 上限钳制，`stage_multiplier` 改用
  `u64` 计算，`turn_order_rank` 将取负前的速度钳制至 `i32::MAX`。
- 修复 `ModifyDamage` 组合：`Op::SetDamage` 同步返回
  `Set(RelayVar::Damage(dmg))`，`dotzuki-runner` 恢复无条件 `mv.damage = d` 回写，
  使 `SetDamage` 与 `ScaleRelay` 按处理器顺序组合。
- 更新 `dotzuki-rules-macro`（`rules_ron!`）：解析 `u32` 字段并输出无后缀整数字
  面量以兼容 `u16` 和 `u32`，补齐 `#[serde(rename = "Cost")]`、
  `#[serde(rename = "TypeChartEntry")]` 与 `deny_unknown_fields`，将省略时的
  `SetDamage.of` 默认值改为 `Source`，并新增 `SetCounter`、`AddCounter`、
  `QueueTryBoost`、`CounterGE` 和 `CounterEQ`。
- 扩展 CI，分别覆盖默认 `u16`、`u16 + compile-time`、显式 `battle-u32` 引擎/规
  则/宏，以及 workspace `u32` 模式。

## v0.15.0

### Rust API 与 WASM 契约不兼容变更

- **`dotzuki-engine`**：`BattleCtx<'a, P>` 新增公开字段 `host`、`observer` 和
  `pending_boosts`；改用 `BattleCtx::new(...)` 搭配 `with_host` / `with_observer` /
  `with_pending_boosts` 构造。`EffectProvider` 新增带默认实现的
  `apply_queued_boost` 方法，受 `Self: Sized` 约束。
- **`dotzuki-rules`**：移除全局函数 `enable_trace`、`take_trace`、
  `queue_pending_boost` 与 `drain_pending_boosts`；
  `RulesProvider::{compiled, bindings}` 改为返回 `Option<...>` 并附带默认实现
  （`where Self: Sized`）；`PendingBoost` 改为
  `dotzuki_engine::battle::stack::QueuedBoost` 的类型别名；并无条件启用
  `#![forbid(unsafe_code)]`。
- **`dotzuki-runner`**：移除 `battle::hooks::install_compiled`（改用
  `BattleRules::compile` + `HookState::new` + `Battle::with_hooks`）；
  `SpeciesData` 与 `HookState` 新增字段；`GenericBindings` 字段改为私有
  （改用 `GenericBindings::from_compiled`）。
- **`dotzuki-web`**：顶层结构体可恢复时，`parse_rules_ron` 在模式错误下返回非空
  部分对象，并携带 `unparsed_type_entries` / `unparsed_type_chart_entries` 计数
  （请以 `ok === true` 判定成功，而非 `parsed !== null`）。`update_type_chart_ron`
  会拒绝 `den == 0` 和超过 `u32::MAX` 的倍率。

升级步骤见[迁移指南](migration/v0.15.0.zh-CN.md)。

### 架构清理、单一事实源与编辑器工具

- 移除六个核心 crate（`dotzuki-engine`、`dotzuki-rules`、`dotzuki-engine-dsl`、
  `dotzuki-engine-script`、`dotzuki-renderer`、`dotzuki-ui`）中的
  `#![feature(prelude_import)]`，并将裸机 `thumbv4t-none-eabi` CI 检查扩展至五个
  `no_std` crate（因 `ron 0.8.1` 引入 `serde/std`，`dotzuki-rules` 暂不纳入）。
- 通过 `BattleCtx` 传递规则宿主、追踪接收器与延迟 `TryBoost` 级联，从
  `dotzuki-runner` 移除 `scoped-tls`；新增 `HookScope::Direct` 的 `TryBoost` 级联
  排空，并在运行器中改为基于增量的 `u32` HP/MP 回写。
- 新增 `CompiledRuleset::collect_handlers_for_record`，与 `build_effects` 并列
  提供零 `Box::leak` 的规则钩子收集。
- 将 RON 克制表补丁（`dotzuki-rules::patch`）、项目脚手架
  （`dotzuki-runner::scaffold`）、VFS 查询（`dotzuki-runner::project_query`）和
  UI 面板调色板解析（`dotzuki-renderer::layout_engine::theme_tokens` 与
  `dotzuki-web::preview_ui_theme_json`）收拢为共享的 Rust/WASM 单一事实源。
- 新增内置系统 `.gui` 槽位模板、带注释/字符串/转义安全词法分析的 `.theme` 调色板
  编辑器、内联 `.scene` `@theme` 发现与预览、`GET /api/gui/themes`、加固后的
  `POST /api/project/game-theme`，以及缺失 `dotzuki-web/pkg-node` 时的 Vite
  启动告警。
- 将单体模块（`compiler`、`parser`、`game/runtime`、`game/menu`、`battle`、
  `battle/runtime`、`sim`、`check`、`mcp`）拆分为职责清晰的片段清单，并同步更新
  DSL 文档与 `doc-standard` 引用。

## v0.14.0

### Rust API 与移动 ABI 不兼容变更

- 战斗栈枚举 `dotzuki_engine::battle::stack::Event` 新增 `OnMiss`、`HookScope`
  新增 `Target`；`dotzuki_renderer::layout_engine::deserialize::parse_layout`
  按元素的 `type` 标签严格校验内置 GUI 元素结构；`dotzuki-web` 将项目诊断接口归入可选的
  `project-tools` 特性。
- 移动 ABI v1 新增 `dotzuki_mobile_host_event`、`dotzuki_mobile_copy_host`、
  `dotzuki_mobile_copy_panel`、`dotzuki_mobile_panel_action` 与
  `dotzuki_mobile_touch_layout`；导出的 `.dzpk` 资源包使用版本 5 的预编译场景索引并保留打包源码。

Rust 消费方与移动外壳的升级步骤见[迁移指南](migration/v0.14.0.zh-CN.md)。

### 移动端、主题换肤与零 Rust 创作工作台

- [响应式界面](../reference/dsl/gui.zh-CN.md#响应式界面)为 Web、Android、鸿蒙和 iOS
  播放器增加窗口层和手势绑定，编辑器在 **试玩** 中新增[**设备预览**](../how-to/publishing.zh-CN.md#预览窗口布局)。
- [手机触控](../how-to/publishing.zh-CN.md#测试手机触控)支持直接点按相邻的 NPC、对话框、
  剧情选项、暂停菜单、商店和战斗指令，并避开系统报告的[折痕](../reference/glossary.md#foldable-displays)与不安全边缘。
- 全局 `.theme` 调色板（`game.theme`）可一次性为运行器内置部件换肤，8 个标准
  `.gui` 文件（`Title`、`DialogBox`、`ChoiceBox`、`PauseMenu`、`PartyMenu`、
  `BagMenu`、`ShopMenu`、`BattleHud`）支持接管内置界面布局，具备保留帧脏区追踪与
  `dotzuki run --watch` 实时热重载（见[主题与样式指南](../how-to/themes.zh-CN.md)与 [UI 布局](../how-to/ui.zh-CN.md)）。
- 零 Rust 运行器新增大地图天气与环境色调、对话立绘、动画图块、多槽位存档、启动标题画面、
  装备槽位、自主巡逻与视线触发 NPC、`OnMiss` 战斗钩子，以及 `examples/vertical-slice` 旗舰示例工程。
- `dotzuki check` 基于共享 `ProjectFiles` VFS 统一覆盖 CLI 与 WASM，并配套
  `dotzuki simulate battle`、`dotzuki simulate playtest`、`dotzuki mcp` 与高密度地图布景图层。

## v0.13.0

禁用默认特性的 `dotzuki-runner` 和 `dotzuki-runner-web` 自定义构建，
需要启用 `script-boa` 才能运行依赖 JavaScript 的场景。
运行器特性与播放器资源的配置见[迁移指南](migration/v0.13.0.zh-CN.md)。

- 可通过桌面编辑器或 `dotzuki export --xiaohongshu` 导出[小红书小工具](../how-to/publishing.zh-CN.md#导出小红书小工具)离线 ZIP。
- 可在桌面编辑器中导出微信小游戏，也可使用 `dotzuki export --wechat-game` 导出。
  参见[发布指南](../how-to/publishing.zh-CN.md#导出微信小游戏)。
- iOS、Android、HarmonyOS 和微信小游戏的摇杆帽会随拇指移动。拖出外圈仍能行走，
  按住 A/B 时也能转向。拇指滑进另一动作键的中心即可换键。
- 自定义网页播放器可以读取对白和战斗选项、选择音乐，并让角色走到指定图块。
  [官网的村庄编辑与试玩](https://dotzuki.com/#playground)使用这些接口，让访客在浏览器中修改村庄并进入游戏。

## v0.12.0

### Rust API 不兼容变更

- 自定义战斗宿主改用 `HookState::new` 构造 `HookState`，通过
  `HookState::rules` 共享不可变的遭遇定义。字段替换和移动端宿主的更新步骤见
  [迁移指南](migration/v0.12.0.zh-CN.md)。

### 运行器与导出

- 零 Rust 运行器用原生解释器执行结构化场景。需要 JavaScript 的场景使用 Boa。
  两个后端都读取游戏 flag 的共享快照，并在场景结束时写回变化。参见
  [场景执行参考](../reference/dsl/scene.zh-CN.md)。
- 导出含有效 DSL 文件的项目时，所有导出目标都会在 `game.dzpk` 中包含
  [预编译场景数据](../reference/glossary.md#compiled-scene-assets)。运行器首次调用原生函数时才解码。
  包内保留原始源码，旧版播放器仍可读取。
- 运行器按字节预算缓存已解码的地图，并在多次遭遇之间共享战斗定义。参见
  [地图指南](../how-to/maps.zh-CN.md)和[战斗规则](../reference/battle-rules.zh-CN.md#零-rust-运行器中的规则所有权)。
- 编辑器 Play、Web 导出和移动外壳只更新帧缓冲中有变化的区域。索引文本复用字形行，
  四色转场可以使用打包后的快照。Web 和移动宿主复用立体声 PCM 缓冲区。
  CI 将六项工作负载的指令数与各自的基线比较。参见[游戏外壳参考](../reference/game-shell.zh-CN.md#运行器音频与性能基线)。

## v0.11.0

### Rust API 不兼容变更

- 输入掩码改用 `u16`，`GbButton::ALL` 包含十个按键。Q 和 E 分别映射到 L 和 R。
- `NpcRuntimeState` 保存当前步子的移动方向。`HookRecord` 和 `CompiledHook` 指定钩子持有者。
  `GameSave` 可以保存[回复点](../reference/glossary.md#battle-gameplay)。
- `init_pitch_slide` 返回起音时写入寄存器的值。`ChannelState` 记录定时休止状态。

Rust 适配器和移动外壳的更新步骤见[迁移指南](migration/v0.11.0.zh-CN.md)。

### 游戏机制与编辑器

- 零 Rust 战斗使用共享回合驱动器。强制换人后，对手剩余的行动会作用于新上场的成员。
  特性和携带道具钩子可以响应来袭技能，[易变状态](../reference/glossary.md#battle-stack)
  可以在持有者执行指定次数的技能行动后到期。多段攻击在目标倒下时停止，`TwoToFive`
  使用修正后的随机数抽取顺序。参见[战斗规则](../reference/battle-rules.zh-CN.md)。
- 场景调用 `heal()` 时记录玩家的地图、格子、朝向和海拔层，供重生使用。
  加载缺少该字段的 v3 存档时，入口出生点是默认回复点。
- 编辑器的**脚本**活动列出全局场景以及所有已配置脚本目录、故事目录中的场景。
  它会编译未保存的草稿，点击诊断可跳转至源码位置。浏览器欢迎页支持通过文件夹选择器打开项目。

### 输入、移动与播放

- 支持指针输入的宿主可以使用[点击移动](../how-to/maps.zh-CN.md#点击移动)。
  `find_route_matching` 按现有碰撞规则和搜索上限寻找最近可达的交互位置。
  移动端 ABI 1 新增指针点击和取消回调。
- 原生宿主缓冲短按。浏览器外壳按动画帧驱动固定模拟时钟、限制补帧，并按已渲染帧数计算 FPS。
  Escape 仅退出原生窗口。参见[游戏外壳参考](../reference/game-shell.zh-CN.md#运行时行为)。
- NPC 在迈步途中转身时保留该步的移动方向，JSON 快照也会保存这个方向。
  游戏可观察和自定义单个 NPC 的移动决策。
- 音频播放可恢复[音序器](../reference/glossary.md#audio)和 APU 的状态，在音乐暂停时推进音效，
  也可在不输出音频时推进逻辑帧。滑音、噪声位宽和立体声声道分配按音轨指令工作。
- 渲染器向消费方提供共用的图块调色板转换，并修正图块动画计数器。

## v0.10.1

本补丁版本恢复 DSL 在裸机目标上的编译，并纳入 `fix/gba-psg-audio` 消费者使用的 NPC 钩子。
请阅读[迁移指南](migration/v0.10.1.zh-CN.md)。已有 API 保持原有行为，没有破坏性变更。

- 将 DSL 整数检查中不可用的 `f64::fract()` 调用换成兼容 no_std 的检查。
  保留接受的整数范围及对无效参数的拒绝行为。
- CI 在 `thumbv4t-none-eabi` 上检查音频与 DSL 库。
- 在移动遍历中增加可选回调，处理可见且空闲的静止 NPC。
  已有入口保留原有的静止 NPC 行为。
- 用一个预分配向量收集 NPC 占用格，保留碰撞语义。

## v0.10.0

本版本整合此前仅存在于 `fix/gba-psg-audio` 分支的 GBA 音频与游戏行为修复。
请阅读[迁移指南](migration/v0.10.0.zh-CN.md)。

破坏性变更：

- `NpcRuntimeState::delay_counter` 从 `u8` 改为 `u16`，以表示 256 帧倒计时。
  请更新带类型的赋值及二进制存档适配器。

运行时新增与修复：

- 支持关闭默认 feature 的裸机音频，以及向物理 PSG 硬件转发寄存器写入。
  保留稀疏音乐/音效声道的位置，并在音效结束时释放等待状态。
- 修正滑音初始化、小数进位及到达目标后的终止行为。
- 增加显式启用的经典 NPC 游走策略；已有入口保留默认策略。
- 增加每个行动者执行前的回调，以及状态门之后带默认实现的招式解析钩子。
  消费游戏可用它们实现训练师行动和调用招式。
- 向外螺旋转场在有界遍历结束后终止。

## v0.9.1

本补丁版本保持 Rust API 不变，并替换导出的移动端控制布局。
重新生成自定义外壳前，请阅读[迁移指南](migration/v0.9.1.zh-CN.md)。

- Android 和 HarmonyOS 在游戏画面上绘制适配安全区的横屏控件。
  共享的触点归属逻辑支持移动与动作同时输入、保留短按，并在失焦、取消及尺寸变化时释放输入。
- 持久化控件大小、位置、不透明度、镜像布局、浮动方向盘和可选触觉反馈。
  在底部对话上方预留空间，包括较高的 HarmonyOS 屏幕。
- 为游戏自行维护的 iOS 外壳提供可复用的 UIKit Swift package 和接入指南。
- 增加共享 sanitizer 测试、Android 原生 instrumentation 和 iOS 模拟器 CI。
- 修复发布自动化，使其安装受支持的 Android SDK 包。

## v0.9.0

本版本包含不兼容的 UI API 变更，要求 Rust 1.88 或更新版本。
更新消费方前请阅读[迁移指南](migration/v0.9.0.zh-CN.md)。

不兼容变更：

- 移除已弃用的 `DialogConfig`、`FlexMenuConfig`、`YesNoConfig`、旧绘制包装函数，
  以及 flex-menu 的旧 `EdgeInsets`、`Justify`、`SizeMode` 类型。改用 `MenuConfig`
  与当前 widget 绘制函数。
- Static layout 的 `Context::set` 改为返回 `Result<(), ContextCapacityError>`，
  绑定数组满时不再 panic。调用方需处理返回值。

运行时新增与修复：

- 支持配置角色行走/跑步速度，为交通工具或地形覆盖移动速度，并在调用方驱动的
  演出中偏移角色位置。默认速度保持每次 update 2/4 像素。
- Game shell 缓存短按直到下一次 update，并在失焦时清空按住状态和待处理输入。
  一帧内的多次短按会合并。
- 同步 Android 与 Harmony runner 生命周期，拒绝 DSL 数值转换越界，对齐 native
  与 Boa 命令行为，实现 battle hook scope 和 handler 速度排序。

编辑器与验证：

- 支持 cardinal 和 47-mask blob autotile 的可视化 mask 分配、连续绘制/擦除、
  预览及规则原子保存。
- 支持原生分辨率场景素材的透明度感知选择、拖动/微移、撤销/重做、碰撞与事件
  叠加、像素编辑器往返，以及保存 `art.json` 时的 revision 检查。
- 增加编辑器语言选择与延迟加载、GBA 帧预算检查、MSRV/依赖/移动端/浏览器
  CI 门禁，并修正 Android SDK 安装包配置。

## v0.8.2

此补丁版本只新增 trait 实现，没有破坏性变更。使用方更新方式见
[迁移指南](migration/v0.8.2.zh-CN.md)。

- 新增：引擎自身的运行时状态现在可序列化——DSL 解释器（`Interpreter`、
  `InterpState`）、trigger manager、NPC 运行时状态、cutscene manager、连接过场、
  `CommandResult`、`Metatile` 以及 overworld 演出状态实现 `Serialize` 与
  `Deserialize`，DSL `Interpreter` 另有 `Debug` 与 `Clone`。需要逐帧
  `save_state` / `restore_state` 的游戏可以直接对引擎状态下快照并恢复，无需再
  固定一份私有引擎分支。

## v0.8.1

此补丁版本没有 API 变更。使用方更新方式见[迁移指南](migration/v0.8.1.zh-CN.md)。

- 修复：鸿蒙宿主改用分层启动图标（API 11 及以上要求），桌面显示游戏自己的图标
  而不是系统占位图。重新导出宿主即可生效；`dotzuki export --harmony` 模板与
  `scripts/export-mobile-host.py` 都会带上分层位图资源。
- 修复：安卓宿主改用自适应启动图标。manifest 指向 `@mipmap/ic_launcher`，模板
  同时带上 API 26 图层、旧式图标与各屏幕密度的位图。重新导出宿主即可生效。

## v0.8.0

本版本包含破坏性 API 与 feature gate 变更。使用方更新方式见
[迁移指南](migration/v0.8.0.zh-CN.md)。

破坏性变更：

- `FrameBuffer::save_png` 现在需要 `dotzuki-engine/image` feature。
- `dotzuki-engine-script` 中依赖 Boa 的导出现在需要 `script-boa` feature。
  使用默认 feature 的消费方不受影响；关闭默认 feature 的消费方需要
  显式启用它。
- `dotzuki_renderer::mon_icon` 现在需要 renderer 的 `resource` feature。
- Engine 与 DSL 的公开数据结构现在使用所属 crate 的确定性 `HashMap` 和
  `HashSet` alias，不再使用 `std::collections` 类型。
- `StoryStmt` 新增 `Return` variant。穷尽匹配需要处理它。
- 七个 `BattleEffects` 渲染方法新增可推导的 const 存储参数，`Tile` 现在按
  四字节对齐。

GBA 与 renderer 新增内容：

- Engine、DSL、script protocol、renderer、UI、rules、app 与 audio 路径现在可供
  裸机 ARM 消费方以 `no_std + alloc` 编译。
- 索引 framebuffer 提供显式 packed 与 word-aligned linear 存储。
  默认类型在所有目标上保持 packed；`LinearIndexedFrameBuffer` 与
  `LinearRgbaIndexedFrameBuffer` 为 DMA 提供每个调色板索引一个字节的存储。
- 索引 tile blit、裁剪行复制、framebuffer scroll、矩形复制与
  重叠安全的内部搬移降低 CPU 与内存分配压力。
- 瞬态战斗动画状态与 GBA 原地屏幕效果让消费方能够复用稳定帧，不再克隆
  160×144 索引缓冲区。

DSL 与布局新增内容：

- Schema v2 [`静态布局`](../reference/glossary.md)编译器把支持的 `.gui` 画面
  编译为借用式 Rust 布局数据，同时保留 `.gui` 作为创作源。
- 原生 AST core dispatcher 与 capability traversal 统一内建命令校验；
  `return` 现在具有一致的 parser、原生 interpreter 与 JavaScript 语义。

## v0.7.1

此补丁版本没有 API 变更。
使用方更新方式见[迁移指南](migration/v0.7.1.zh-CN.md)。

- 修复：发布的 `dotzuki` CLI 现在包含 Android 和 HarmonyOS 导出模板所需的移动
  ABI C 头文件。通过 crates.io 安装后可直接导出这两类工程，无需源码 checkout。

## v0.7.0

本版本没有破坏性的 API 变更。使用方更新方式见
[迁移指南](migration/v0.7.0.zh-CN.md)。

- Android：`dotzuki export --android` 会写出 arm64 Android Studio 工程，
  通过移动 ABI 版本 1 提供 Kotlin Activity、`Choreographer` 帧时钟、
  `SurfaceView` renderer、`AudioTrack` 输出、触摸控制、生命周期处理和
  `SharedPreferences` 存档。编辑器提供相同的导出入口，发布安装包包含 Android
  运行时静态库。
- 移动端外壳：`scripts/export-mobile-host.py --platform android|harmony` 可以把
  自定义游戏的 `dotzuki-mobile` 静态库包装进任一由引擎维护的外壳。
- CI 会交叉编译 Android 运行时，并组装教程项目的导出 APK。

- 修复：调试服务器的响应超时从 5s 提高到 300s，且服务器在转发每条命令前会排
  空滞留的过期响应——耗时的同步命令（大帧数预算的 `step_frames`）不会再扰乱
  FIFO 响应流。见[调试服务器参考](../reference/debug-server.md)。

## v0.5.4

workspace 版本回到 v0.5.x tag 序列（0.1.1 → 0.5.4）；版本线的来龙去脉见
[迁移指南](migration/v0.5.4.md)。中间的 `v0.5.2` / `v0.5.3` 两个 tag 在
workspace 版本仍为 0.1.1 时触发了发布工作流的 tag↔version 断言失败，没有发布
任何内容——本 tag 让两者重新对齐。

Breaking changes（都在大地图 NPC API；细节与步骤见
[迁移指南](migration/v0.5.4.md)）：

- `NpcDefinition` 与 `NpcRuntimeState` 新增 `wander_axis: NpcWanderAxis`
  字段——结构体字面量需要补上该字段。
- `advance_step` 不再推进 `repel_steps`；改在游戏自己的遇敌检查门槛里调用新的
  `tick_repel_step` 辅助函数。
- Wander NPC 遵循自己的轴向，不再有半径束缚；NPC 走路节奏为每 tile 16 帧
  （玩家速度的一半）。

从 pokered 游戏仓库下沉进引擎的游戏无关系统：

- `dotzuki-engine`：`items::mart`——交互式商店状态机（`MartState` +
  `MartBackend` + 现成的 `MartDriver`），见[商店](../reference/shops.md)；
  `overworld::presentation`——按帧计数的动画状态机（传送旋转、电梯震动、
  水面/花丛 tile、钓竿、推岩尘土、邮轮离港），见
  [大地图表现动画](../reference/overworld-presentation.md)；`link::codec`——
  共享的 JSON-line 分帧 codec 与广播 `Frame<M>` 信封，见
  [联机](../reference/link-play.md)。
- `dotzuki-engine-dsl`：`disk_loader`——带 mtime 热重载的磁盘场景 provider，
  见[运行时加载](../reference/dsl/runtime-loading.md)。
- `dotzuki-renderer`：`resource` 模块（feature）——PNG → 2bpp/1bpp/4bpp 转
  换、`AssetRoot` 路径解析、`ResourceManager` 素材缓存，以及面向 wasm/移动端
  的内嵌素材接缝，见[资源管理器](../reference/resource-manager.md)。
- `dotzuki-audio`：`manager`——`AudioManager`（音乐淡入淡出、NR50 主音量、
  跨音轨续播状态、帧后钩子）；`output`——`cpal` / `web-audio` feature 门控的
  设备输出，见[音频运行时](../reference/audio-runtime.md)。
- `dotzuki-app`：`debug_server`——通用 TCP JSON-line 调试服务器，见
  [调试服务器](../reference/debug-server.md)；`link`——`TcpTransport` /
  `LinkServer` / `LinkSession` 路由器，见[联机](../reference/link-play.md)。
- `dotzuki-web`：`game_shell` feature——wasm 与原生共用的 pixels+winit 游戏
  循环，见[游戏外壳](../reference/game-shell.md)；`link` feature——
  `BroadcastChannel` 联机传输。
- `dotzuki-ui`：游戏可以向 `FrameBufferPainter` 注入自定义 GB tile 字形。

本 release 还包含：

- 编辑器：原生桌面风格外壳（Lucide 图标）、随 GitHub Release 附带的 Electron
  安装包、云托管支持（相对 base、AI key 回退、优雅停机、健康检查端点）。

## v0.1.1

- runner 的 `modern-audio` feature 带来现代文件音频（WAV/OGG/FLAC/MP3）。
- `dotzuki new --template your-first-game`；编辑器的帮助面板可以在应用内渲染
  reference 页面。
- `dotzuki check` 在缺少 `battle.rules` 时会失败；CLI 会展示 runner 日志。
- 文档站：场景、UI 布局、素材三篇 how-to 指南（中英双语），并补全术语表。

## v0.1.0

首个发布版本（crates.io）。引擎 workspace 的版本线从 v0.5.x 预发布 tag
（`v0.5.0`、`v0.5.1`）重置为 `0.1.0`；每个 `dotzuki-*` crate 以 0.1.0 发布，
并落地 tag 驱动的发布管线：`workspace/scripts/publish-crates.sh`、发布工作流与
package-check PR 门禁。tag `v0.1.0` 的代码只比 `v0.5.1` 多一个提交——这次跳跃
没有 API 变更。预发布时代的消费者按[迁移指南](migration/v0.1.0.md)把 git tag 从
`v0.5.x` 换成 `v0.1.0`（或改成 registry 形式）。
