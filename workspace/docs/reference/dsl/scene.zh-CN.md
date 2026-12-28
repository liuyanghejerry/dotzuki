# Scene DSL 参考（`.scene`）

> 本文是 `reference/dsl/scene.md` 的中文翻译，同步至引擎版本 v0.14.0
>（源文档 commit b5b54538f756c9ddadc370c1a3aa2809296640d0）。
> 内容以英文源为准；发现不一致请更新英文源再同步翻译。

`.scene` 剧情文件的权威语法——场景结构、变量、剧情线、对话、选项、控制流与 trigger
绑定——以 `dotzuki-engine-dsl` 解析与编译的实现为准。

> - **Audience**: DSL authors
> - **Type**: reference
> - **Status**: active
> - **Last verified**: v0.14.0

本页按代码实现来描述[游戏 DSL](../glossary.md) 的 `.scene` 文件；当代码与旧文档不一致时，
以代码为准。`文件:行号` 或 `文件`（`symbol`）引用均相对于仓库中的
`crates/dotzuki-engine-dsl/src/`。各构造
编译成什么，见 [codegen 约定](./codegen.md)；场景内的 `ui { }` 块见
[GUI DSL 参考](./gui.md)；`@theme` / `@style` / `@atlas` 见
[主题与样式参考](./theme-style.md)。分步上手见[快速入门](../../tutorials/quickstart.md)。

## 文件结构

一个 `.scene` 文件包含一个 `game_scene <Name> { ... }` 文档（parser/expr_scene.rs:459-523）：

```dsl
game_scene StartTown {
    @storylines {
        @speaker("Guide") { "Welcome to StartTown!" }
    }
}
```

花括号内，以下块可以任意顺序出现：

- `@variables { ... }`——场景变量
- `@storylines { ... }`——未命名剧情线（一个 `main` 函数）
- `@storyline("name") { ... }`——带 `@trigger` 绑定的具名剧情线
- `@load { ... }`——场景入口处理器（至多一个）
- `ui { ... }`——内联 UI 布局
- `@theme` / `@style` / `@atlas` 块

