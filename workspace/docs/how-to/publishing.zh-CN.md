# 发布与升级游戏

> 本文是 `how-to/publishing.md` 的中文翻译，同步至引擎版本 v0.13.0
>（源文档 commit 736590a1cd9c3ba8deff568dcfcae62ba9cf2698）。
> 内容以英文源为准。

> - **Audience**: game authors, rust developers
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0
> - **Verified revision**: `290c3d89543e`

零 Rust 项目既可以作为可编辑的目录交付，也可以连同播放器一起导出。
开始前请核对[项目清单](../reference/project-manifest.zh-CN.md)，并在项目根目录运行下文示例。

## 交付可编辑的项目

复制 `.dotzuki-editor.json` 及其指定的数据、图像和场景目录。使用开发游戏时相同版本的
CLI 或编辑器。在复制出来的目录中，校验文件并启动游戏。

```bash
dotzuki check .
dotzuki run .
```

运行器把存档写入项目目录下的 `.dotzuki-save.json`。如果安装目录只读，
用 `dotzuki run . --save-file <writable-path>` 指定可写路径。

## 对项目做冒烟测试

```bash
dotzuki run . --headless --frames 60
dotzuki run . --headless --frames 120 --screenshot boot.png
```

这两条命令都以无头模式运行，无需打开窗口或音频设备。第二条将最后一帧写入 PNG。
加上 `--save` 可以测试游戏到达可存档状态时的写入行为。

## 测试手机触控

使用配套运行时重新导出游戏。触屏设备的 Web 播放器和 Android、鸿蒙、iOS 模板
把操作区放在游戏画面的侧边或下方。微信小游戏和小红书小工具保留帧内界面。
原有场景和存档可以继续使用。

