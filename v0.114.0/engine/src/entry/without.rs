//! Leave-one-out roots (#1139 v2): the same fight with one relic or one deck
//! card left out of the entry facts.
//!
//! # Where the item is left out
//!
//! Between the two halves [`crate::entry`] describes: after the entry facts
//! are read from the save and before the run-RNG opening runs. The opening is
//! then the engine's own `start_combat` over the smaller inventory or deck, so
//! everything the item would have done at combat start (a relic's
//! before-combat hook, its draw-pile effects, the RNG those consume, the card's
//! place in the shuffle) is recomputed rather than undone. Editing a
//! post-opening canonical root instead would mean reversing effects that have
//! already run, which this module never attempts.
//!
//! # What "without it" means
//!
//! The item's effect **inside this fight**. Anything it did before the fight
//! is already in the save and stays: a relic's pickup bonus to max HP, a card
//! it added to the deck, an upgrade it granted. The one pre-fight effect the
//! entry itself computes, an event-started combat's entering HP
//! (`entry::event_combat`), is checked: when leaving the item out would change
//! it, the root refuses ([`EntryRefusal::OmissionReachesEventEntry`]) instead
//! of answering a different question.
//!
//! # Which copy
//!
//! A relic is left out by id; a duplicated relic loses its last inventory
//! copy, and its saved counter goes only when no copy remains. A card is named
//! by id, upgrade level and enchantment, and the **last** matching row of the
//! deck goes: the deck is in acquisition order, so that is the most recently
//! taken copy. Which copy matters, because the shuffle permutes deck
//! positions. Matching copies whose saved properties differ are refused
//! ([`EntryRefusal::OmittedCardAmbiguous`]): the name does not say which one
//! the reader meant.

use crate::entry::deck::DeckEntry;
use crate::entry::refusal::EntryRefusal;
use crate::entry::relics::RelicEntry;

/// One item to leave out of a fight's entry facts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Omission {
    /// A relic, by full model id (`RELIC.VAJRA`).
    Relic(String),
    /// A deck card, by full model id, upgrade level and enchantment.
    Card {
        id: String,
        upgrade_level: i64,
        enchantment: Option<String>,
    },
}

impl Omission {
    /// The item as a refusal names it.
    pub fn label(&self) -> String {
        match self {
            Self::Relic(id) => id.clone(),
            Self::Card {
                id,
                upgrade_level,
                enchantment,
            } => {
                let mut label = id.clone();
                if *upgrade_level > 0 {
                    label.push_str(&format!("+{upgrade_level}"));
                }
                if let Some(enchantment) = enchantment {
                    label.push_str(&format!(" ({enchantment})"));
                }
                label
            }
        }
    }

