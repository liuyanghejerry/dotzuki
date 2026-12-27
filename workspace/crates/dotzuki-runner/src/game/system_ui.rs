//! Global `.theme` token skinning and built-in system `.gui` screen overrides.
//!
//! Zero-Rust projects can customize `dotzuki-runner`'s built-in UI at two
//! complementary layers:
//!
//! 1. **Global `.theme` skinning ([`UiTheme`])** — authoring a `.theme` file
//!    (or inline `@theme` block, optionally selecting `game.theme` in
//!    `.dotzuki-editor.json` when multiple `@theme` blocks exist) skins every
//!    built-in dialogue box, choice list, title menu, pause/party/bag panel,
//!    shop, and battle HUD without writing `.gui` layouts. When a project
//!    defines no `@theme`, [`UiTheme`] stays in classic mode
//!    (`is_custom == false`), preserving exact default colours and pixel parity.
//! 2. **Named system `.gui` screen overrides ([`SystemScreenSlot`])** —
//!    authoring a `.gui` layout for any of the 8 standard system screen slots
//!    (`Title`, `DialogBox`, `ChoiceBox`, `PauseMenu`, `PartyMenu`, `BagMenu`,
//!    `ShopMenu`, `BattleHud`) replaces that built-in widget's drawing while
//!    the runner continues to drive input, state transitions, audio cues, and
//!    save/battle logic.
//!
//! All themes and `.gui` layouts are pre-resolved and parsed once into
//! [`SystemUiCache`] when [`crate::project::LoadedProject`] loads (and refreshed
//! on hot-reload), so steady-state frame rendering performs zero JSON parsing.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine_dsl::compiler::CompileReport;
use dotzuki_renderer::layout_engine::deserialize::parse_layout;
use dotzuki_renderer::layout_engine::elements::text::parse_color;
use dotzuki_renderer::layout_engine::registry::ElementRegistry;
use dotzuki_renderer::layout_engine::renderer::{
    parse_bg_color, render_layout_no_clear as render_screen_no_clear,
};
use dotzuki_renderer::layout_engine::theme_tokens::{
    expand_theme_tokens, merge_theme_defaults, parse_compiled_theme_json, pick_token,
    synthesize_layout_theme, TokenMap,
};
use dotzuki_renderer::layout_engine::types::{
    DataContext, ElementParams, FontRegistry, LayoutElement, RenderContext, ScreenLayout,
    Theme as LayoutTheme, TilesetRegistry,
};
use dotzuki_ui::FrameBufferPainter;
use serde_json::Value;

use super::{Mode, RunnerGame};
use crate::manifest::Manifest;

/// Standard built-in runner screens that a zero-Rust project may override by
/// supplying a matching `.gui` screen layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum SystemScreenSlot {
    /// Boot title screen overlay (`Title` / `title.gui`).
    Title = 0,
    /// Bottom narration / dialogue / note box (`DialogBox` / `dialog_box.gui`).
    DialogBox = 1,
    /// Branching choice prompt & option list (`ChoiceBox` / `choice_box.gui`).
    ChoiceBox = 2,
    /// Overworld Start root menu & save-slot picker (`PauseMenu` / `pause_menu.gui`).
    PauseMenu = 3,
    /// Overworld Party inspection, target picker & equipment (`PartyMenu` / `party_menu.gui`).
    PartyMenu = 4,
    /// Overworld Bag inventory list (`BagMenu` / `bag_menu.gui`).
    BagMenu = 5,
    /// Buy / Sell shop screen (`ShopMenu` / `shop_menu.gui`).
    ShopMenu = 6,
    /// Turn-based battle status panels, prompt & command list (`BattleHud` / `battle_hud.gui`).
    BattleHud = 7,
}

