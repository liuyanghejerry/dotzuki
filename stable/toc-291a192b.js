// Populate the sidebar
//
// This is a script, and not included directly in the page, to control the total size of the book.
// The TOC contains an entry for each page, so if each page includes a copy of the TOC,
// the total size of the page becomes O(n**2).
class MDBookSidebarScrollbox extends HTMLElement {
    constructor() {
        super();
    }
    connectedCallback() {
        this.innerHTML = '<ol class="chapter"><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="index.html"><strong aria-hidden="true">1.</strong> Introduction</a></span></li><li class="chapter-item expanded "><li class="part-title">Tutorials</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/quickstart.html"><strong aria-hidden="true">2.</strong> Quickstart</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/your-first-game.html"><strong aria-hidden="true">3.</strong> Your First Game</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/editor-first-game.html"><strong aria-hidden="true">4.</strong> Your First Game in the Editor</a></span></li><li class="chapter-item expanded "><li class="part-title">How-To Guides</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/maps.html"><strong aria-hidden="true">5.</strong> Authoring Maps</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/map-components.html"><strong aria-hidden="true">6.</strong> Linked Buildings and Auto-tiles</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/native-map-art.html"><strong aria-hidden="true">7.</strong> Native Map Scenery</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/scenes.html"><strong aria-hidden="true">8.</strong> Authoring Scenes</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/ui.html"><strong aria-hidden="true">9.</strong> Authoring UI Layouts</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/battles.html"><strong aria-hidden="true">10.</strong> Authoring Battles</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/themes.html"><strong aria-hidden="true">11.</strong> Themes &amp; Styles</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/audio.html"><strong aria-hidden="true">12.</strong> Audio</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/assets.html"><strong aria-hidden="true">13.</strong> Assets</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/i18n.html"><strong aria-hidden="true">14.</strong> Bilingual Text (i18n)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/publishing.html"><strong aria-hidden="true">15.</strong> Publishing &amp; Upgrading</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-android.html"><strong aria-hidden="true">16.</strong> Exporting to Android</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-harmonyos.html"><strong aria-hidden="true">17.</strong> Exporting to HarmonyOS</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-ios.html"><strong aria-hidden="true">18.</strong> Exporting to iOS</a></span></li><li class="chapter-item expanded "><li class="part-title">Reference</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/project-manifest.html"><strong aria-hidden="true">19.</strong> Project Manifest</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><span><strong aria-hidden="true">20.</strong> Data Tables</span></span><ol class="section"><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/combatants.html"><strong aria-hidden="true">20.1.</strong> Combatants</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/encounters.html"><strong aria-hidden="true">20.2.</strong> Encounters</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/skills.html"><strong aria-hidden="true">20.3.</strong> Skills</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/items.html"><strong aria-hidden="true">20.4.</strong> Items</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/levels.html"><strong aria-hidden="true">20.5.</strong> Levels</a></span></li></ol><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/battle-rules.html"><strong aria-hidden="true">21.</strong> Battle Rules (rules.ron)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><span><strong aria-hidden="true">22.</strong> DSL Reference</span></span><ol class="section"><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/scene.html"><strong aria-hidden="true">22.1.</strong> Scene DSL (.scene)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/gui.html"><strong aria-hidden="true">22.2.</strong> GUI DSL (.gui)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/theme-style.html"><strong aria-hidden="true">22.3.</strong> Theme &amp; Style DSL</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/codegen.html"><strong aria-hidden="true">22.4.</strong> Codegen Mapping</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/runtime-loading.html"><strong aria-hidden="true">22.5.</strong> Runtime Loading &amp; Hot Reload</a></span></li></ol><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/audio-commands.html"><strong aria-hidden="true">23.</strong> Audio Commands</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/audio-runtime.html"><strong aria-hidden="true">24.</strong> Audio Runtime</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/shops.html"><strong aria-hidden="true">25.</strong> Shops</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/overworld-presentation.html"><strong aria-hidden="true">26.</strong> Overworld Presentation</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/link-play.html"><strong aria-hidden="true">27.</strong> Link Play</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/debug-server.html"><strong aria-hidden="true">28.</strong> Debug Server</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/resource-manager.html"><strong aria-hidden="true">29.</strong> Resource Manager</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/game-shell.html"><strong aria-hidden="true">30.</strong> Game Shell</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/cli.html"><strong aria-hidden="true">31.</strong> CLI Reference</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/glossary.html"><strong aria-hidden="true">32.</strong> Glossary</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/rustdoc.html"><strong aria-hidden="true">33.</strong> Rust API (docs.rs)</a></span></li><li class="chapter-item expanded "><li class="part-title">Explanation</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/architecture.html"><strong aria-hidden="true">34.</strong> Architecture Overview</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/mobile-architecture.html"><strong aria-hidden="true">35.</strong> Mobile Architecture</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/effect-stack.html"><strong aria-hidden="true">36.</strong> The Effect-Stack Battle Engine</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/game-data.html"><strong aria-hidden="true">37.</strong> The GameData Trait</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/save-compatibility.html"><strong aria-hidden="true">38.</strong> Save Compatibility</a></span></li><li class="chapter-item expanded "><li class="part-title">Release Notes</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/changelog.html"><strong aria-hidden="true">39.</strong> Changelog</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.1.0.html"><strong aria-hidden="true">40.</strong> Migrating to v0.1.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.5.4.html"><strong aria-hidden="true">41.</strong> Migrating to v0.5.4</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.7.0.html"><strong aria-hidden="true">42.</strong> Migrating to v0.7.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.7.1.html"><strong aria-hidden="true">43.</strong> Migrating to v0.7.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.0.html"><strong aria-hidden="true">44.</strong> Migrating to v0.8.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.1.html"><strong aria-hidden="true">45.</strong> Migrating to v0.8.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.2.html"><strong aria-hidden="true">46.</strong> Migrating to v0.8.2</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.10.0.html"><strong aria-hidden="true">47.</strong> Migrating to v0.10.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.10.1.html"><strong aria-hidden="true">48.</strong> Migrating to v0.10.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.11.0.html"><strong aria-hidden="true">49.</strong> Migrating to v0.11.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.12.0.html"><strong aria-hidden="true">50.</strong> Migrating to v0.12.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.13.0.html"><strong aria-hidden="true">51.</strong> Migrating to v0.13.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.14.0.html"><strong aria-hidden="true">52.</strong> Migrating to v0.14.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.15.0.html"><strong aria-hidden="true">53.</strong> Migrating to v0.15.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.16.0.html"><strong aria-hidden="true">54.</strong> Migrating to v0.16.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.9.1.html"><strong aria-hidden="true">55.</strong> Migrating to v0.9.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.9.0.html"><strong aria-hidden="true">56.</strong> Migrating to v0.9.0</a></span></li><li class="chapter-item expanded "><li class="part-title">Archive</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="archive/developer-guide-legacy.html"><strong aria-hidden="true">57.</strong> Legacy Developer Guide</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="archive/full-dsl.html"><strong aria-hidden="true">58.</strong> Full DSL (Historical)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="archive/dsl-unified-design.html"><strong aria-hidden="true">59.</strong> Unified DSL Design (Historical)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="archive/game-ui-dsl.html"><strong aria-hidden="true">60.</strong> Game UI DSL (Historical)</a></span></li><li class="chapter-item expanded "><li class="part-title">Appendix</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="doc-standard.html"><strong aria-hidden="true">61.</strong> Documentation Standard</a></span></li><li class="chapter-item expanded "><li class="part-title">中文（zh-CN）</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="index.zh-CN.html"><strong aria-hidden="true">62.</strong> 简介</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/quickstart.zh-CN.html"><strong aria-hidden="true">63.</strong> 快速上手</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/your-first-game.zh-CN.html"><strong aria-hidden="true">64.</strong> 你的第一个游戏</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tutorials/editor-first-game.zh-CN.html"><strong aria-hidden="true">65.</strong> 在编辑器中制作你的第一个游戏</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/maps.zh-CN.html"><strong aria-hidden="true">66.</strong> 制作地图</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/map-components.zh-CN.html"><strong aria-hidden="true">67.</strong> 编辑关联建筑与自动地形</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/native-map-art.zh-CN.html"><strong aria-hidden="true">68.</strong> 编排高密度地图布景</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/scenes.zh-CN.html"><strong aria-hidden="true">69.</strong> 编写场景</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/ui.zh-CN.html"><strong aria-hidden="true">70.</strong> 编写 UI 布局</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/battles.zh-CN.html"><strong aria-hidden="true">71.</strong> 在效果栈上编写战斗</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/themes.zh-CN.html"><strong aria-hidden="true">72.</strong> 主题与样式指南</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/audio.zh-CN.html"><strong aria-hidden="true">73.</strong> 音频制作指南</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/assets.zh-CN.html"><strong aria-hidden="true">74.</strong> 素材</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/i18n.zh-CN.html"><strong aria-hidden="true">75.</strong> i18n 指南</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/publishing.zh-CN.html"><strong aria-hidden="true">76.</strong> 发布与升级指南</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-android.zh-CN.html"><strong aria-hidden="true">77.</strong> 导出 Android 游戏</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-harmonyos.zh-CN.html"><strong aria-hidden="true">78.</strong> 导出鸿蒙游戏</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="how-to/export-ios.zh-CN.html"><strong aria-hidden="true">79.</strong> 导出 iOS 游戏</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/project-manifest.zh-CN.html"><strong aria-hidden="true">80.</strong> 项目清单</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/battle-rules.zh-CN.html"><strong aria-hidden="true">81.</strong> 战斗规则</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/audio-commands.zh-CN.html"><strong aria-hidden="true">82.</strong> 音频命令</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/audio-runtime.zh-CN.html"><strong aria-hidden="true">83.</strong> 音频运行时参考</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/shops.zh-CN.html"><strong aria-hidden="true">84.</strong> 商店</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/overworld-presentation.zh-CN.html"><strong aria-hidden="true">85.</strong> 大地图表现动画</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/link-play.zh-CN.html"><strong aria-hidden="true">86.</strong> 联机（Link Play）</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/debug-server.zh-CN.html"><strong aria-hidden="true">87.</strong> 调试服务器</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/resource-manager.zh-CN.html"><strong aria-hidden="true">88.</strong> 资源管理器参考</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/game-shell.zh-CN.html"><strong aria-hidden="true">89.</strong> 游戏外壳参考</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/cli.zh-CN.html"><strong aria-hidden="true">90.</strong> CLI 参考</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/rustdoc.zh-CN.html"><strong aria-hidden="true">91.</strong> Rust API</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/scene.zh-CN.html"><strong aria-hidden="true">92.</strong> Scene DSL</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/gui.zh-CN.html"><strong aria-hidden="true">93.</strong> GUI DSL</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/theme-style.zh-CN.html"><strong aria-hidden="true">94.</strong> Theme &amp; Style DSL</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/codegen.zh-CN.html"><strong aria-hidden="true">95.</strong> Codegen 约定</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/dsl/runtime-loading.zh-CN.html"><strong aria-hidden="true">96.</strong> DSL 运行时加载参考</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/architecture.zh-CN.html"><strong aria-hidden="true">97.</strong> 架构总览</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/mobile-architecture.zh-CN.html"><strong aria-hidden="true">98.</strong> 移动端架构</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/effect-stack.zh-CN.html"><strong aria-hidden="true">99.</strong> 效果栈战斗引擎</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/game-data.zh-CN.html"><strong aria-hidden="true">100.</strong> GameData Trait</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="explanation/save-compatibility.zh-CN.html"><strong aria-hidden="true">101.</strong> 存档兼容</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/combatants.zh-CN.html"><strong aria-hidden="true">102.</strong> Combatant 记录</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/encounters.zh-CN.html"><strong aria-hidden="true">103.</strong> Encounter 记录</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/skills.zh-CN.html"><strong aria-hidden="true">104.</strong> 技能记录</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/items.zh-CN.html"><strong aria-hidden="true">105.</strong> 道具记录</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="reference/data-tables/levels.zh-CN.html"><strong aria-hidden="true">106.</strong> 等级成长</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/changelog.zh-CN.html"><strong aria-hidden="true">107.</strong> 变更日志</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.1.0.zh-CN.html"><strong aria-hidden="true">108.</strong> 迁移至 v0.1.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.5.4.zh-CN.html"><strong aria-hidden="true">109.</strong> 迁移至 v0.5.4</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.7.0.zh-CN.html"><strong aria-hidden="true">110.</strong> 迁移至 v0.7.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.7.1.zh-CN.html"><strong aria-hidden="true">111.</strong> 迁移至 v0.7.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.0.zh-CN.html"><strong aria-hidden="true">112.</strong> 迁移至 v0.8.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.1.zh-CN.html"><strong aria-hidden="true">113.</strong> 迁移至 v0.8.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.8.2.zh-CN.html"><strong aria-hidden="true">114.</strong> 迁移至 v0.8.2</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.10.0.zh-CN.html"><strong aria-hidden="true">115.</strong> 迁移至 v0.10.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.10.1.zh-CN.html"><strong aria-hidden="true">116.</strong> 迁移至 v0.10.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.11.0.zh-CN.html"><strong aria-hidden="true">117.</strong> 迁移至 v0.11.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.12.0.zh-CN.html"><strong aria-hidden="true">118.</strong> 迁移至 v0.12.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.13.0.zh-CN.html"><strong aria-hidden="true">119.</strong> 迁移至 v0.13.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.14.0.zh-CN.html"><strong aria-hidden="true">120.</strong> 迁移至 v0.14.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.15.0.zh-CN.html"><strong aria-hidden="true">121.</strong> 迁移至 v0.15.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.16.0.zh-CN.html"><strong aria-hidden="true">122.</strong> 迁移至 v0.16.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.9.1.zh-CN.html"><strong aria-hidden="true">123.</strong> 迁移至 v0.9.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="release-notes/migration/v0.9.0.zh-CN.html"><strong aria-hidden="true">124.</strong> 迁移至 v0.9.0</a></span></li></ol>';
        // Set the current, active page, and reveal it if it's hidden
        let current_page = document.location.href.toString().split('#')[0].split('?')[0];
        if (current_page.endsWith('/')) {
            current_page += 'index.html';
        }
        const links = Array.prototype.slice.call(this.querySelectorAll('a'));
        const l = links.length;
        for (let i = 0; i < l; ++i) {
            const link = links[i];
            const href = link.getAttribute('href');
            if (href && !href.startsWith('#') && !/^(?:[a-z+]+:)?\/\//.test(href)) {
                link.href = path_to_root + href;
            }
            // The 'index' page is supposed to alias the first chapter in the book.
            // Check both with and without the '.html' suffix to be robust against pretty URLs
            if (link.href.replace(/\.html$/, '') === current_page.replace(/\.html$/, '')
                || i === 0
                && path_to_root === ''
                && current_page.endsWith('/index.html')) {
                link.classList.add('active');
                let parent = link.parentElement;
                while (parent) {
                    if (parent.tagName === 'LI' && parent.classList.contains('chapter-item')) {
                        parent.classList.add('expanded');
                    }
                    parent = parent.parentElement;
                }
            }
        }
        // Track and set sidebar scroll position
        this.addEventListener('click', e => {
            if (e.target.tagName === 'A') {
                const clientRect = e.target.getBoundingClientRect();
                const sidebarRect = this.getBoundingClientRect();
                sessionStorage.setItem('sidebar-scroll-offset', clientRect.top - sidebarRect.top);
            }
        }, { passive: true });
        const sidebarScrollOffset = sessionStorage.getItem('sidebar-scroll-offset');
        sessionStorage.removeItem('sidebar-scroll-offset');
        if (sidebarScrollOffset !== null) {
            // preserve sidebar scroll position when navigating via links within sidebar
            const activeSection = this.querySelector('.active');
            if (activeSection) {
                const clientRect = activeSection.getBoundingClientRect();
                const sidebarRect = this.getBoundingClientRect();
                const currentOffset = clientRect.top - sidebarRect.top;
                this.scrollTop += currentOffset - parseFloat(sidebarScrollOffset);
            }
        } else {
            // scroll sidebar to current active section when navigating via
            // 'next/previous chapter' buttons
            const activeSection = document.querySelector('#mdbook-sidebar .active');
            if (activeSection) {
                activeSection.scrollIntoView({ block: 'center' });
            }
        }
        // Toggle buttons
        const sidebarAnchorToggles = document.querySelectorAll('.chapter-fold-toggle');
        function toggleSection(ev) {
            ev.currentTarget.parentElement.parentElement.classList.toggle('expanded');
        }
        Array.from(sidebarAnchorToggles).forEach(el => {
            el.addEventListener('click', toggleSection);
        });
    }
}
window.customElements.define('mdbook-sidebar-scrollbox', MDBookSidebarScrollbox);


