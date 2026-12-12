# 导出 iOS 游戏

> 本文是 `how-to/export-ios.md` 的中文翻译，同步至引擎版本 v0.13.0
>（源文档 commit a8ce89a3cd6f984d4aa25655837dd20b6f1662be）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: game authors, engine contributors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

构建共享移动运行时，并将[零 Rust 项目](../reference/glossary.md)打包为基于
`dotzuki-runner-mobile`（SwiftUI + Metal + `AVAudioEngine`）的 Xcode 工程。

开始前，请阅读[发布与升级](./publishing.zh-CN.md)，并在 macOS 上安装 Xcode 15+
和 [XcodeGen](https://github.com/yonaskolb/XcodeGen)（`brew install xcodegen`）。

## 1. 构建 Rust 移动运行时

安装 iOS Rust 目标，并在 `workspace/` 下构建 `dotzuki-runner-mobile`：

```bash
rustup target add aarch64-apple-ios
cd workspace
cargo build --release -p dotzuki-runner-mobile --target aarch64-apple-ios
```

产物为 `target/aarch64-apple-ios/release/libdotzuki_runner_mobile.a`，面向 arm64
iOS 真机。如果要在 Apple Silicon 的 iOS 模拟器上运行，请添加并构建
`aarch64-apple-ios-sim` 目标。

## 2. 导出 Xcode 工程

```bash
dotzuki export --ios path/to/your-game
```

也可直接指定预编译静态库：

```bash
dotzuki export --ios path/to/your-game \
  --mobile-lib path/to/libdotzuki_runner_mobile.a
```

命令会在 `<project>/dist/ios/` 生成：

- `project.yml` — XcodeGen 工程描述。
- `Sources/DotzukiApp.swift` — SwiftUI 应用、`MTKView` 渲染、`AVAudioEngine`
  PCM 音频流及 `UserDefaults` 存档持久化。
- `Sources/PlayerLayout.swift` — 触控按键、对话和菜单操作。
- `Sources/WindowHost.swift` — [响应式界面](../reference/dsl/gui.zh-CN.md#响应式界面)、
  触点捕获、外接手柄、文字输入和可选窗口服务。
- `Sources/PlayerRegions.swift` — 根据安全区边距、摄像头遮挡和生效的
  [折痕](../reference/glossary.md#foldable-displays)安排游戏画面和控件。
- `Sources/Screen.metal` — 用最近邻采样显示游戏纹理的顶点和片元着色器。
- `Sources/DotzukiBridge.h` 与 `Include/dotzuki_runner_mobile.h` —
  `dotzuki-runner-mobile` C ABI 桥接头文件。
- `Sources/Info.plist` — iOS 应用包元数据。
- `Resources/project.pack` — 打包后的项目数据、地图、预编译场景数据与音频资源。
- `Libs/libdotzuki_runner_mobile.a` — 运行时静态库（仅在指定 `--mobile-lib`、
  `DOTZUKI_IOS_MOBILE_LIB`，或在 `target/aarch64-apple-ios/release/` 自动找到
  时复制）。
- `README.md` — 生成和构建 Xcode 工程的快速参考。

## 3. 生成并在 Xcode 中运行

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

在 Xcode 中选择 iOS 真机目标（使用 `aarch64-apple-ios` 时；如构建了
`aarch64-apple-ios-sim`，则选择 Apple Silicon 模拟器目标），然后点击 **Run**。