impl SystemScreenSlot {
    pub const COUNT: usize = 8;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Title,
        Self::DialogBox,
        Self::ChoiceBox,
        Self::PauseMenu,
        Self::PartyMenu,
        Self::BagMenu,
        Self::ShopMenu,
        Self::BattleHud,
    ];

    /// Canonical PascalCase and snake_case screen/file-stem aliases for this slot.
    pub const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Title => &["Title", "title"],
            Self::DialogBox => &["DialogBox", "dialog_box"],
            Self::ChoiceBox => &["ChoiceBox", "choice_box"],
            Self::PauseMenu => &["PauseMenu", "pause_menu"],
            Self::PartyMenu => &["PartyMenu", "party_menu"],
            Self::BagMenu => &["BagMenu", "bag_menu"],
            Self::ShopMenu => &["ShopMenu", "shop_menu"],
            Self::BattleHud => &["BattleHud", "battle_hud"],
        }
    }
}

/// Resolved palette tokens driving both built-in runner widgets and `.gui`
/// [`LayoutTheme`] defaults.
#[derive(Debug, Clone)]
pub struct UiTheme {
    /// `false` when no `@theme` is active (exact classic palette).
    pub is_custom: bool,
    /// Active `@theme` name, when loaded from a compiled theme block.
    pub name: Option<String>,
    /// Raw `@theme` key-value string tokens (for `@theme.<key>` expansion).
    pub tokens: TokenMap,
    /// Interior fill of 8×8 tile text/list boxes (`FrameBufferPainter::with_box_bg`).
    pub box_bg: Rgba,
    /// 8-piece border colour of tile text/list boxes.
    pub box_border: Rgba,
    /// Body text colour inside tile text/list boxes.
    pub box_ink: Rgba,
    /// Selection cursor (`▶`) and advance arrow (`▼`) colour inside tile boxes.
    pub box_cursor: Rgba,
    /// Interior fill of pixel info panels (title menu, party detail, battle HUD).
    pub panel_bg: Rgba,
    /// 1-px outer border of pixel info panels.
    pub panel_border: Rgba,
    /// Primary text colour on pixel info panels and HUD headers.
    pub panel_ink: Rgba,
    /// Secondary / detail text colour on pixel info panels.
    pub panel_muted: Rgba,
    /// Highlighted / cursor / selected row colour on pixel info panels.
    pub panel_accent: Rgba,
    /// Renderer [`LayoutTheme`] synthesized from this `@theme` for `.gui` screens.
    pub layout_theme: Option<LayoutTheme>,
}

impl Default for UiTheme {
    fn default() -> Self {
        Self::classic()
    }
}

impl UiTheme {
    /// Classic unthemed palette matching all legacy runner widget constants.
    pub fn classic() -> Self {
        Self {
            is_custom: false,
            name: None,
            tokens: TokenMap::default(),
            box_bg: Rgba::INK_WHITE,
            box_border: Rgba::INK_BLACK,
            box_ink: Rgba::INK_BLACK,
            box_cursor: Rgba::INK_BLACK,
            panel_bg: Rgba::rgb(0x28, 0x28, 0x38),
            panel_border: Rgba::rgb(0xC8, 0xC8, 0xD0),
            panel_ink: Rgba::rgb(0xF0, 0xF0, 0xF0),
            panel_muted: Rgba::rgb(0xB8, 0xC2, 0xCC),
            panel_accent: Rgba::rgb(0xFF, 0xE6, 0x80),
            layout_theme: None,
        }
    }

