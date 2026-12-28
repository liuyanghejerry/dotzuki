#![cfg(feature = "compile-time")]

use dotzuki_rules::{rules_ron, DamageValue, Op, Ruleset};

#[test]
fn rules_ron_macro_supports_cost_pay_set_hp_and_set_damage_in_both_widths() {
    let rs: Ruleset = rules_ron!("tests/wide_rules.ron");
    assert_eq!(rs.effects.len(), 1);
    let eff = &rs.effects[0];
    assert_eq!(eff.cost[0].amount, 12);
    assert!(matches!(
        eff.hooks[0].ops[0],
        Op::PayResource { amount: 12, .. }
    ));
    assert!(matches!(
        eff.hooks[1].ops[0],
        Op::SetDamage {
            value: DamageValue::Const(1234),
            ..
        }
    ));
    assert!(matches!(eff.hooks[2].ops[0], Op::SetHp { value: 0, .. }));
}

#[cfg(feature = "battle-u32")]
#[test]
fn rules_ron_macro_supports_u32_values_when_battle_u32_enabled() {
    let rs: Ruleset = rules_ron!("tests/wide_rules_u32.ron");
    let eff = &rs.effects[0];
    assert_eq!(eff.cost[0].amount, 70_000);
    assert!(matches!(
        eff.hooks[0].ops[0],
        Op::PayResource { amount: 70_000, .. }
    ));
    assert!(matches!(
        eff.hooks[1].ops[0],
        Op::SetDamage {
            value: DamageValue::Const(100_000),
            ..
        }
    ));
    assert!(matches!(
        eff.hooks[2].ops[0],
        Op::SetHp { value: 70_000, .. }
    ));
}
