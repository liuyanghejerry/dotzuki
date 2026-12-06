# 导出 iOS 游戏

> 本文是 `how-to/export-ios.md` 的中文翻译，同步至引擎版本 v0.13.0。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

> - **Audience**: game authors, engine contributors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

将零 Rust 的 dotzuki 项目导出为基于 `dotzuki-runner-mobile`（SwiftUI + Metal +
AVAudioEngine）的 Xcode 工程。

开始前，请阅读[发布与升级](./publishing.zh-CN.md)，并在 macOS 上安装 Xcode 15+
和 [XcodeGen](https://github.com/yonaskolb/XcodeGen)（`brew install xcodegen`）。
如需从源码编译 `libdotzuki_runner_mobile.a`，还需安装 Rust
`aarch64-apple-ios` 目标（`rustup target add aarch64-apple-ios`）。

## 1. 导出 Xcode 工程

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
- `Sources/DotzukiApp.swift` — SwiftUI + `MTKView` Metal 渲染、`AVAudioEngine`
  PCM 音频流、触控按键及 `UserDefaults` 存档持久化。
- `Sources/DotzukiBridge.h` 与 `Include/dotzuki_runner_mobile.h` —
  `dotzuki-runner-mobile` C ABI 桥接头文件。
- `Resources/project.pack` — 打包后的项目数据、地图、剧本与音频资源。
- `Libs/libdotzuki_runner_mobile.a` — 运行时静态库（仅在指定 `--mobile-lib`、
  `DOTZUKI_IOS_MOBILE_LIB`，或在 `target/aarch64-apple-ios/release/` 自动找到
  时复制）。

## 2. 生成并运行

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

在 Xcode 中选择真机或模拟器目标后点击 **Run** 即可运行。