    /// Build a custom [`UiTheme`] from a compiled `@theme <name> { ... }` token map.
    pub fn from_tokens(name: String, tokens: TokenMap) -> Self {
        let bg_str = pick_token(&tokens, &["panel_bg", "surface", "background", "bg_color"]);
        let border_str = pick_token(
            &tokens,
            &["panel_border", "border", "primary", "ink", "text"],
        );
        let ink_str = pick_token(&tokens, &["ink", "text"]);
        let muted_str = pick_token(&tokens, &["text_muted", "muted"]);
        let accent_str = pick_token(&tokens, &["cursor_color", "cursor", "accent", "primary"]);

        let box_bg = bg_str.map(parse_bg_color).unwrap_or(Rgba::INK_WHITE);
        let box_border = border_str.map(parse_color).unwrap_or(Rgba::INK_BLACK);
        let box_ink = ink_str.map(parse_color).unwrap_or(Rgba::INK_BLACK);
        let box_cursor = accent_str
            .or(ink_str)
            .map(parse_color)
            .unwrap_or(Rgba::INK_BLACK);

        let panel_bg = bg_str
            .map(parse_bg_color)
            .unwrap_or(Rgba::rgb(0x28, 0x28, 0x38));
        let panel_border = border_str
            .map(parse_color)
            .unwrap_or(Rgba::rgb(0xC8, 0xC8, 0xD0));
        let panel_ink = ink_str
            .map(parse_color)
            .unwrap_or(Rgba::rgb(0xF0, 0xF0, 0xF0));
        let panel_muted = muted_str.map(parse_color).unwrap_or_else(|| {
            if ink_str.is_some() || bg_str.is_some() {
                mix_rgba(panel_ink, panel_bg, 96)
            } else {
                Rgba::rgb(0xB8, 0xC2, 0xCC)
            }
        });
        let panel_accent = accent_str
            .map(parse_color)
            .unwrap_or(Rgba::rgb(0xFF, 0xE6, 0x80));

        let lt = synthesize_layout_theme(&tokens);

        Self {
            is_custom: true,
            name: Some(name),
            tokens,
            box_bg,
            box_border,
            box_ink,
            box_cursor,
            panel_bg,
            panel_border,
            panel_ink,
            panel_muted,
            panel_accent,
            layout_theme: Some(lt),
        }
    }
}

fn mix_rgba(a: Rgba, b: Rgba, weight_b: u16) -> Rgba {
    let wb = weight_b.min(255);
    let wa = 255 - wb;
    Rgba::new(
        ((u16::from(a.r) * wa + u16::from(b.r) * wb) / 255) as u8,
        ((u16::from(a.g) * wa + u16::from(b.g) * wb) / 255) as u8,
        ((u16::from(a.b) * wa + u16::from(b.b) * wb) / 255) as u8,
        a.a,
    )
}

/// Pre-parsed, theme-resolved `.gui` layout stored in [`SystemUiCache`].
#[derive(Debug, Clone)]
pub struct CachedGuiLayout {
    pub name: String,
    pub source_stem: String,
    pub resolved_json: String,
    pub layout: ScreenLayout,
    pub box_bg: Rgba,
    /// True when the layout explicitly binds `{note}`, so `Title` does not
    /// paint a duplicate built-in note textbox over the custom layout.
    pub binds_note: bool,
}

impl CachedGuiLayout {
    /// True if any parsed `List` or `FlexList` element in this layout is
    /// visible under `ctx` (evaluating `visible` conditions dynamically).
    pub fn has_visible_list(&self, ctx: &DataContext) -> bool {
        elements_have_visible_list(&self.layout.elements, ctx)
    }
}

fn elements_have_visible_list(elements: &[LayoutElement], ctx: &DataContext) -> bool {
    for el in elements {
        if !el.visible.eval(ctx) {
            continue;
        }
        match &el.params {
            ElementParams::List(_) | ElementParams::FlexList(_) => return true,
            ElementParams::Border(b) if elements_have_visible_list(&b.children, ctx) => {
                return true
            }
            ElementParams::Group(g) if elements_have_visible_list(&g.children, ctx) => return true,
            _ => {}
        }
    }
    false
}

/// Project-level cache of compiled `@theme` palettes, pre-parsed `.gui` layouts,
/// and resolved [`SystemScreenSlot`] overrides.
#[derive(Debug, Clone)]
pub struct SystemUiCache {
    active_theme: UiTheme,
    themes: HashMap<String, UiTheme>,
    layouts: Vec<CachedGuiLayout>,
    by_name: HashMap<String, usize>,
    by_lower_name: HashMap<String, usize>,
    by_lower_stem: HashMap<String, usize>,
    system_slots: [Option<usize>; SystemScreenSlot::COUNT],
    revision: u64,
}

impl Default for SystemUiCache {
    fn default() -> Self {
        Self {
            active_theme: UiTheme::classic(),
            themes: HashMap::new(),
            layouts: Vec::new(),
            by_name: HashMap::new(),
            by_lower_name: HashMap::new(),
            by_lower_stem: HashMap::new(),
            system_slots: [None; SystemScreenSlot::COUNT],
            revision: 0,
        }
    }
}