`game_scene` 外部的顶层可以出现零条或多条 `@import "<relative-path>.scene"` 指令
（`compiler/pipeline_compile.rs`，`strip_scene_imports`）；见下文 [`@import`](#import)。
编译器在项目配置的 DSL 目录中按扩展名发现文件（`compiler/discover.rs`，
`DSL_EXTENSIONS` / `discover_dsl_files`）。顶层的 `screen` 与 `component` 形式属于
`.gui` 文件而非场景（parser/expr_scene.rs:362-390）；见 [GUI DSL 参考](./gui.zh-CN.md)。

### `@import`

`@import "<relative-path>.scene"` 将另一场景的 `@variables` 与可调用 `@storyline`
定义引入当前场景（`compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）：

```dsl
// assets/scenes/TownHelpers.scene
game_scene TownHelpers {
    @variables {
        welcome_bonus = 50
    }
    @storyline("greetVisitor") {
        @speaker("Guide") { "Welcome to StartTown!" }
    }
}
```

```dsl
// data/maps/StartTown/script.scene
@import "../../../assets/scenes/TownHelpers.scene"

game_scene StartTown {
    @storylines {
        greetVisitor()
        giveMoney(welcome_bonus)
    }
}
```

路径解析与合并规则：

- **相对路径**——编译器在项目配置的 DSL 目录范围内，相对于发起导入的 `.scene` 文件解析
  路径（`compiler/pipeline_compile.rs`，`resolve_import_path`；`compiler/discover.rs`）。
  目标缺失、绝对路径、逃出根目录的 `..` 路径段以及循环导入都会使编译失败
  （`compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）。
- **菱形去重与命名冲突**——对同一规范路径的重复导入按后序遍历去重
  （`compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）。两个不同的被导入文件
  若声明同名的 `@variables` 或 `@storyline`，编译会报错
  （`compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）。
- **本地优先**——导入方场景本地声明的 `@variables` 与 `@storyline` 会覆盖同名导入项
  （`compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）。
- **触发器归属**——`@trigger` 绑定保留在声明该剧情线的原场景上。编译器会剥离导入副本上的
  `@trigger` 块以避免路由重复，并在 `CompileReport.imported_storylines` 中记录
  `(importing_scene, storyline, declaring_scene)` 来源三元组
  （`compiler/pipeline_compile.rs`，`CompileReport`；
  `compiler/pipeline_resolve.rs`，`resolve_scene_recursive`）。

## 词法规则

- **注释**——`//` 到行尾，`/* ... */` 跨行（lexer.rs:348-374）。
- **块与缩进**——花括号界定每个块。词法器仍会强制缩进规范：每层 2 或 4 个空格，单位
  必须贯穿整个文件保持一致，tab 会被拒绝（lexer.rs:168-178、328-346）。缩进 token
  从不改变花括号块的含义；解析器会跳过它们（parser/types.rs:172-179）。
- **字符串**——`"..."` 或 `'...'`，支持转义 `\n`、`\t`、`\r`、`\\`、`\"`、`\'`
  （lexer.rs:376-400）。
- **数字**——十进制（可选小数部分）与 `0x` 十六进制；前导 `-` 会并入字面量
  （lexer.rs:402-436）。
- **标识符**——字母、数字、`_`、`.`、`-`（lexer.rs:438-447）。`true` / `false` 是布尔
  字面量，`game_scene` / `screen` / `ui` 是保留字（lexer.rs:449-458）。
- **指令**——`@name` token（lexer.rs:460-489）。顶层 `@import` 指令在词法分析前先行解析
  （`compiler/pipeline_compile.rs`，`strip_scene_imports`）。词法器识别的指令名：
  `variables`、`theme`、`style`、`atlas`、`storylines`、`storyline`、`load`、`speaker`、
  `say`、`choice`、`option`、`run`、`if`、
  `else`、`each`、`command`、`trigger` 与 `t`。任何其他 `@name` 会词法化为文本为 `@name`
  的标识符 token，从而解析为以该字面量为名字的裸命令
  （lexer.rs:487；parser/ui_stmt.rs:200-227）——见[裸命令与剧情线调用](#裸命令与剧情线调用)。

## 表达式

表达式出现在 `@variables` 初始化器、`@if` 条件、赋值、命令实参、`@speaker` / `@say`
名字、`@each` 来源与 `@trigger` 值中。

- **字面量**——字符串、数字、`true`、`false`（parser/expr_scene.rs:171-178）。
- **数组**——`[a, b, c]`（parser/expr_scene.rs:193-217）。
- **对象**——`{ key: value, ... }` 解析为对象字面量（parser/expr_scene.rs:218-245）。JS codegen
  原样输出它们（js_storyline.rs:132-138）；原生解释器会报错拒绝它们，所以在解释器
  路径上不要使用（interpreter.rs:670-674）。
- **变量与调用**——`name` 与 `name(arg, ...)`（parser/expr_scene.rs:179-187、464-488）。表达式中的
  调用面向同步查询编译并冠以 `game.` 前缀；DSL 没有成员访问，所以要写 `getFlag("X")`
  而不是 `game.getFlag("X")`（codegen/js_storyline.rs:99-109）。由于剧情线以异步方式
  执行，在表达式内部调用同场景或经 `@import` 引入的 `@storyline`（如
  `@if (greetVisitor())`、`@variables` 初始化器或另一调用的实参）会使编译失败
  （`compiler/pipeline_compile.rs`，`validate_scene_storyline_calls` /
  `validate_merged_scene_semantics`）。
- **圆括号**用于分组子表达式（parser/expr_scene.rs:188-192）。

运算符优先级，从最高到最低：

| 优先级 | 运算符 | Parser |
|---|---|---|
| 一元 | `!` `-` | parser/expr_scene.rs:151-169 |
| 乘法 | `*` `/` | parser/expr_scene.rs:123-141 |
| 加法 | `+` `-` | parser/expr_scene.rs:103-121 |
| 比较 | `<` `>` `<=` `>=` | parser/expr_scene.rs:73-101 |
| 相等 | `==` `!=` | parser/expr_scene.rs:53-71 |
| 按位与 | `&` | parser/expr_scene.rs:43-51 |
| 逻辑与 | `&&` | parser/expr_scene.rs:33-41 |
| 按位或 | `\|` | parser/expr_scene.rs:23-31 |
| 逻辑或 | `\|\|` | parser/expr_scene.rs:13-21 |
| 三元 | `cond ? a : b` | parser/types.rs:203-parser/expr_scene.rs:11 |

运行时语义与 JavaScript 对齐：

- `==` / `!=` 严格比较，绝不跨类型（interpreter.rs:111-119）。
- `&&` / `||` 短路求值并返回其中一个操作数（interpreter.rs:718-733）。
- `&` / `|` 把两侧经 JS `ToInt32` 转换（interpreter.rs:121-129、817-818）。
- `<` `>` `<=` `>=` 转换为数字（interpreter.rs:811-814）。
- 任一侧为文本时 `+` 拼接，否则做数字加法（interpreter.rs:799-805）。
- 条件使用 JS 真值规则：`false`、`0`、`NaN`、`""` 与 `undefined` 为假值
  （interpreter.rs:96-106）。

## 顶层块

### `@variables`

`@variables { name = expr }` 声明场景变量。初始化器可以是任意表达式——数字、字符串、
布尔值、数组、基于其他已声明变量的算术（parser/expr_scene.rs:551-572）：

```dsl
game_scene StartTown {
    @variables {
        gold = 500
        name = "RED"
        has_potion = true
        discount = 10 + 5
    }
    @storylines {
        @speaker("Guide") { "Welcome!" }
    }
}
```

声明编译为模块作用域的 `let` 语句，在剧情线函数之前输出（js_variables.rs:21-46）。
调用形式的初始化器会编译为不带 `game.` 前缀的裸调用（js_variables.rs:93-96），所以
初始化器请限于字面量、数组与基于已声明变量的表达式。剧情线中对 `@variables` 名字的
赋值会修改模块作用域的绑定，而不是遮蔽它（js_storyline.rs:543-548）。引用未定义变量
的初始化器是语义错误（parser/ui_stmt.rs:723-733）。

### `@storylines` —— 未命名剧情线

`@storylines { ... }` 容纳语句；编译器把这条剧情线命名为 `main`（parser/expr_scene.rs:478-486），
并输出 `export async function storyline_main()`（`compiler/disk.rs`，`emit_scene_js`；
js_storyline.rs:483-513）。

### `@storyline("name")` —— 具名剧情线

具名剧情线先声明 `@trigger` 绑定，再写语句。名字必须是带引号的字符串
（parser/expr_scene.rs:601-634）：

```dsl
game_scene ProfLab {
    @storyline("talkProf") {
        @trigger(map = "ProfLab", npc = 1)
        @speaker("Prof") { "Hello!" }
    }
}
```

`@trigger` 声明必须出现在语句之前（parser/expr_scene.rs:609-627）。一条剧情线可以携带多个
`@trigger`，让多个地图对象路由到同一个处理器（ast.rs:203-207）。每条具名剧情线编译
为 `export async function storyline_<name>()`（js_storyline.rs:494-513）。

### `@load` —— 场景入口

`@load { ... }` 在场景加载时运行。一个场景只允许一个 `@load` 块；出现第二个是解析错误
（parser/expr_scene.rs:491-501）：

```dsl
game_scene ProfLab {
    @load {
        setFlag("LAB_ENTERED")
    }
}
```

它编译为 `export async function <SceneName>OnLoad()`（js_storyline.rs:504-511），并接入
生成的地图配置的 `onLoad` 字段（config_gen.rs:81-83）。

### `ui { }`、`@theme`、`@style`、`@atlas`

- `ui { ... }`——内联 UI 布局（parser/expr_scene.rs:505、1306-1320），编译为 `<SceneName>_ui.json`
  （`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`）。组件语法见 [GUI DSL 参考](./gui.md)。
- `@theme` / `@style` / `@atlas`——颜色主题、可复用样式与纹理 atlas（parser/expr_scene.rs:502-504）。
  语法与输出见[主题与样式参考](./theme-style.md)。

## 剧情语句

剧情线是一串按顺序执行的语句，每条异步效果都会 await。语句可嵌套在 `@choice` 选项体、
`@if` 分支与 `@each` 体内（parser/expr_scene.rs:805-parser/ui_stmt.rs:16）。

### `@t` —— 双语文本

[`@t("en", "中文")`](../glossary.md)（双语文本语法）是本地化字符串字面量。实参按位置
排列：第一个是 `en`，第二个是 `zh`（parser/expr_scene.rs:286-289、501-526）。在所有编写文本的
位置使用它——`@speaker` / `@say` 行（parser/ui_stmt.rs:48-51）与 `@option` 标签
（parser/ui_stmt.rs:78-83）——也可用于任意表达式位置，此时它解析为本地化字面量并编译为
`game.t("en", "zh")`（parser/expr_scene.rs:175-177；js_storyline.rs:79）。多余的实参可以解析，但
codegen 会忽略（parser/expr_scene.rs:286-289；i18n.rs:10-18）。宿主的当前语言在运行时选择变体，
回退顺序为 `en`，然后是第一对（i18n.rs:10-18；interpreter.rs:613-625）。见
[i18n 指南](../../how-to/i18n.md)。

### `@speaker` —— 玩家发起的对话

`@speaker(name) { "line" ... }` 标记玩家与 NPC 交谈时发起的对话（ast.rs:221-225）。
名字可以是任意表达式；行内容是一个或多个普通字符串或 `@t` 字面量
（parser/ui_stmt.rs:18-59）：

```dsl
game_scene ProfLab {
    @storylines {
        @speaker("Prof") {
            "Hello!"
            "Welcome to the lab."
        }
        @speaker("") { "The machine hums." }
    }
}
```

名字的行为（js_storyline.rs:197-259）：

- `""`——旁白形式：行内容原样渲染，不带前缀。
- 非空字符串——渲染时带 `"Name: "` 前缀。
- 其他任意表达式——模板字符串，`${name}: text`。

各行用 `\n` 拼接成一次 `await game.showText(...)` 调用（js_storyline.rs:211-256）。

### `@say` —— 过场对白

`@say(name) { "line" ... }` 语法与 `@speaker` 相同，编译出的 `game.showText` 输出也
相同（js_storyline.rs:149-158）。它标记自动触发剧情线内的脚本化对话，NPC 依次发言；
两者区别在语义而非输出（lexer.rs:16-21；ast.rs:226-230）：

```dsl
game_scene ProfLab {
    @storyline("labIntro") {
        @trigger(map = "ProfLab", on_enter = true)
        @say("Prof") { "Hey! Wait!" }
        @say("") { "The professor hands you a device." }
    }
}
```

玩家发起的交谈用 `@speaker`，过场对白用 `@say`。

### `@choice` / `@option`

`@choice { @option(label) { ... } ... }` 弹出一个菜单。标签是普通字符串或 `@t` 字面量；
每个选项体容纳语句（parser/ui_stmt.rs:61-95）：

```dsl
game_scene StartTown {
    @storylines {
        @choice {
            @option(@t("Ember", "炎")) {
                @speaker("Guide") { @t("A fire type!", "火系！") }
            }
            @option(@t("Dew", "水")) {
                @speaker("Guide") { @t("A water type!", "水系！") }
            }
        }
    }
}
```

一个 choice 编译为 `const choice = await game.showChoice([...]);` 加一条 if/else 链；
最后一个选项是 `else` 分支（js_storyline.rs:266-319）。结果索引越界时执行最后一个
选项（interpreter.rs:364-370）。没有任何 `@option` 的 `@choice` 是语义错误
（parser/ui_stmt.rs:813-831）。

### `@if` / `@else`

`@if (cond) { ... } @else { ... }` 基于表达式分支。`@else @if (cond) { ... }` 链式
写法可用（parser/ui_stmt.rs:97-169）：

```dsl
game_scene StartTown {
    @variables { gold = 500 }
    @storylines {
        @if (gold >= 1000) {
            @speaker("Clerk") { "You are wealthy!" }
        } @else @if (gold >= 100) {
            @speaker("Clerk") { "A modest purse." }
        } @else {
            @speaker("Clerk") { "Short on coins." }
        }
    }
}
```

条件可以调用 `getFlag("X")` 这样的同步查询；条件中出现异步命令在原生解释器中是运行时
错误（interpreter.rs:464-483）。

### `@each`

`@each item in expr { ... }` 对数组的每个元素执行一次循环体。`in` 关键字可选
（parser/ui_stmt.rs:171-190）：

```dsl
game_scene StartTown {
    @variables { items = ["POTION", "ETHER"] }
    @storylines {
        @each item in items {
            @speaker("") { @t("Found an item!", "发现了道具！") }
        }
    }
}
```

在原生解释器中，来源必须求值为数组（interpreter.rs:484-523）。JS codegen 输出
`for (const item of ...)`（js_storyline.rs:366-396）。旧式的双变量形式
`@each (item, index)` 不存在。

### 赋值

`name = expr` 给局部或模块变量赋值（parser/ui_stmt.rs:192-198）：

```dsl
game_scene StartTown {
    @variables { gold = 500 }
    @storylines {
        gold = gold - 100
        setFlag("BOUGHT_POTION")
    }
}
```

普通赋值（值不是调用）按源码顺序提升到剧情线函数顶部，因此它们相对对话的顺序无关
紧要（js_storyline.rs:525-571；解释器在 interpreter.rs:264-300 处保持一致）。值为
调用的赋值留在原地并 await，因此 `result = startBattle(...)` 绑定战斗结果
（js_storyline.rs:398-428）。每个被赋值的名字都会预先声明，因此 `@if` / `@choice`
分支内的赋值在分支结束后仍然可见（js_storyline.rs:557-571）。给 `@variables` 名字
赋值会修改模块作用域的变量（js_storyline.rs:543-548）。

### 裸命令与剧情线调用

`name(args)`——或无实参的 `name`——在当前场景定义了同名 `@storyline("name")` 时调用该
同场景或导入的剧情线，否则调用 `game` API 函数。任何不是 `name = ...` 的标识符语句都
解析为命令语句（parser/expr_scene.rs:805-parser/ui_stmt.rs:16、1218-1245）。

当 `name` 匹配当前场景中的 `@storyline("name")`（本地声明或经 [`@import`](#import)
继承）时，该调用会以异步子程序方式执行目标剧情线（JS 侧生成 `await storyline_name(...)`，
见 codegen/js_storyline.rs:675-745；原生解释器推入嵌套调用帧，见
interpreter.rs:754-821）：

```dsl
game_scene StartTown {
    @storyline("grantStarterPack") {
        giveItem("POTION", 3)
        heal()
    }
    @storylines {
        grantStarterPack()
        @speaker("Guide") { "Your party is ready." }
    }
}
```

剧情线子程序规则：

- **仅限语句或直接赋值右侧**——剧情线调用可以作为独立语句（`grantStarterPack()`），或作为
  赋值的直接右侧（`outcome = grantStarterPack()`，子程序结束时绑定 `undefined`）。在
  `@if` 条件、`@each` 数据源、`@variables` 初始化器、`@speaker` 头部或实参表达式内部调用
  剧情线都会使编译失败（`compiler/pipeline_compile.rs`，`validate_merged_scene_semantics`）。
- **提前返回与递归深度上限**——子程序内的 `return` 退出当前子程序并回到调用方剧情线继续
  执行（interpreter.rs:766-783）。原生解释器将嵌套剧情线调用深度限制为 `32` 层
  （interpreter.rs:791-796）。
- **完成记录**——子程序无错返回时（包括提前 `return`），两种执行后端都会把它的原始剧情线名
  记入 `GameSave::completed_storylines`，从而解锁 `@trigger(after = ...)` 路由；出错终止
  的调用不会记录（codegen/js_storyline.rs:688-785；interpreter.rs:577-588、766-783）。

当 `name` 不匹配场景内的剧情线时，语句编译为 `await game["name"](args...)`
（codegen/js_storyline.rs:718-745）：

```dsl
game_scene StartTown {
    @storylines {
        giveItem("POTION", 3)
        heal()
    }
}
```

在零 Rust 项目中，`heal()` 会回复全队，并记录玩家的[回复点](../glossary.md#battle-gameplay)。

同步查询的返回值出现在裸命令位置时会被丢弃（interpreter.rs:543-566）；结果有用时请
给调用赋值。无法识别的 `@name(...)` 形式（例如旧式的 `@goto(...)`）也会落到这里，成为
名字包含 `@` 的命令（lexer.rs:487），而 game API 并没有注册这些名字。

### `@command`

`@command("name", args...)` 是指令形式的逃生通道：第一个实参必须是给出命令名或剧情线名的
字符串字面量，其余实参原样传递（parser/ui_stmt.rs:234-286）：

```dsl
game_scene StartTown {
    @storylines {
        @command("giveItem", "POTION", 3)
    }
}
```

它按与裸命令一致的派发规则编译（codegen/js_storyline.rs:718-745）。

### 设备请求

零 Rust 运行器支持在剧情线中调用 `@command("device", "text:name")`。
[窗口宿主](../glossary.md#scenes--ui)负责输入法组词期间的编辑。场景等待输入结果。
提交时，运行器向存档变量 `name` 写入最多 256 个 Unicode 标量值。
取消、失焦或宿主不支持文字输入时，变量保持原值，剧情继续。

```dsl
game_scene Welcome {
    @storylines {
        @command("device", "text:name")
        @speaker("Guide") { "Welcome!" }
    }
}
```

[下载 `welcome.scene`](../../assets/mobile-touch/welcome.scene)。

使用 `haptic:20` 请求触觉反馈（1–500 毫秒），使用 `orientation:portrait`、
`orientation:landscape` 或 `orientation:auto` 请求窗口方向。
宿主可以提供近似的反馈，也可以拒绝请求。平台跳过请求时，游戏仍须可玩。
[响应式界面](gui.zh-CN.md#响应式界面)的手势绑定也支持这些命令。

### `@run` —— 原生 JavaScript

`@run { ... }` 内嵌原生 JavaScript。词法器原样捕获整个块并跟踪花括号嵌套
（lexer.rs:497-543），codegen 把这些行内联进生成的 JS（js_storyline.rs:60-74）：

```dsl
game_scene StartTown {
    @storylines {
        @run {
            game.heal();
        }
    }
}
```

零 Rust 运行器在编译项目时为每个场景选择执行方式。结构化对话、选项、标记和战斗结果
由原生 AST 解释器处理。只要场景内有原始 JavaScript 块 `@run`，整个场景的剧情线和
`@load` 块就都使用 Boa，即使该代码位于玩家没有选择的分支中。用到 JavaScript 对象、
未知宿主调用，或核心命令的参数类型需要 JavaScript 求值时，场景也使用 Boa。两种执行方式
共用运行器的命令处理、语言、玩家位置和存档标记。

`dotzuki-runner` 和 `dotzuki-runner-web` 默认开启 Cargo 特性 `script-boa`。
如果 WASM 项目的所有场景都能由原生解释器执行，可用 `--no-default-features`
构建 `dotzuki-runner-web`，省去 JavaScript 运行时。此时加载或重载需要 Boa 的项目，
错误信息会指出对应的场景文件。需要 JavaScript 的无窗口构建可使用
`--no-default-features --features script-boa`。

成功重载脚本后，下次激活场景时会使用新版本。等待对话确认或战斗结果的场景会沿用启动时
的程序继续执行。如果编译出错，运行器会保留上一次编译成功的场景。

## `@trigger` 绑定

`@trigger` 声明具名剧情线如何绑定到地图对象。它必须出现在 `@storyline` 块的语句之前
（parser/expr_scene.rs:609-627）。语法：`@trigger(key = value, ...)`；键值对之间的逗号可选
（parser/expr_scene.rs:755-758）。值是表达式。类型不对的键值会被忽略，未知键也会被忽略
（parser/expr_scene.rs:676-753）。

| Key | 接受的值 | 用途 |
|---|---|---|
| `map` | 字符串 | 路由地图 id（`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`） |
| `npc` | 数字或数字字符串 | `script_config.json` 中的 NPC 对象/text id（config_gen.rs:28-43） |
| `npc` | 非数字字符串 | `storyline_routes.json` 中的旧式 NPC key（`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`）；冲突检测按它分组（conflict.rs:38-44） |
| `sign` | 数字或数字字符串 | `script_config.json` 中的 sign 条目（config_gen.rs:45-47） |
| `coord` | `[x, y]` | 一个 coord 事件（config_gen.rs:49-72） |
| `coords` | `[[x, y], ...]` | 多个 coord 事件（config_gen.rs:49-72） |
| `name` | 字符串 | 命名 coord 事件（config_gen.rs:50-70） |
| `toggle` / `toggleId` | 字符串 | NPC `toggleId`（config_gen.rs:34-36） |
| `script` / `scriptId` | 字符串 | NPC `scriptId`（config_gen.rs:37-39） |
| `hidden` / `defaultHidden` | 布尔值 | NPC `defaultHidden`（config_gen.rs:40-42） |
| `no_talk` / `noTalk` | 布尔值 | 省略 NPC talk 处理器（config_gen.rs:31-33） |
| `on_enter` / `onEnter` | 布尔值 | `onEnter` 路由标志（`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`） |
| `after` | 字符串（剧情线名或标记名） | 路由上的 `after` 前置条件（`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`）；两条位于同一（`map`, `npc`）且没有 `after` 链的剧情线会产生冲突警告（`conflict.rs`:26-33）。`dotzuki-runner` 在具名剧情线执行完毕（持久化于 `GameSave::completed_storylines`）或同名剧情标记为真时解锁该路由，并在相同 `priority` 下优先匹配 `after` 链中更靠后的阶段 |
| `priority` | 数字 | 路由上的 `priority` 字段（`ast.rs`:176；`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`）。`dotzuki-runner` 按 `priority` 降序（默认为 `0`）派发 `on_enter`、`npc` 与 `coord`/`coords` 路由，优先级相同时按 `after` 链深度与编译顺序决胜 |

```dsl
game_scene ProfLab {
    @storyline("talkProf") {
        @trigger(
            map = "ProfLab",
            npc = 1,
            toggle = "PROFLAB_PROF",
            script = "PROFLAB_PROF_ID",
            hidden = true
        )
        @speaker("Prof") { "Welcome!" }
    }
    @storyline("readSign") {
        @trigger(map = "ProfLab", sign = 1)
        @speaker("") { "MONSTER LAB" }
    }
    @storyline("northExit") {
        @trigger(map = "ProfLab", coords = [[10, 1], [11, 1]], name = "northExit1")
        @speaker("") { "Wait!" }
    }
}
```

编译期冲突警告（`CONFLICT: ...`）经由 `compile_files`（`compiler/pipeline_resolve.rs`）输出。

## 编译产物

编译一个场景会产出：

- `<SceneName>.js`——模块作用域变量声明、每条剧情线各一个导出的 async 函数加 on-load
  函数，以及 sourcemap 页脚（`compiler/disk.rs`，`emit_scene_js`）。
- `storyline_routes.json`——由构建管线序列化的路由表
  （`compiler/codegen_emit.rs`，`generate_routing_table`）。
- `<SceneName>_ui.json`——场景含 `ui { }` 块时产出
  （`compiler/pipeline_resolve.rs`，`emit_compiled_scene_output`）。
- `script_config.json`——由 `gen_map_config` bin 依据 `@trigger` / `@load` 重新生成的
  地图绑定契约（gen_map_config.rs:14-67；config_gen.rs:102-137）。

精确的 JS 与 JSON 形态见 [codegen 约定](./codegen.md)。

## 与旧文档的差异

愿景文档 [`archive/full-dsl.md`](../../archive/full-dsl.md) 描述了解析器并不具备的
构造。本页只记录代码解析的内容。不属于 `.scene` 的：

- `@characters`、`@keyframes`、`@audio`、`@resources`、`map_layout` 与 `i18n { }` 块。
- Speaker 附加项 `@mood`、`@avatar`、`@pause`、`@play_sound`。
- `@each (item, index) in ...`——只存在 `@each item in ...`。
- 旧式双参数形式 `@speaker(name, mode)`——被拒绝（parser/ui_stmt.rs:1163-1179 的 parser 测试）。
- 指令风格的游戏命令，如 `@add_item`、`@give_item`、`@change_scene`、`@show_menu`、
  `@goto`、`@play_bgm`。未知的 `@name` token 会解析为名字里带 `@` 的裸命令
  （lexer.rs:487），而 game API 并没有注册这些名字；请写 `giveItem(...)` 或
  `@command("giveItem", ...)`。
- 对话文本中的 `"{binding}"` 模板插值——带引号的文本就是普通字符串。模板字符串只作为
  GUI 属性值存在，由渲染器解析；见 [GUI DSL 参考](./gui.md)。
- 按钮状态块 `@hover` / `@pressed` / `@disabled` 与响应式 `@media` / `@rtl` / `@ltr`
  块——任何地方都不会解析。

## 参见

- [GUI DSL 参考](./gui.md)
- [主题与样式参考](./theme-style.md)
- [DSL codegen 约定](./codegen.md)
- [i18n 指南](../../how-to/i18n.md)
- [快速入门](../../tutorials/quickstart.md)
- [文档索引](../../index.md)
