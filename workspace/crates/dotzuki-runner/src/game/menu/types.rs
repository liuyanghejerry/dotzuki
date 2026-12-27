// ── mode payloads ─────────────────────────────────────────────────────────────

/// Whether the save-slot picker is saving or loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveSlotMode {
    Save,
    Load,
}

/// Which Start-menu view is showing.
pub enum MenuView {
    /// The root entries: Party / Bag / Save / Close.
    Root,
    /// The read-only party detail list.
    Party,
    /// The inventory list.
    Bag,
    /// Picking the party member a bag item is used on.
    BagTarget { item: String },
    /// Picking one of the 3 save slots (Left/Right toggles Save/Load).
    SaveSlots { mode: SaveSlotMode },
    /// Explicit confirmation before overwriting an incompatible save file from
    /// [`MenuView::SaveSlots`] (cursor defaults to `0` = `Cancel`).
    ConfirmOverwriteSave { slot: usize },
    /// Viewing and unequipping one party member's equipment slots.
    Equip { member_idx: usize },
    /// A one-line message ("Game saved.", "It won't have any effect.", …);
    /// any button dismisses back to `back`.
    Note { text: String, back: NoteBack },
}

/// Where a dismissed [`MenuView::Note`] returns to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteBack {
    Root,
    Bag,
    SaveSlots(SaveSlotMode),
}

/// Cached formatted rows and per-member line ranges for [`MenuView::Party`]
/// so idle frames never rebuild records or allocate strings.
#[derive(Debug, Clone)]
pub struct PartyDetailLayout {
    pub width: u32,
    pub lines: Vec<String>,
    /// `(start_line_idx, end_line_idx_exclusive)` for each active party member.
    pub member_spans: Vec<(usize, usize)>,
}

/// Live Start-menu state.
pub struct MenuState {
    pub view: MenuView,
    pub cursor: usize,
    pub scroll: usize,
    pub party_member: usize,
    pub party_cache: Option<PartyDetailLayout>,
    pub save_slots_cache: Option<Vec<crate::save::SaveSlotMeta>>,
}

impl MenuState {
    pub fn new() -> Self {
        Self {
            view: MenuView::Root,
            cursor: 0,
            scroll: 0,
            party_member: 0,
            party_cache: None,
            save_slots_cache: None,
        }
    }
}

/// One shop shelf entry (resolved from the item records at open time).
#[derive(Debug, Clone)]
pub struct ShopItem {
    /// Item record id.
    pub id: String,
    /// Display name (record `name`, else the id).
    pub name: String,
    /// Record `price` (default 0).
    pub price: u32,
}

/// Which shop view is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShopView {
    /// The root entries: Buy / Sell / Exit.
    Root,
    /// The shelf (buy).
    Buy,
    /// The player's sellable inventory.
    Sell,
}

/// Live shop state: the suspended scene engine plus the shelf.
pub struct ShopState {
    pub engine: SceneVm,
    pub items: Vec<ShopItem>,
    pub cursor: usize,
    /// Transient message line ("Bought a Potion!" / "Not enough money…").
    pub note: Option<String>,
    /// The current view (root / buy / sell).
    pub view: ShopView,
}

impl ShopState {
    pub fn new(engine: SceneVm, items: Vec<ShopItem>) -> Self {
        Self {
            engine,
            items,
            cursor: 0,
            note: None,
            view: ShopView::Root,
        }
    }
}

/// The game-over whiteout phase machine: blackout first, then the message.
pub struct WhiteoutState {
    /// Blackout frames left before the message shows.
    pub blackout: u32,
    /// The message pages (A advances; draining them lands the whiteout).
    pub pages: VecDeque<String>,
}