impl SystemUiCache {
    /// Build the UI theme and layout cache from a project's manifest and
    /// compiled DSL report.
    pub fn build(manifest: &Manifest, report: &CompileReport) -> Self {
        Self::build_with_revision(manifest, report, 1)
    }

    pub(crate) fn build_with_revision(
        manifest: &Manifest,
        report: &CompileReport,
        revision: u64,
    ) -> Self {
        let mut ordered_names: Vec<String> = Vec::new();
        let mut themes: HashMap<String, UiTheme> = HashMap::new();

        for (_, json, _) in &report.themes {
            for (t_name, t_tokens) in parse_compiled_theme_json(json) {
                if !themes.contains_key(&t_name) {
                    ordered_names.push(t_name.clone());
                }
                themes.insert(t_name.clone(), UiTheme::from_tokens(t_name, t_tokens));
            }
        }

        let active_theme = select_active_theme(manifest, &ordered_names, &themes);
        let ui_activity_theme = extract_activity_theme(manifest, "ui");
        let title_activity_theme = extract_activity_theme(manifest, "title-screen");
        let title_activity_stem = manifest
            .activities
            .iter()
            .find(|a| a.kind == "title-screen")
            .and_then(|a| a.config.get("layoutFile"))
            .and_then(|v| v.as_str())
            .and_then(|f| Path::new(f).file_stem())
            .map(|s| s.to_string_lossy().to_ascii_lowercase());

        let mut layouts = Vec::with_capacity(report.ui_layouts.len());
        let mut by_name = HashMap::new();
        let mut by_lower_name = HashMap::new();
        let mut by_lower_stem = HashMap::new();

        for (name, raw_json, source_path) in &report.ui_layouts {
            let source_stem = Path::new(source_path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();

            let (resolved_json, screen_theme, has_explicit_theme_obj) =
                resolve_layout_json(raw_json, &active_theme, &themes);

            let Ok(mut layout) = parse_layout(&resolved_json) else {
                continue;
            };
            let is_title = name.eq_ignore_ascii_case("title")
                || source_stem.eq_ignore_ascii_case("title")
                || title_activity_stem
                    .as_deref()
                    .is_some_and(|st| source_stem.eq_ignore_ascii_case(st));
            let act_theme = if is_title {
                title_activity_theme.as_ref().or(ui_activity_theme.as_ref())
            } else {
                ui_activity_theme.as_ref()
            };
            apply_theme_to_screen_layout(
                &mut layout,
                screen_theme,
                act_theme,
                has_explicit_theme_obj,
            );
            let box_bg = layout.theme.panel_bg_color().unwrap_or(screen_theme.box_bg);
            let binds_note = resolved_json.contains("{note}");

            let idx = layouts.len();
            layouts.push(CachedGuiLayout {
                name: name.clone(),
                source_stem: source_stem.clone(),
                resolved_json,
                layout,
                box_bg,
                binds_note,
            });
            by_name.insert(name.clone(), idx);
            by_lower_name.insert(name.to_ascii_lowercase(), idx);
            if !source_stem.is_empty() {
                by_lower_stem.insert(source_stem.to_ascii_lowercase(), idx);
            }
        }

        let mut system_slots = [None; SystemScreenSlot::COUNT];
        for slot in SystemScreenSlot::ALL {
            let mut matched = None;
            for &alias in slot.aliases() {
                if let Some(&idx) = by_name
                    .get(alias)
                    .or_else(|| by_lower_name.get(&alias.to_ascii_lowercase()))
                    .or_else(|| by_lower_stem.get(&alias.to_ascii_lowercase()))
                {
                    if !layouts[idx].layout.elements.is_empty() {
                        matched = Some(idx);
                        break;
                    }
                }
            }
            if matched.is_none() && slot == SystemScreenSlot::Title {
                if let Some(stem) = title_activity_stem.as_deref() {
                    if let Some(&idx) = by_lower_stem.get(stem).or_else(|| by_lower_name.get(stem))
                    {
                        if !layouts[idx].layout.elements.is_empty() {
                            matched = Some(idx);
                        }
                    }
                }
            }
            system_slots[slot as usize] = matched;
        }

        Self {
            active_theme,
            themes,
            layouts,
            by_name,
            by_lower_name,
            by_lower_stem,
            system_slots,
            revision,
        }
    }

    #[inline]
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Active global [`UiTheme`] for the project.
    #[inline]
    pub fn active_theme(&self) -> &UiTheme {
        &self.active_theme
    }

    /// All compiled `@theme` names in this project.
    pub fn theme_names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.themes.keys().map(String::as_str).collect();
        out.sort_unstable();
        out
    }