// ---------------------------------------------------------------------------
// Support for dynamically adding headers to the sidebar.

(function() {
    // This is used to detect which direction the page has scrolled since the
    // last scroll event.
    let lastKnownScrollPosition = 0;
    // This is the threshold in px from the top of the screen where it will
    // consider a header the "current" header when scrolling down.
    const defaultDownThreshold = 150;
    // Same as defaultDownThreshold, except when scrolling up.
    const defaultUpThreshold = 300;
    // The threshold is a virtual horizontal line on the screen where it
    // considers the "current" header to be above the line. The threshold is
    // modified dynamically to handle headers that are near the bottom of the
    // screen, and to slightly offset the behavior when scrolling up vs down.
    let threshold = defaultDownThreshold;
    // This is used to disable updates while scrolling. This is needed when
    // clicking the header in the sidebar, which triggers a scroll event. It
    // is somewhat finicky to detect when the scroll has finished, so this
    // uses a relatively dumb system of disabling scroll updates for a short
    // time after the click.
    let disableScroll = false;
    // Array of header elements on the page.
    let headers;
    // Array of li elements that are initially collapsed headers in the sidebar.
    // I'm not sure why eslint seems to have a false positive here.
    // eslint-disable-next-line prefer-const
    let headerToggles = [];
    // This is a debugging tool for the threshold which you can enable in the console.
    let thresholdDebug = false;

    // Updates the threshold based on the scroll position.
    function updateThreshold() {
        const scrollTop = window.pageYOffset || document.documentElement.scrollTop;
        const windowHeight = window.innerHeight;
        const documentHeight = document.documentElement.scrollHeight;

        // The number of pixels below the viewport, at most documentHeight.
        // This is used to push the threshold down to the bottom of the page
        // as the user scrolls towards the bottom.
        const pixelsBelow = Math.max(0, documentHeight - (scrollTop + windowHeight));
        // The number of pixels above the viewport, at least defaultDownThreshold.
        // Similar to pixelsBelow, this is used to push the threshold back towards
        // the top when reaching the top of the page.
        const pixelsAbove = Math.max(0, defaultDownThreshold - scrollTop);
        // How much the threshold should be offset once it gets close to the
        // bottom of the page.
        const bottomAdd = Math.max(0, windowHeight - pixelsBelow - defaultDownThreshold);
        let adjustedBottomAdd = bottomAdd;

        // Adjusts bottomAdd for a small document. The calculation above
        // assumes the document is at least twice the windowheight in size. If
        // it is less than that, then bottomAdd needs to be shrunk
        // proportional to the difference in size.
        if (documentHeight < windowHeight * 2) {
            const maxPixelsBelow = documentHeight - windowHeight;
            const t = 1 - pixelsBelow / Math.max(1, maxPixelsBelow);
            const clamp = Math.max(0, Math.min(1, t));
            adjustedBottomAdd *= clamp;
        }

        let scrollingDown = true;
        if (scrollTop < lastKnownScrollPosition) {
            scrollingDown = false;
        }

        if (scrollingDown) {
            // When scrolling down, move the threshold up towards the default
            // downwards threshold position. If near the bottom of the page,
            // adjustedBottomAdd will offset the threshold towards the bottom
            // of the page.
            const amountScrolledDown = scrollTop - lastKnownScrollPosition;
            const adjustedDefault = defaultDownThreshold + adjustedBottomAdd;
            threshold = Math.max(adjustedDefault, threshold - amountScrolledDown);
        } else {
            // When scrolling up, move the threshold down towards the default
            // upwards threshold position. If near the bottom of the page,
            // quickly transition the threshold back up where it normally
            // belongs.
            const amountScrolledUp = lastKnownScrollPosition - scrollTop;
            const adjustedDefault = defaultUpThreshold - pixelsAbove
                + Math.max(0, adjustedBottomAdd - defaultDownThreshold);
            threshold = Math.min(adjustedDefault, threshold + amountScrolledUp);
        }

        if (documentHeight <= windowHeight) {
            threshold = 0;
        }

        if (thresholdDebug) {
            const id = 'mdbook-threshold-debug-data';
            let data = document.getElementById(id);
            if (data === null) {
                data = document.createElement('div');
                data.id = id;
                data.style.cssText = `
                    position: fixed;
                    top: 50px;
                    right: 10px;
                    background-color: 0xeeeeee;
                    z-index: 9999;
                    pointer-events: none;
                `;
                document.body.appendChild(data);
            }
            data.innerHTML = `
                <table>
                  <tr><td>documentHeight</td><td>${documentHeight.toFixed(1)}</td></tr>
                  <tr><td>windowHeight</td><td>${windowHeight.toFixed(1)}</td></tr>
                  <tr><td>scrollTop</td><td>${scrollTop.toFixed(1)}</td></tr>
                  <tr><td>pixelsAbove</td><td>${pixelsAbove.toFixed(1)}</td></tr>
                  <tr><td>pixelsBelow</td><td>${pixelsBelow.toFixed(1)}</td></tr>
                  <tr><td>bottomAdd</td><td>${bottomAdd.toFixed(1)}</td></tr>
                  <tr><td>adjustedBottomAdd</td><td>${adjustedBottomAdd.toFixed(1)}</td></tr>
                  <tr><td>scrollingDown</td><td>${scrollingDown}</td></tr>
                  <tr><td>threshold</td><td>${threshold.toFixed(1)}</td></tr>
                </table>
            `;
            drawDebugLine();
        }

        lastKnownScrollPosition = scrollTop;
    }

    function drawDebugLine() {
        if (!document.body) {
            return;
        }
        const id = 'mdbook-threshold-debug-line';
        const existingLine = document.getElementById(id);
        if (existingLine) {
            existingLine.remove();
        }
        const line = document.createElement('div');
        line.id = id;
        line.style.cssText = `
            position: fixed;
            top: ${threshold}px;
            left: 0;
            width: 100vw;
            height: 2px;
            background-color: red;
            z-index: 9999;
            pointer-events: none;
        `;
        document.body.appendChild(line);
    }

    function mdbookEnableThresholdDebug() {
        thresholdDebug = true;
        updateThreshold();
        drawDebugLine();
    }

    window.mdbookEnableThresholdDebug = mdbookEnableThresholdDebug;

    // Updates which headers in the sidebar should be expanded. If the current
    // header is inside a collapsed group, then it, and all its parents should
    // be expanded.
    function updateHeaderExpanded(currentA) {
        // Add expanded to all header-item li ancestors.
        let current = currentA.parentElement;
        while (current) {
            if (current.tagName === 'LI' && current.classList.contains('header-item')) {
                current.classList.add('expanded');
            }
            current = current.parentElement;
        }
    }

    // Updates which header is marked as the "current" header in the sidebar.
    // This is done with a virtual Y threshold, where headers at or below
    // that line will be considered the current one.
    function updateCurrentHeader() {
        if (!headers || !headers.length) {
            return;
        }

        // Reset the classes, which will be rebuilt below.
        const els = document.getElementsByClassName('current-header');
        for (const el of els) {
            el.classList.remove('current-header');
        }
        for (const toggle of headerToggles) {
            toggle.classList.remove('expanded');
        }

        // Find the last header that is above the threshold.
        let lastHeader = null;
        for (const header of headers) {
            const rect = header.getBoundingClientRect();
            if (rect.top <= threshold) {
                lastHeader = header;
            } else {
                break;
            }
        }
        if (lastHeader === null) {
            lastHeader = headers[0];
            const rect = lastHeader.getBoundingClientRect();
            const windowHeight = window.innerHeight;
            if (rect.top >= windowHeight) {
                return;
            }
        }

        // Get the anchor in the summary.
        const href = '#' + lastHeader.id;
        const a = [...document.querySelectorAll('.header-in-summary')]
            .find(element => element.getAttribute('href') === href);
        if (!a) {
            return;
        }

        a.classList.add('current-header');

        updateHeaderExpanded(a);
    }

    // Updates which header is "current" based on the threshold line.
    function reloadCurrentHeader() {
        if (disableScroll) {
            return;
        }
        updateThreshold();
        updateCurrentHeader();
    }


    // When clicking on a header in the sidebar, this adjusts the threshold so
    // that it is located next to the header. This is so that header becomes
    // "current".
    function headerThresholdClick(event) {
        // See disableScroll description why this is done.
        disableScroll = true;
        setTimeout(() => {
            disableScroll = false;
        }, 100);
        // requestAnimationFrame is used to delay the update of the "current"
        // header until after the scroll is done, and the header is in the new
        // position.
        requestAnimationFrame(() => {
            requestAnimationFrame(() => {
                // Closest is needed because if it has child elements like <code>.
                const a = event.target.closest('a');
                const href = a.getAttribute('href');
                const targetId = href.substring(1);
                const targetElement = document.getElementById(targetId);
                if (targetElement) {
                    threshold = targetElement.getBoundingClientRect().bottom;
                    updateCurrentHeader();
                }
            });
        });
    }

    // Takes the nodes from the given head and copies them over to the
    // destination, along with some filtering.
    function filterHeader(source, dest) {
        const clone = source.cloneNode(true);
        clone.querySelectorAll('mark').forEach(mark => {
            mark.replaceWith(...mark.childNodes);
        });
        dest.append(...clone.childNodes);
    }

    // Scans page for headers and adds them to the sidebar.
    document.addEventListener('DOMContentLoaded', function() {
        const activeSection = document.querySelector('#mdbook-sidebar .active');
        if (activeSection === null) {
            return;
        }

        const main = document.getElementsByTagName('main')[0];
        headers = Array.from(main.querySelectorAll('h2, h3, h4, h5, h6'))
            .filter(h => h.id !== '' && h.children.length && h.children[0].tagName === 'A');

        if (headers.length === 0) {
            return;
        }

        // Build a tree of headers in the sidebar.

        const stack = [];

        const firstLevel = parseInt(headers[0].tagName.charAt(1));
        for (let i = 1; i < firstLevel; i++) {
            const ol = document.createElement('ol');
            ol.classList.add('section');
            if (stack.length > 0) {
                stack[stack.length - 1].ol.appendChild(ol);
            }
            stack.push({level: i + 1, ol: ol});
        }

        // The level where it will start folding deeply nested headers.
        const foldLevel = 3;

        for (let i = 0; i < headers.length; i++) {
            const header = headers[i];
            const level = parseInt(header.tagName.charAt(1));

            const currentLevel = stack[stack.length - 1].level;
            if (level > currentLevel) {
                // Begin nesting to this level.
                for (let nextLevel = currentLevel + 1; nextLevel <= level; nextLevel++) {
                    const ol = document.createElement('ol');
                    ol.classList.add('section');
                    const last = stack[stack.length - 1];
                    const lastChild = last.ol.lastChild;
                    // Handle the case where jumping more than one nesting
                    // level, which doesn't have a list item to place this new
                    // list inside of.
                    if (lastChild) {
                        lastChild.appendChild(ol);
                    } else {
                        last.ol.appendChild(ol);
                    }
                    stack.push({level: nextLevel, ol: ol});
                }
            } else if (level < currentLevel) {
                while (stack.length > 1 && stack[stack.length - 1].level > level) {
                    stack.pop();
                }
            }

            const li = document.createElement('li');
            li.classList.add('header-item');
            li.classList.add('expanded');
            if (level < foldLevel) {
                li.classList.add('expanded');
            }
            const span = document.createElement('span');
            span.classList.add('chapter-link-wrapper');
            const a = document.createElement('a');
            span.appendChild(a);
            a.href = '#' + header.id;
            a.classList.add('header-in-summary');
            filterHeader(header.children[0], a);
            a.addEventListener('click', headerThresholdClick);
            const nextHeader = headers[i + 1];
            if (nextHeader !== undefined) {
                const nextLevel = parseInt(nextHeader.tagName.charAt(1));
                if (nextLevel > level && level >= foldLevel) {
                    const toggle = document.createElement('a');
                    toggle.classList.add('chapter-fold-toggle');
                    toggle.classList.add('header-toggle');
                    toggle.addEventListener('click', () => {
                        li.classList.toggle('expanded');
                    });
                    const toggleDiv = document.createElement('div');
                    toggleDiv.textContent = '❱';
                    toggle.appendChild(toggleDiv);
                    span.appendChild(toggle);
                    headerToggles.push(li);
                }
            }
            li.appendChild(span);

            const currentParent = stack[stack.length - 1];
            currentParent.ol.appendChild(li);
        }

        const onThisPage = document.createElement('div');
        onThisPage.classList.add('on-this-page');
        onThisPage.append(stack[0].ol);
        const activeItemSpan = activeSection.parentElement;
        activeItemSpan.after(onThisPage);
    });

    document.addEventListener('DOMContentLoaded', reloadCurrentHeader);
    document.addEventListener('scroll', reloadCurrentHeader, { passive: true });
})();

