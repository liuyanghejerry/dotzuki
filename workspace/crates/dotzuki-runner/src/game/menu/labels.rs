// ── bilingual labels ──────────────────────────────────────────────────────────

/// The small en/zh label table for the menu/shop/whiteout UI.
#[derive(Debug, Clone, Copy)]
struct Labels {
    party: &'static str,
    bag: &'static str,
    save: &'static str,
    load: &'static str,
    close: &'static str,
    saved: &'static str,
    save_failed: &'static str,
    empty_slot: &'static str,
    incompatible_save: &'static str,
    incompatible_slot: &'static str,
    overwrite_prompt: &'static str,
    save_slot_prompt: &'static str,
    load_slot_prompt: &'static str,
    no_effect: &'static str,
    empty: &'static str,
    no_party: &'static str,
    use_on_whom: &'static str,
    skills: &'static str,
    money: &'static str,
    buy: &'static str,
    sell: &'static str,
    exit: &'static str,
    buy_prompt: &'static str,
    sell_prompt: &'static str,
    bought: &'static str,
    sold: &'static str,
    no_money: &'static str,
    nothing_for_sale: &'static str,
    nothing_to_sell: &'static str,
}

const LABELS_EN: Labels = Labels {
    party: "Party",
    bag: "Bag",
    save: "Save",
    load: "Load",
    close: "Close",
    saved: "Game saved.",
    save_failed: "Save failed.",
    empty_slot: "That slot is empty.",
    incompatible_save: "(incompatible save)",
    incompatible_slot: "That save is incompatible.",
    overwrite_prompt: "Overwrite incompatible save?",
    save_slot_prompt: "Save slot (L/R: Load)",
    load_slot_prompt: "Load slot (L/R: Save)",
    no_effect: "It won't have any effect.",
    empty: "(empty)",
    no_party: "No party members.",
    use_on_whom: "Use on whom?",
    skills: "Skills",
    money: "Money",
    buy: "Buy",
    sell: "Sell",
    exit: "Exit",
    buy_prompt: "What would you like?",
    sell_prompt: "What will you sell?",
    bought: "Bought",
    sold: "Sold",
    no_money: "Not enough money…",
    nothing_for_sale: "Nothing for sale.",
    nothing_to_sell: "Nothing to sell.",
};

const LABELS_ZH: Labels = Labels {
    party: "队伍",
    bag: "背包",
    save: "存档",
    load: "读档",
    close: "关闭",
    saved: "已保存。",
    save_failed: "保存失败。",
    empty_slot: "该槽位为空。",
    incompatible_save: "（不兼容存档）",
    incompatible_slot: "该存档不兼容。",
    overwrite_prompt: "覆盖不兼容存档？",
    save_slot_prompt: "选择存档位（左右切换读档）",
    load_slot_prompt: "选择读档位（左右切换存档）",
    no_effect: "没有任何效果。",
    empty: "（空）",
    no_party: "还没有伙伴。",
    use_on_whom: "给谁使用？",
    skills: "技能",
    money: "金钱",
    buy: "购买",
    sell: "出售",
    exit: "离开",
    buy_prompt: "要点什么？",
    sell_prompt: "要卖什么？",
    bought: "买到了",
    sold: "卖出了",
    no_money: "金钱不足……",
    nothing_for_sale: "没有商品。",
    nothing_to_sell: "没有可出售的物品。",
};

fn labels(lang: &str) -> Labels {
    if lang == "zh" {
        LABELS_ZH
    } else {
        LABELS_EN
    }
}

/// "<name> recovered <n> HP!" (interpolated, so it can't sit in `Labels`).
fn recovered_line(lang: &str, name: &str, n: u32) -> String {
    if lang == "zh" {
        format!("{name} 恢复了 {n} 点 HP！")
    } else {
        format!("{name} recovered {n} HP!")
    }
}

/// "<name> recovered <n> MP!"
fn recovered_mp_line(lang: &str, name: &str, n: u32) -> String {
    if lang == "zh" {
        format!("{name} 恢复了 {n} 点 MP！")
    } else {
        format!("{name} recovered {n} MP!")
    }
}

/// "<name> was revived!"
fn revived_line(lang: &str, name: &str, hp: u32) -> String {
    if lang == "zh" {
        format!("{name} 复苏了（{hp} HP）！")
    } else {
        format!("{name} was revived ({hp} HP)!")
    }
}

/// "<name> was cured of <status>!"
fn cured_line(lang: &str, name: &str, status: &str) -> String {
    if lang == "zh" {
        format!("{name} 的 {status} 状态解除了！")
    } else {
        format!("{name} was cured of {status}!")
    }
}

/// "Bought a <name>!" shop note.
fn bought_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{}{name}！", labels(lang).bought)
    } else {
        format!("{} a {name}!", labels(lang).bought)
    }
}

/// "Sold a <name>!" shop note.
fn sold_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{}{name}！", labels(lang).sold)
    } else {
        format!("{} a {name}!", labels(lang).sold)
    }
}

/// "<name> collapsed…" whiteout line.
fn collapsed_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{name} 倒下了……")
    } else {
        format!("{name} collapsed…")
    }
}