    /// Look up a named `@theme` compiled in this project (exact or case-insensitive).
    pub fn theme_by_name(&self, name: &str) -> Option<&UiTheme> {
        lookup_theme(&self.themes, name)
    }

    /// Look up a pre-parsed `.gui` layout by screen name or file stem.
    pub fn layout(&self, name: &str) -> Option<&CachedGuiLayout> {
        let lower = name.to_ascii_lowercase();
        let idx = self
            .by_name
            .get(name)
            .or_else(|| self.by_lower_name.get(&lower))
            .or_else(|| self.by_lower_stem.get(&lower))
            .copied()?;
        self.layouts.get(idx)
    }

    /// Look up the active `.gui` override for a built-in [`SystemScreenSlot`].
    #[inline]
    pub fn system_screen(&self, slot: SystemScreenSlot) -> Option<&CachedGuiLayout> {
        let idx = self.system_slots[slot as usize]?;
        self.layouts.get(idx)
    }

    /// Resolve `@theme.<token>` references and apply [`UiTheme`] defaults to an
    /// ad-hoc inline layout JSON string (e.g. `showScene(name, inlineJson)`).
    pub fn parse_inline_layout(&self, raw_json: &str) -> Option<(String, ScreenLayout, Rgba)> {
        let (resolved_json, screen_theme, has_explicit_theme_obj) =
            resolve_layout_json(raw_json, &self.active_theme, &self.themes);
        let mut layout = parse_layout(&resolved_json).ok()?;
        apply_theme_to_screen_layout(&mut layout, screen_theme, None, has_explicit_theme_obj);
        let box_bg = layout.theme.panel_bg_color().unwrap_or(screen_theme.box_bg);
        Some((resolved_json, layout, box_bg))
    }
}

fn lookup_theme<'a>(themes: &'a HashMap<String, UiTheme>, target: &str) -> Option<&'a UiTheme> {
    if let Some(t) = themes.get(target) {
        return Some(t);
    }
    themes
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v)
}

fn select_active_theme(
    manifest: &Manifest,
    ordered_names: &[String],
    themes: &HashMap<String, UiTheme>,
) -> UiTheme {
    if themes.is_empty() {
        return UiTheme::classic();
    }
    if let Some(requested) = manifest
        .game
        .as_ref()
        .and_then(|g| g.theme.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(found) = lookup_theme(themes, requested) {
            return found.clone();
        }
        log::warn!(
            "manifest game.theme '{requested}' did not match any compiled @theme; falling back"
        );
    }
    for preferred in ["default", "main"] {
        if let Some(found) = lookup_theme(themes, preferred) {
            return found.clone();
        }
    }
    ordered_names
        .first()
        .and_then(|n| themes.get(n))
        .cloned()
        .unwrap_or_else(UiTheme::classic)
}

fn extract_activity_theme(manifest: &Manifest, kind: &str) -> Option<LayoutTheme> {
    let theme_val = manifest
        .activities
        .iter()
        .find(|a| a.kind == kind)
        .and_then(|a| a.config.get("theme"))?;
    serde_json::from_value::<LayoutTheme>(theme_val.clone()).ok()
}

