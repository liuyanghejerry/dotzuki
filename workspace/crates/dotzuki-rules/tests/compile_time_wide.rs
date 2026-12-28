#![cfg(feature = "compile-time")]

use dotzuki_rules::{rules_ron, DamageValue, Op, Ruleset};

#[test]
fn rules_ron_macro_supports_cost_pay_set_hp_and_set_damage_in_both_widths() {
    let rs: Ruleset = rules_ron!("tests/wide_rules.ron");
    let runtime = Ruleset::from_ron(include_str!("wide_rules.ron")).expect("runtime parse");
    assert_eq!(rs.type_chart.len(), 1);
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
    // Omitted `of:` in SetDamage must default to Source in both macro and runtime.
    assert_eq!(eff.hooks[1].ops[1], runtime.effects[0].hooks[1].ops[1]);
    assert!(matches!(
        eff.hooks[1].ops[1],
        Op::SetDamage {
            value: DamageValue::UserLevel,
            of: dotzuki_rules::Selector::Source,
        }
    ));
    assert!(matches!(eff.hooks[2].ops[0], Op::SetHp { value: 0, .. }));
    assert_eq!(eff.hooks[2].ops, runtime.effects[0].hooks[2].ops);
    assert_eq!(eff.hooks[3].ops, runtime.effects[0].hooks[3].ops);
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
