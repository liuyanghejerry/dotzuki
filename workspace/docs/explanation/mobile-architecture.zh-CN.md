# 移动端架构

> 本文是 `mobile-architecture.md` 的中文翻译，同步至引擎版本 v0.14.0
>（源文档 commit fb377c2047c1d07bde83c690b5a5500a84cf291b）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: rust developers, engine contributors
> - **Type**: explanation
> - **Status**: active
> - **Last verified**: v0.14.0

本文解释 dotzuki 为何采用一套 Rust 运行时契约，并为每个移动平台提供原生
外壳；Android 和鸿蒙使用同一套带版本号的 C ABI。

## 决策

[`mobile runtime`](../reference/glossary.md#engine)（移动运行时）是共用的游戏边界。
每个 [`mobile shell`](../reference/glossary.md#engine)（移动外壳）负责操作系统
要求的 API：

```text
零 Rust 项目 -> game.dzpk -> dotzuki-runner-mobile
                                  |
                  C ABI：帧 / RGBA / PCM / 存档 / 输入
                  /               |                 \
           iOS 外壳             Android 外壳          鸿蒙外壳
       Metal + Swift 音频   SurfaceView + AudioTrack  XComponent + GLES3
       SwiftUI/UIKit 生命周期    Kotlin Activity        ArkTS + OHAudio
```

Rust 侧加载项目数据、推进 `RunnerGame`、渲染 320×240 RGBA 帧、生成交错
双声道 PCM，并序列化存档。外壳控制显示时钟、纹理呈现、触摸输入、
音频回调、应用生命周期和私有存储。

这个划分沿用现有 iOS 的所有权模型：Swift 负责 Apple framework，Rust 通过
窄 C 接口导出数据和状态。Android 和鸿蒙分别通过自己的原生 UI、显示、音频、
生命周期与存储 API 实现相同的划分。

## 为什么 Android 窗口循环由外壳负责

早期的游戏专用 Android 移植把 `winit`、`pixels` 和 native activity 循环放在
Rust 内部，平台能力则从独立的 Kotlin overlay 和回调进入。共用 Android 外壳
现在负责 Activity、`Choreographer`、`SurfaceView`、`AudioTrack`、触摸控制和
`SharedPreferences`。Rust 保持在与鸿蒙相同的帧、输入、音频和持久化契约之后。

## 契约

`dotzuki-mobile/include/dotzuki_runner_mobile.h` 定义 ABI 版本 1。
契约包含以下几组能力：

| 分组 | 调用 | 所有权 |
|---|---|---|
| 生命周期 | `create`、`destroy`、`abi_version`、`last_error` | 外壳传入会被复制的 `.dzpk` buffer |
| 帧循环 | `tick`、`width`、`height`、`frame_len`、`copy_frame` | 游戏线程推进并复制 RGBA |
| 输入 | `tick` 的 bitmask | A、B、Select、Start、Right、Left、Up、Down 使用 bit 0–7 |
| 音频 | `audio_fill` | 一个实时消费者按 44.1 kHz 拉取双声道 PCM |
| 持久化 | `export_save`、`import_save` | 外壳把 UTF-8 JSON 存入平台私有存储 |

指针输入通过 `dotzuki_mobile_pointer_click` 接收 framebuffer 像素坐标。
[手机触控](../how-to/publishing.zh-CN.md#测试手机触控)支持帧内界面或独立面板。
外壳首次调用 `dotzuki_mobile_copy_panel` 时传入版本号零，零 Rust 运行器随即启用外壳绘制的面板，
返回 JSON 快照的 UTF-8 字节数。后续传入当前显示的版本号，内容未变化时返回零。
外壳通过 `dotzuki_mobile_panel_action` 提交显示中的版本号与行号或命令。
运行器拒绝过期版本，在下一次 tick 执行一个操作。此模式下只有地图点按使用帧缓冲坐标。
`dotzuki_mobile_cancel_pointer_input` 丢弃待处理的轻触并取消[导航](../reference/glossary.md#maps)。
外壳将指针调用与 tick 串行执行，并过滤黑边、虚拟按键、拖动与多指手势。
使用指针的外壳要求 Rust 库导出这两个符号。
[`MobileGame`](../reference/glossary.md#engine) 实现默认忽略指针，`tick` 的 bitmask 处理按键。
更新外壳及运行时库前，请阅读 [v0.14.0 迁移指南](../release-notes/migration/v0.14.0.zh-CN.md)。

Android 和 HarmonyOS 外壳调用 `dotzuki_mobile_copy_frame_update` 读取按行紧密排列的
RGBA 矩形。该接口累计多个游戏帧的变化，返回零字节时外壳跳过显示，音频继续推进。
创建或调整显示表面大小后，外壳请求完整矩形。使用此接口的外壳需链接导出该符号的运行库。
现有宿主仍可用 `dotzuki_mobile_copy_frame` 获取完整快照。

游戏线程独占帧和存档操作。一个音频回调可同时调用 `audio_fill`。
无锁的单生产者、单消费者 ring buffer 隔离游戏循环和音频回调。

移动宿主设置 `RunnerOptions::external_saves`。这会禁止磁盘加载与写入，
包括 Start 菜单里的 Save 命令。外壳在启动时导入存档，
并在稳定状态导出存档。

## 平台映射

| 关注点 | iOS | Android | 鸿蒙 |
|---|---|---|---|
| 帧时钟 | `CADisplayLink` | `Choreographer` | XComponent 原生帧回调 |
| surface | `MTKView` / Metal | `SurfaceView` / Canvas | `XComponent` / `NativeWindow` |
| 像素 | Metal 纹理上传 | 最近邻 bitmap 复制 | EGL/GLES3 纹理上传 |
| 音频 | `AVAudioEngine` 回调 | `AudioTrack` stream | OHAudio renderer 回调 |
| 生命周期 | UIKit/SwiftUI | Activity | `UIAbility` 与页面生命周期 |
| 存档 | app container | `SharedPreferences` | Preferences |

Android 和鸿蒙导出器通过 ABI 版本 1 实现各自列出的能力。现有 iOS 外壳通过
游戏专用 ABI 沿用同一所有权模式，迁移时不需要改变 `RunnerGame` 或项目 pack。

## 兼容边界

外壳依靠 `dotzuki_mobile_abi_version()` 判断契约版本。项目 pack 与平台无关。
存档兼容仍由 `SAVE_VERSION` 管理，不由外壳或 C ABI 版本管理。

Rust 编译器把鸿蒙 target 列为带 host tools 的 Tier 2 target，但仍需配置 OpenHarmony
SDK linker。华为 NDK 样例定义了生成外壳所采用的 XComponent 和 OHAudio 接法：

- [Rust 鸿蒙 target 支持](https://doc.rust-lang.org/rustc/platform-support/openharmony.html)
- [华为 NDK XComponent 样例](https://gitee.com/harmonyos_samples/ndk-xcomponent)
- [华为 Node-API 指南](https://developer.huawei.com/consumer/cn/doc/harmonyos-guides-V5/napi-introduction-V5)

## 自定义 Rust 游戏

`dotzuki-mobile` 提供 `MobileGame`、不透明运行时、PCM 队列和
`export_mobile_abi!`，不依赖具体游戏、渲染器或设备后端。
`dotzuki-runner-mobile` 只负责 `RunnerGame` 和 `.dzpk` 的适配。
自定义 Rust 游戏实现同一接口并导出自己的工厂；每个应用只链接一个工厂。
工厂定义初始化字节和存档 JSON；宿主从运行时查询画面尺寸。

公共 Android 和鸿蒙宿主使用单调时钟按 59.7275 Hz 推进游戏、最近邻采样、
适配安全区的触控覆盖层和 44.1 kHz PCM。它们每 500 ms 检查已提交存档，并在生命周期切换时
刷新。游戏决定何时提交存档。持久化是异步的；如果刷新完成前进程被终止，
最近一次提交可能丢失。销毁运行时前必须停止音频回调。

自定义静态库可通过 `scripts/export-mobile-host.py --help` 查看宿主导出参数，
无需经过零 Rust 项目校验和打包。输出目录必须为空。游戏的构建脚本只提供库、
初始化字节、名称和包标识，平台源代码仍在引擎仓库维护。

## 共享触控控制器

当前原生模板需要配套静态库，提供面板接口与 `dotzuki_mobile_touch_layout`。
布局接口接收窗口安全矩形、左手模式、鸿蒙模式、虚拟按键三个标志以及最多两条生效的
[折痕](../reference/glossary.md#foldable-displays)，
所有尺寸均使用逻辑单位。接口返回游戏、操作区和可选说明区的矩形。
每个矩形依次包含左边界、上边界、宽度和高度。外壳等比缩放游戏画面，用同一变换映射触点。

Android 通过 Jetpack WindowManager 获取折痕。鸿蒙先把显示器坐标转换为窗口坐标，
再把像素转换为 vp。在[悬停态](../reference/glossary.md#foldable-displays)下，鸿蒙播放器
从折痕中心向上至少避让 16 vp、向下至少避让 40 vp，
并覆盖系统报告的整条折痕。iOS 模板使用 SwiftUI 安全区，并在支持的 SDK 上查询
生效的分隔区与遮挡区。Web 播放器读取 CSS 安全区和视口分段。
系统未报告折痕时，播放器按连续窗口布局。旋转或折叠设备会保留游戏实例。

Android 和鸿蒙在操作区内使用共享 C++ 控制器。手指滑出操作区后，该触点失效，必须重新落指。
两端支持横竖屏并提供原生布局编辑器。
编辑期间外壳暂停游戏，失焦时释放触点和游戏输入。

[DotzukiTouch package](../../crates/dotzuki-mobile/controls/README.zh-CN.md)
为 iOS 宿主提供采用同一控制器的 UIKit 覆盖层，不替换现有 iOS 游戏外壳。
宿主把输入回调和设置暂停回调转交给自己的运行时。
组件文档包含接入契约和共享控制器测试命令。

布局设置属于设备外壳，不写入游戏存档。ABI 保持版本 1，
A/B/Select/Start 和四方向仍使用原来的输入位。
自定义游戏可以省略面板数据，保留自己的界面。
