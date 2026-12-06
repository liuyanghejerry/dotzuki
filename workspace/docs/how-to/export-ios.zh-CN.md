<!--
  Layer: How-to
  Last verified: v0.12.0
-->

# 导出 iOS 游戏

将零 Rust 的 dotzuki 项目导出为基于 `dotzuki-runner-mobile`（SwiftUI + Metal + AVAudioEngine）的 Xcode 工程。

## 前置条件

- macOS、Xcode 15+ 以及 [XcodeGen](https://github.com/yonaskolb/XcodeGen)（`brew install xcodegen`）
- 如需从源码编译 `libdotzuki_runner_mobile.a`，需安装 Rust `aarch64-apple-ios` 目标（`rustup target add aarch64-apple-ios`）

## 1. 导出 Xcode 工程

```bash
dotzuki export --ios path/to/your-game
```

也可直接指定预编译静态库：

```bash
dotzuki export --ios path/to/your-game --mobile-lib path/to/libdotzuki_runner_mobile.a
```

命令会在 `<project>/dist/ios/` 生成：

- `project.yml` — XcodeGen 工程描述
- `Sources/DotzukiApp.swift` — SwiftUI + `MTKView` Metal 渲染、`AVAudioEngine` 音频输出、虚拟按键/点击寻路及 `UserDefaults` 存档桥接
- `Sources/DotzukiBridge.h` 与 `Include/dotzuki_runner_mobile.h` — `dotzuki-runner-mobile` C ABI 桥接头文件
- `Resources/project.pack` — 打包后的项目数据、地图、剧本与音频资源
- `Libs/libdotzuki_runner_mobile.a` — 运行时静态库

## 2. 生成并运行

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

在 Xcode 中选择真机或模拟器后点击 **Run** 即可运行。