fn resolve_layout_json<'a>(
    raw_json: &str,
    active_theme: &'a UiTheme,
    themes: &'a HashMap<String, UiTheme>,
) -> (String, &'a UiTheme, bool) {
    let Ok(mut doc) = serde_json::from_str::<Value>(raw_json) else {
        return (raw_json.to_string(), active_theme, false);
    };
    let screen_theme = doc
        .get("palette_name")
        .and_then(Value::as_str)
        .and_then(|name| lookup_theme(themes, name))
        .unwrap_or(active_theme);
    let has_explicit_theme_obj = doc.get("theme").is_some_and(Value::is_object);
    if !screen_theme.tokens.is_empty() {
        expand_theme_tokens(&mut doc, &screen_theme.tokens);
    }
    let resolved = serde_json::to_string(&doc).unwrap_or_else(|_| raw_json.to_string());
    (resolved, screen_theme, has_explicit_theme_obj)
}

fn apply_theme_to_screen_layout(
    layout: &mut ScreenLayout,
    screen_theme: &UiTheme,
    activity_theme: Option<&LayoutTheme>,
    has_explicit_theme_obj: bool,
) {
    if let Some(lt) = &screen_theme.layout_theme {
        merge_theme_defaults(&mut layout.theme, lt, has_explicit_theme_obj);
        if let Some(act) = activity_theme {
            if pick_token(&screen_theme.tokens, &["text_mode"]).is_none() {
                layout.theme.text_mode = act.text_mode;
            }
            merge_theme_defaults(&mut layout.theme, act, true);
        }
    } else if let Some(act) = activity_theme {
        merge_theme_defaults(&mut layout.theme, act, has_explicit_theme_obj);
    }
}

fn static_ui_registries() -> &'static (FontRegistry, TilesetRegistry, ElementRegistry) {
    static REGS: OnceLock<(FontRegistry, TilesetRegistry, ElementRegistry)> = OnceLock::new();
    REGS.get_or_init(|| {
        (
            FontRegistry::default(),
            TilesetRegistry::default(),
            ElementRegistry::new(),
        )
    })
}

impl RunnerGame {
    /// Render a pre-cached [`CachedGuiLayout`] as an overlay (no full-screen clear)
    /// against `ctx` using the project's image registry and themed box background.
    pub(crate) fn render_cached_gui(
        &self,
        fb: &mut FrameBuffer,
        cached: &CachedGuiLayout,
        ctx: &DataContext,
    ) -> bool {
        let (fonts, tilesets, registry) = static_ui_registries();
        let images = self.ui_image_registry();
        let render_ctx =
            RenderContext::new(&cached.layout.screen, &cached.layout.theme, fonts, tilesets)
                .with_images(images);
        let mut painter = FrameBufferPainter::new(fb).with_box_bg(cached.box_bg);
        match render_screen_no_clear(&cached.layout, ctx, &render_ctx, registry, &mut painter) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("render system UI '{}': {e:?}", cached.name);
                false
            }
        }
    }

    /// Active [`SystemScreenSlot`] override for the current [`Mode`], if any.
    pub(crate) fn active_system_gui_slot(&self) -> Option<SystemScreenSlot> {
        if self.touch_ui || self.panel.is_some() {
            return None;
        }
        let slot = match &self.mode {
            Mode::Text(_) | Mode::Whiteout(_) => SystemScreenSlot::DialogBox,
            Mode::Choice(_) => SystemScreenSlot::ChoiceBox,
            Mode::Battle(_) => SystemScreenSlot::BattleHud,
            Mode::Shop(_) => SystemScreenSlot::ShopMenu,
            Mode::Menu(s) => match &s.view {
                super::menu::MenuView::Root
                | super::menu::MenuView::SaveSlots { .. }
                | super::menu::MenuView::ConfirmOverwriteSave { .. } => SystemScreenSlot::PauseMenu,
                super::menu::MenuView::Bag => SystemScreenSlot::BagMenu,
                super::menu::MenuView::Party
                | super::menu::MenuView::BagTarget { .. }
                | super::menu::MenuView::Equip { .. } => SystemScreenSlot::PartyMenu,
                super::menu::MenuView::Note { .. } => SystemScreenSlot::DialogBox,
            },
            _ => return None,
        };
        self.project.system_ui().system_screen(slot).map(|_| slot)
    }
}