1. 点[地图格子](maps.zh-CN.md#点击移动)行走。站到 NPC 的上下左右相邻格，
   点 NPC 所在格即可转身交谈。
2. 点对话框翻一页。出现选项后，直接点对应行确认。点问题文本或背后的地图会保留选项。
3. 点 **Start** 或**菜单**，进入**队伍**，点**装备**查看队员的装备。
   点两次**返回**回到主菜单。打开**背包**，滚动查看长列表。帧内列表提供**上一页**和**下一页**。
4. 点商店物品买卖一件，再点结果提示回到列表。战斗中可直接点指令或技能，
   再逐次点战斗文字框继续。
5. 点**存档**。由播放器管理存档时，菜单会显示相关说明。
   使用本地存档文件的运行器会列出存档槽，并提供**切换到读档**按钮。

打开选项或背包后旋转设备，检查选中行是否保持不变。
在[悬停态](../reference/glossary.md#foldable-displays)下，用下方操作区移动和交谈。
从按键滑过横向[折痕](../reference/glossary.md#foldable-displays)后再滑回，抬手检查按键是否已释放。
有竖向折痕时，检查画面和操作区是否分处两侧。浏览器未提供视口分段时，播放器使用整个窗口安全区。

请检查各语言的长文本。帧内[剧情选项](../assets/mobile-touch/web-choices.png)和
[战斗指令](../assets/mobile-touch/web-battle.png)每项最多显示八行，超出部分用省略号标记。
独立面板可滚动查看全文。

### 预览窗口布局

请使用支持 **设备预览** 的编辑器和配套的 Web 运行器。
[变更日志](../release-notes/changelog.zh-CN.md#尚未发布)列出了可用于这项检查的开发版本。

1. 在编辑器里打开 **试玩 > 设备预览**。
2. 在 **模拟设备** 中选择手机、平板或折叠屏。点击 **旋转**，再调整 **安全区附加边距**。
3. 选择折叠屏后，点击 **悬停** 并调整 **折痕位置**。在[悬停态](../reference/glossary.md#foldable-displays)下，
   上屏只读，请确保上屏没有必需的控件。使用 **三折叠屏** 时，选择 **三分区** 来测试两条不可操作带。
4. 打开 **触控热区**，调大 **界面缩放**，再改变 **像素密度**。
   检查[响应式界面](../reference/dsl/gui.zh-CN.md#响应式界面)的文字是否被裁剪，
   热区是否过小、重叠，控件是否被摄像头或折痕遮挡。
5. 如果项目包含响应式界面，在 **响应式界面** 中选择一个界面进行只读预览。
   选择 **跟随游戏** 恢复触控。切回桌面视图时无需重启游戏。

预设模拟窗口几何形状，无法验证具体设备的传感器或系统行为。
发布前，请在目标平台验证文字输入、返回、音频中断和触觉反馈。

### 没有折叠真机时回放布局

在引擎源码的 `workspace/` 目录下，安装 Rust 工具链后即可按平台选择测试。
鸿蒙测试需要 Linux、带头文件的 Node.js 24 和 C++17 编译器。
iOS 测试可在 macOS 或 Linux 上运行，需要带 Foundation 的 Swift 工具链。

```bash
bash scripts/test-foldables.sh harmony
bash scripts/test-foldables.sh ios
```

鸿蒙测试把模拟的显示和触控事件传给 ArkTS 事件处理器和 C++ 桥接层。
Swift 测试向 iOS 布局代码传入左右不对称的安全区、摄像头遮挡和折痕。
两者都调用原生 Rust 运行时，检查布局或输入处理。系统事件的投递和渲染效果
仍需在模拟器或设备上验证。

## 导出网页版

```bash
dotzuki export --web . --out dist/web
python3 -m http.server --directory dist/web
```

打开 `http://localhost:8000` 即可游玩。将 `dist/web/` 中的文件上传到静态网站即可分享游戏。
该目录包含 `index.html`、`wasm/` 下的 WebAssembly 运行器和 `game.dzpk`。
页面处理键盘输入和 WebAudio，并将存档写入 `localStorage`。在桌面编辑器中，
**试玩 > 导出 Web** 会使用随附的运行器执行同一导出操作。
如果单独安装了 CLI，请用 `--runner-pkg` 指定配套的 WebAssembly 包。
当浏览器报告主指针精度较低时，播放器启用触控布局。桌面布局保留键盘控制和点击移动。
Web 导出的 `--lang zh` 设置播放器页面的语言，包括触控提示和**菜单**按钮。
**返回**等游戏内文字跟随游戏语言。

各导出目标都会校验项目。分发前请先修复诊断报告中的问题。用 `--force` 可以导出含有
DSL 错误的包，播放器会在启动时报告这些错误。包中保留项目清单和源文件。通过校验且含有
DSL 文件的项目还会打入[预编译场景数据](../reference/glossary.md#compiled-scene-assets)。
配套播放器按需加载原生函数，旧版播放器可以读取随包源码。
CLI 收集的输入文件每个最多 16 MiB，合计最多 64 MiB。它会跳过构建目录、清单以外的隐藏文件
以及 `*.bak`。生成的场景数据额外占用包空间。完整收集规则见 [CLI 参考](../reference/cli.zh-CN.md)。

如果要编写自己的播放器页面，可以参考导出生成的 `index.html`。

| `WasmRunner` 方法 | 用途 |
|---|---|
| `WasmRunner.fromPack(bytes, saveJson?)` | 从 `Uint8Array` 形式的 `.dzpk` 启动游戏，可同时恢复存档 |
| `new WasmRunner(filesJson, saveJson?, language?)` | 从编辑器提供的 JSON 字符串启动，其中各文件的内容以 base64 编码 |
| `advance(inputBitmask)` | 将游戏模拟和音频推进一帧 |
| `story_prompt()` | 读取当前剧情提示的 JSON 字符串。对白包含 `text`，选择菜单包含 `choices` 和从零开始的 `selected` 索引。没有提示时返回 `undefined`。 |
| `present(ctx, full)` | 将累计变化绘制到 2D 画布。画布尺寸改变或上下文恢复后传入 `true` |
| `tick(inputBitmask)` | 推进一帧并返回完整的 RGBA 快照 |
| `take_audio()` | 取出交错排列的 44.1 kHz 立体声 `f32` 采样 |
| `width()` / `height()` | 读取帧缓冲尺寸（320 × 240） |
| `export_save()` / `import_save(json)` | 在可存档时导出当前状态，或恢复已有存档 |

自定义播放器页面还可以读取提示、选择音乐，以及控制角色在地图上的移动。

| `WasmRunner` 方法 | 用途 |
|---|---|
| `map_id()` | 读取当前地图 ID。纯对白项目返回 `undefined`。 |
| `set_touch_ui(true)` | 在第一帧前启用手机布局。传入 `false` 可恢复桌面布局。 |
| `enable_touch_panel()` | 把标准对话、选项、菜单、商店和战斗指令交给外壳面板显示。 |
| `touch_panel(after)` | 读取带 `revision` 和 `panel` 的 JSON 快照。首次传入零，后续传入显示中的版本号，内容未变化时返回 `undefined`。 |
| `panel_action(revision, action)` | 用从零开始的行号选取选项，或传入 −1 继续、−2 返回、−3 执行附加操作、−4 打开地图菜单。 |
| `touch_layout(input)` | 用 `Float32Array` 传入[安全矩形、标志与折痕](../explanation/mobile-architecture.zh-CN.md#共享触控控制器)，返回以 CSS 像素为单位的三个窗口矩形。 |
| `tap(x, y)` | 以帧缓冲像素坐标传入一次轻触。运行器在下一帧处理已接受的界面操作。 |
| `can_open_menu()` | 检查玩家能否用 Start 打开暂停菜单。 |
| `cancel_navigation()` | 在失焦或窗口尺寸变化时丢弃待处理的轻触并停止导航。 |
| `walk_to_tile(x, y)` | 寻路到当前地图中的绝对图块坐标。返回 `true` 表示已接受寻路请求。 |
| `npc_at_pixel(x, y)` | 以帧缓冲像素坐标检测指针下的 NPC。命中时返回含图块坐标的 `Int32Array`。 |
| `interact_at(x, y)` | 面向并交谈指定相邻图块上的 NPC。开始交互时返回 `true`。 |
| `battle_prompt()` | 读取战斗状态的 JSON 字符串，含 `text`、`choices`、`selected`、`player` 和 `enemy`。双方都有名称、当前和最大 HP。战斗以外返回 `undefined`。 |
| `set_music(id?)` | 按 ID 播放 `data/audio/music/` 中的曲目。省略 ID 可停止播放，未知 ID 返回 `false`。 |

每个模拟步调用一次 `advance`，之后在保留上次绘制内容的画布上调用一次 `present`。
需要整帧像素的宿主可以使用 `tick`，该方法自身会推进模拟。
输入掩码的第 0 至 7 位依次对应 A、B、Select、Start、右、左、上、下。

## 为微信和小红书导出构建 CLI

[桌面编辑器](https://github.com/liuyanghejerry/dotzuki/releases/latest)自带两个平台的播放器。
从 crates.io 安装的 CLI 也可以使用同版本编辑器的播放器文件。macOS 的资源目录是
`Dotzuki Editor.app/Contents/Resources/`，Windows 的资源目录是编辑器安装目录下的 `resources/`。

如果要在本地构建播放器，请检出与 CLI 版本对应的引擎标签，然后在源码的 `workspace/` 目录安装 CLI。
安装后保留源码目录，供 CLI 在首次导出时构建播放器。

```bash
cargo install --locked --path crates/dotzuki-cli
```

## 导出微信小游戏

在桌面编辑器中选择 **试玩 > 导出微信小游戏**。
使用[从源码构建的 CLI](#为微信和小红书导出构建-cli) 时，首次安装 Rust 目标，然后在游戏目录运行导出命令。

```bash
rustup target add wasm32-wasip1
dotzuki export --wechat-game .
```

1. 在微信开发者工具中导入 `dist/wechat-game`，选择含有 `project.config.json` 的那一层目录。
   默认的游客 AppID 可用于本地开发。
2. 点对话框或 **A** 推进对白，拖动摇杆行走，也可以单指点地图上的目的地。
   移动时可用右手拇指按住 **A** 或 **B**，滑进另一键的中心即可换键。
   支持 Web Audio 的客户端会在首次触摸后播放声音。
   在可存档的位置切到后台，再打开游戏，检查人物位置和剧情进度。
3. 真机预览时，加上 `--appid <你的小游戏AppID>` 重新导出，在开发者工具里点**预览**。
   也可以使用[微信小游戏测试号](https://developers.weixin.qq.com/miniprogram/dev/devtools/sandbox.html)。
   向同一目录重新导出会保留 AppID 和开发者工具设置。若客户端支持 Web Audio，切到后台再返回，检查声音能否恢复播放。
   缺少 Web Audio 的客户端会静音运行。

教程游戏已在鸿蒙手机上的微信中跑通。触屏可以推进对白、移动和战斗，重新打开游戏后保留了角色位置与战斗胜利标记，
从后台返回后也恢复了音频播放。[真机验证记录](https://github.com/liuyanghejerry/dotzuki/pull/136)

使用 crates.io 的 CLI 时，用 `--wechat-runtime` 指定编辑器资源目录下
`mobile/wechat-game/dotzuki_runner_mobile.wasm` 的路径。
游戏资源随代码分包一起分发。包大小限制见 [CLI 参考](../reference/cli.zh-CN.md#dotzuki-export---wechat-game-dir)。

## 导出小红书小工具

在桌面编辑器中选择 **试玩 > 导出小红书小工具**，即可生成[小红书小工具](../reference/glossary.md#xiaohongshu-mini-tool)离线包。
编辑器自带播放器。使用[从源码构建的 CLI](#为微信和小红书导出构建-cli) 时，请安装 Node.js 和 npm，并在游戏目录运行以下命令。
首次导出会下载指定版本的构建工具，生成的 JavaScript 播放器可用于后续导出。

```bash
rustup target add wasm32-wasip1
dotzuki export --xiaohongshu .
```

1. 在 `dist/xiaohongshu/game.zip` 找到可上传的 ZIP，入口 `index.html` 位于包的根目录。
2. 使用小红书的 `redapp` CLI 在本地预览时，将 ZIP 解压到空目录，
   运行 `redapp dev --dir <解压目录>`，打开命令输出的本地地址。
3. 点对话框或 **A** 推进对白，拖动摇杆或点地图移动。如果客户端支持小工具存储，
   请在可存档的位置关闭游戏，重新打开即可从该位置继续。

教程游戏已在小红书官方 `redapp dev` 模拟器中通过触控完成对话和战斗。
重启小工具后，游戏恢复了角色位置与战斗胜利标记。[模拟器验证记录](https://github.com/liuyanghejerry/dotzuki/pull/139)

使用 crates.io 的 CLI 时，用 `--xiaohongshu-runtime` 指定编辑器资源目录下 `mobile/xiaohongshu/` 的路径。
包体限制见 [CLI 参考](../reference/cli.zh-CN.md#dotzuki-export---xiaohongshu-dir)。

## 导出桌面版或移动版

```bash
dotzuki export --native . --out dist/native
dist/native/game --headless --frames 120 --screenshot native.png
```

CLI 会打印可执行文件路径。以 `.` 为项目参数时，文件名是 `game`（Windows 上为
`game.exe`）。以 `my-game` 等目录名为参数时，可执行文件使用该名称。
将可执行文件和 `game.dzpk` 一起分发。播放器打开同目录下的游戏包，并将存档写入该目录，
因此请选择可写的安装目录。播放器也支持旧的 `game.bundle.json` 格式。

请在每个待分发的桌面操作系统上构建对应版本。在引擎源码目录中，可以用 Cargo 构建本机播放器。
如果单独安装了 CLI，用 `--player-bin` 指定配套的可执行文件。桌面编辑器的
**试玩 > 导出原生** 会使用随附的播放器。移动端所需的运行库和导出步骤见
[Android 导出指南](export-android.zh-CN.md)或[鸿蒙导出指南](export-harmonyos.zh-CN.md)。

## 升级现有游戏

1. 备份 `.dotzuki-save.json`，用当前工具链运行 `dotzuki check .`。
2. 升级 CLI 或编辑器。再次校验项目，载入存档，运行一个场景并完成一场战斗。
   运行器支持格式版本 1 至 3 的存档，会拒绝更新格式的存档。
3. 使用各目标配套的播放器或运行库重新导出，分发更新后的预编译场景数据。

Rust 游戏应在 `Cargo.toml` 中一并更新各 `dotzuki-*` 依赖版本或 git 标签，然后在
游戏仓库中运行 `cargo update` 和 `cargo build`。升级自定义运行器或使用新的导出目标时，
请参阅[迁移指南](../release-notes/migration/v0.13.0.zh-CN.md)。