    /// Leave the item out of the deck or the relic inventory.
    pub fn apply(
        &self,
        deck: &mut Vec<DeckEntry>,
        relics: &mut RelicEntry,
    ) -> Result<(), EntryRefusal> {
        match self {
            Self::Relic(id) => {
                let Some(position) = relics.relics_entering.iter().rposition(|held| held == id)
                else {
                    return Err(EntryRefusal::OmittedRelicNotHeld { relic: id.clone() });
                };
                relics.relics_entering.remove(position);
                if !relics.relics_entering.iter().any(|held| held == id) {
                    relics.relic_counters.remove(id);
                    match id.as_str() {
                        "RELIC.VENERABLE_TEA_SET" => relics.tea_set_charged = None,
                        "RELIC.FAKE_VENERABLE_TEA_SET" => relics.fake_tea_set_charged = None,
                        "RELIC.FUR_COAT" => relics.fur_coat_active = None,
                        _ => {}
                    }
                }
                Ok(())
            }
            Self::Card {
                id,
                upgrade_level,
                enchantment,
            } => {
                let matches = |card: &DeckEntry| {
                    card.id == *id
                        && card.upgrade_level == *upgrade_level
                        && card.enchantment == *enchantment
                };
                let copies: Vec<&DeckEntry> = deck.iter().filter(|card| matches(card)).collect();
                let Some(last) = copies.last() else {
                    return Err(EntryRefusal::OmittedCardNotInDeck { card: self.label() });
                };
                if copies.iter().any(|card| {
                    card.props != last.props || card.enchant_amount != last.enchant_amount
                }) {
                    return Err(EntryRefusal::OmittedCardAmbiguous { card: self.label() });
                }
                let position = deck
                    .iter()
                    .rposition(matches)
                    .expect("a matching copy was found above");
                deck.remove(position);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value};

    fn card(id: &str, upgrade_level: i64) -> DeckEntry {
        DeckEntry {
            id: id.to_string(),
            upgrade_level,
            props: None,
            enchantment: None,
            enchant_amount: None,
        }
    }

    fn strike(upgrade_level: i64) -> Omission {
        Omission::Card {
            id: "CARD.STRIKE_IRONCLAD".to_string(),
            upgrade_level,
            enchantment: None,
        }
    }

    #[test]
    fn a_card_loses_its_last_matching_copy() {
        let mut deck = vec![
            card("CARD.STRIKE_IRONCLAD", 0),
            card("CARD.BASH", 0),
            card("CARD.STRIKE_IRONCLAD", 1),
            card("CARD.STRIKE_IRONCLAD", 0),
            card("CARD.DEFEND_IRONCLAD", 0),
        ];
        strike(0)
            .apply(&mut deck, &mut RelicEntry::default())
            .unwrap();
        let ids: Vec<(&str, i64)> = deck
            .iter()
            .map(|card| (card.id.as_str(), card.upgrade_level))
            .collect();
        assert_eq!(
            ids,
            [
                ("CARD.STRIKE_IRONCLAD", 0),
                ("CARD.BASH", 0),
                ("CARD.STRIKE_IRONCLAD", 1),
                ("CARD.DEFEND_IRONCLAD", 0),
            ]
        );
    }

    #[test]
    fn a_card_matches_on_upgrade_and_enchantment() {
        let mut deck = vec![card("CARD.STRIKE_IRONCLAD", 0)];
        let refused = strike(1).apply(&mut deck, &mut RelicEntry::default());
        assert_eq!(refused.unwrap_err().class(), "omitted_card_not_in_deck");
        let enchanted = Omission::Card {
            id: "CARD.STRIKE_IRONCLAD".to_string(),
            upgrade_level: 0,
            enchantment: Some("ENCHANTMENT.SHARP".to_string()),
        };
        let refused = enchanted.apply(&mut deck, &mut RelicEntry::default());
        assert_eq!(refused.unwrap_err().class(), "omitted_card_not_in_deck");
        assert_eq!(deck.len(), 1);
    }

    #[test]
    fn copies_with_different_saved_properties_are_ambiguous() {
        let mut props = Map::new();
        props.insert("CurrentBlock".to_string(), Value::from(7));
        let mut grown = card("CARD.STRIKE_IRONCLAD", 0);
        grown.props = Some(props);
        let mut deck = vec![card("CARD.STRIKE_IRONCLAD", 0), grown];
        let refused = strike(0).apply(&mut deck, &mut RelicEntry::default());
        assert_eq!(refused.unwrap_err().class(), "omitted_card_ambiguous");
        assert_eq!(deck.len(), 2);
    }

    #[test]
    fn a_relic_goes_with_its_counter_only_when_no_copy_remains() {
        let mut relics = RelicEntry {
            relics_entering: vec![
                "RELIC.PEN_NIB".to_string(),
                "RELIC.VAJRA".to_string(),
                "RELIC.PEN_NIB".to_string(),
            ],
            ..RelicEntry::default()
        };
        relics
            .relic_counters
            .insert("RELIC.PEN_NIB".to_string(), Value::from(4));
        let pen_nib = Omission::Relic("RELIC.PEN_NIB".to_string());
        pen_nib.apply(&mut Vec::new(), &mut relics).unwrap();
        assert_eq!(relics.relics_entering, ["RELIC.PEN_NIB", "RELIC.VAJRA"]);
        assert!(relics.relic_counters.contains_key("RELIC.PEN_NIB"));
        pen_nib.apply(&mut Vec::new(), &mut relics).unwrap();
        assert_eq!(relics.relics_entering, ["RELIC.VAJRA"]);
        assert!(relics.relic_counters.is_empty());
        let refused = pen_nib.apply(&mut Vec::new(), &mut relics);
        assert_eq!(refused.unwrap_err().class(), "omitted_relic_not_held");
    }

    #[test]
    fn a_left_out_tea_set_takes_its_charge_flag_with_it() {
        let mut relics = RelicEntry {
            relics_entering: vec!["RELIC.VENERABLE_TEA_SET".to_string()],
            tea_set_charged: Some(true),
            ..RelicEntry::default()
        };
        Omission::Relic("RELIC.VENERABLE_TEA_SET".to_string())
            .apply(&mut Vec::new(), &mut relics)
            .unwrap();
        assert!(relics.relics_entering.is_empty());
        assert_eq!(relics.tea_set_charged, None);
    }

    #[test]
    fn labels_name_upgrade_and_enchantment() {
        let card = Omission::Card {
            id: "CARD.BASH".to_string(),
            upgrade_level: 1,
            enchantment: Some("ENCHANTMENT.SHARP".to_string()),
        };
        assert_eq!(card.label(), "CARD.BASH+1 (ENCHANTMENT.SHARP)");
        assert_eq!(strike(0).label(), "CARD.STRIKE_IRONCLAD");
    }
}
