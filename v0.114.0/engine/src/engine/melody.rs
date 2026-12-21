//! The Fool's melodies: `MelodyCmd` (v0.113.0, #4181).
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`.
//!
//! A melody is one of three card tags, `Wah` 6, `Cho` 7 and `Ki` 8 (the
//! `CardTag` field constants). `MelodyCmd` keeps no state of its own; every
//! query reads `CombatManager.History`:
//!
//! * `MelodyCmd.PlayedThisTurn(player, tag)` (`0x14c4a8`) throws for any
//!   other tag (IL_0020-IL_006a), then asks whether any `CardPlaysFinished`
//!   entry (IL_006b-IL_0086) happened this turn, is a card carrying the tag,
//!   and was played by the player (`<>c__DisplayClass3_0::<PlayedThisTurn>b__0`
//!   `0x4489b4`, IL_000c-IL_0054). `PlayedWahThisTurn` (`0x14c48b`),
//!   `PlayedChoThisTurn` (`0x14c494`) and `PlayedKiThisTurn` (`0x14c49d`)
//!   pass 6, 7 and 8.
//! * `MelodyCmd.MelodiesThisTurn(player)` (`0x14c5d8`) counts how many of
//!   the three have been played this turn (IL_000c-IL_0033), 0..=3.
//! * `MelodyCmd.MelodyCardsPlayedThisTurn(player)` (`0x14c60c`) counts the
//!   finished plays this turn whose card carries a melody tag.
//!
//! v0.114.0 (the archived `sts2.dll`, commit `a7b9a9c0`): `PlayedThisTurn`
//! (`0x14de80`) reads `CardPlaysStarted` instead of `CardPlaysFinished`
//! ([`MelodySet::played_this_turn`]), and `MelodyCardsPlayedThisTurn`, which
//! had no caller, is removed (the `MelodyCmd` dump lists only
//! `PlayedWah/Cho/KiThisTurn`, `PlayedThisTurn`, `IsFirstPlayThisTurn`
//! `0x14df0c`, `MelodiesThisTurn` `0x14dfb0` and `PlayMelodyVfx`).
//! [`MelodySet::finished`] and [`MelodySet::melody_cards_finished`] keep
//! their wire slots but no game rule reads them any more.
//! * `MelodyCmd.IsFirstPlayThisTurn(cardPlay, tag)` (`0x14c534`) reads
//!   `CardPlaysStarted` (IL_006b-IL_0075) instead: the first started play
//!   this turn, by that play's player, whose card carries the tag
//!   (`<>c__DisplayClass4_0::<IsFirstPlayThisTurn>b__0` `0x448a14`), must be
//!   this play (IL_008b-IL_00a1). Song Path and Violent Chord read it.
//! * `MelodyCmd.PlayMelodyVfx` (`0x14c648`, body `<PlayMelodyVfx>d__7`
//!   `0x448b04`) only creates `NWahVfx` / `NChoVfx` / `NKiVfx` and waits
//!   when a combat room node exists: presentation, no game state.
//!
//! "This turn" is `CombatHistoryEntry.HappenedThisTurn` against the
//! player's combat state, the same window the engine's other
//! `*_this_turn` history counters reset on.
//!
//! [`MelodySet`] is the exact summary those queries need: which tags have a
//! finished play this turn, which have a started play this turn, and how
//! many melody cards finished. It is meant to ride on `HotHistory` (four
//! additive bytes; the two tag sets alone fit the struct's padding),
//! updated where `play.rs` records `CardPlayFinished` and the play start,
//! and cleared with the other this-turn counters in `turn.rs`; until then a
//! card or power that reads it stays refused.

/// A melody tag: `CardTag` Wah 6, Cho 7, Ki 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MelodyTag {
    Wah = 6,
    Cho = 7,
    Ki = 8,
}

impl MelodyTag {
    /// All three, in `MelodiesThisTurn`'s order (IL_0010, IL_001c, IL_0028).
    pub const ALL: [Self; 3] = [Self::Wah, Self::Cho, Self::Ki];

    /// The tag's name as the generated card rows carry it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wah => "Wah",
            Self::Cho => "Cho",
            Self::Ki => "Ki",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Wah => 0,
            Self::Cho => 1,
            Self::Ki => 2,
        }
    }

    pub(crate) const fn bit(self) -> u8 {
        match self {
            Self::Wah => 0b001,
            Self::Cho => 0b010,
            Self::Ki => 0b100,
        }
    }

    /// The melody tags among a card row's tags.
    pub fn bits_of(tags: &[&str]) -> u8 {
        Self::ALL
            .iter()
            .filter(|tag| tags.contains(&tag.name()))
            .fold(0, |bits, tag| bits | tag.bit())
    }
}

/// Capacity of [`MelodySet`]'s open-play stack: melody-tagged CardPlays that
/// have started and not yet finished, nested inside one another. A deeper
/// nest refuses by name rather than dropping an entry.
pub const MELODY_OPEN_PLAYS: usize = 6;

/// The this-turn melody history of one player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MelodySet {
    /// Tags with a `CardPlaysFinished` entry this turn (bits Wah, Cho, Ki).
    pub finished: u8,
    /// Tags with a `CardPlaysStarted` entry this turn (bits Wah, Cho, Ki).
    pub started: u8,
    /// `MelodyCardsPlayedThisTurn`: finished plays of melody-tagged cards.
    pub melody_cards_finished: u16,
    /// Per tag (Wah, Cho, Ki), the owner's `CardPlaysStarted` entries this
    /// turn whose card carries it: the `Count` Lost Lute and Motif compare
    /// with one (`LostLutePower/<AfterCardPlayed>d__6` `0x380328`
    /// IL_005c-IL_007d, `MotifPower/<AfterCardPlayed>d__6` `0x380e4c`
    /// IL_005c-IL_007d, predicates `<AfterCardPlayed>b__6_0..2`).
    pub started_counts: [u16; 3],
    /// For each melody-tagged CardPlay that has started and not finished,
    /// innermost last, the tags for which it was `IsFirstPlayThisTurn`
    /// (`0x14c534`: the first started play this turn carrying the tag). Plays
    /// nest, so the play that finishes is always the innermost open one.
    pub open: [u8; MELODY_OPEN_PLAYS],
    /// How many entries of [`Self::open`] are live.
    pub open_len: u8,
    /// Per tag, the card uid of the turn's first started play carrying it,
    /// recorded when that play finishes and cleared when a later play of the
    /// same card finishes. `IsFirstPlayThisTurn(cardPlay, tag)` is asked
    /// only from that play's own AfterCardPlayed walk, which runs after its
    /// `CardPlayFinished` and before any later play of the same physical
    /// card can start (the card is in Play throughout), so the uid names
    /// exactly the asking play (see [`Self::is_first_play_this_turn`]).
    pub first_uid: [Option<u32>; 3],
    /// `LullabyPower._proccdThisTurn` (v0.113.0 `get_ProccdThisTurn`
    /// `0xae623`). Its writers are Lullaby's `AfterApplied` (`0xae63c`) and
    /// `AfterCardPlayed` (`<AfterCardPlayed>d__12` `0x380514` IL_00a2-IL_00a4),
    /// both inside the owner's own card plays, and its only reader is that
    /// `AfterCardPlayed`. `BeforeSideTurnStart` (`0xae68b`) clears it at the
    /// owner's side start; clearing it with the rest of this set at the
    /// owner's own side end is the same observation, since no play of the
    /// owner's card happens between the two.
    pub lullaby_proccd: bool,
    /// `ConductorsBaton._triggeredThisTurn` (v0.113.0). Its only writer and
    /// reader is the relic's `AfterCardPlayed` (`<AfterCardPlayed>d__6`
    /// `0x3606ac` IL_004f-IL_0070), inside the owner's card plays, and
    /// `BeforeSideTurnStart` (`0x9a0c2`) clears it at the owner's side start;
    /// clearing it with this set at the owner's side end is the same
    /// observation, as for [`Self::lullaby_proccd`].
    pub conductors_baton_triggered: bool,
}

impl MelodySet {
    /// A play of a card with `tags` started. Returns, per tag the card
    /// carries, whether this play is `IsFirstPlayThisTurn` for it: no
    /// earlier started play this turn carried the tag.
    pub fn record_started(&mut self, tags: &[&str]) -> u8 {
        self.record_started_bits(MelodyTag::bits_of(tags))
            .unwrap_or_default()
    }

    /// `MelodyCmd.PlayedThisTurn`. v0.114.0 (`0x14de80`) reads
    /// `CombatHistory.get_CardPlaysStarted` and `Any<CardPlayStartedEntry>`
    /// (IL_006b-IL_0086) where v0.113.x read `CardPlaysFinished`; the
    /// predicate `<>c__DisplayClass3_0::<PlayedThisTurn>b__0` (`0x44cae0`) is
    /// the same three tests (HappenedThisTurn IL_000e-IL_0022, the card
    /// carries the tag, the play's player is the player). So a melody counts
    /// from the moment its play starts: inside its own OnPlay and for
    /// anything read while it is still in Play. Every reader
    /// (`MelodiesThisTurn` `0x14dfb0`, Coda's cost, Wah Blast, Cho Limbs, Ki
    /// Rest, Lullaby, Conductor's Baton, the melody-count values) inherits it.
    pub fn played_this_turn(self, tag: MelodyTag) -> bool {
        self.started & tag.bit() != 0
    }

    /// `MelodyCmd.MelodiesThisTurn` (`0x14c5d8`).
    pub fn melodies_this_turn(self) -> i32 {
        MelodyTag::ALL
            .iter()
            .filter(|tag| self.played_this_turn(**tag))
            .count() as i32
    }

    /// The owner's started plays this turn whose card carries `tag`.
    pub fn started_count(self, tag: MelodyTag) -> u16 {
        self.started_counts[tag.index()]
    }

    /// `MelodyCmd.IsFirstPlayThisTurn(cardPlay, tag)` (`0x14c534`) for the
    /// play of card `uid`, asked from that play's own AfterCardPlayed walk.
    pub fn is_first_play_this_turn(self, tag: MelodyTag, uid: u32) -> bool {
        self.first_uid[tag.index()] == Some(uid)
    }

    /// The turn boundary: every `HappenedThisTurn` window closes.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl MelodySet {
    /// The boundary wire form: `[]` for the empty turn, otherwise
    /// `[finished bits, started bits, melody cards finished, [Wah, Cho, Ki
    /// started counts], [open first bits, innermost last], [Wah, Cho, Ki
    /// first uid or null], lullaby proccd, Conductor's Baton triggered]`.
    pub fn to_wire(self) -> serde_json::Value {
        if self == Self::default() {
            return serde_json::Value::Array(Vec::new());
        }
        serde_json::json!([
            self.finished,
            self.started,
            self.melody_cards_finished,
            self.started_counts,
            self.open[..usize::from(self.open_len)],
            self.first_uid,
            self.lullaby_proccd,
            self.conductors_baton_triggered,
        ])
    }

    /// Parse [`Self::to_wire`]. A finished tag must also have started (a
    /// `CardPlaysFinished` entry always follows its `CardPlaysStarted`), the
    /// melody-card count is zero exactly when no tag finished, a tag has a
    /// started count exactly when it started, an open play's first bits are
    /// started tags, and a recorded first play's tag finished.
    pub fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        let rows = value.as_array().ok_or(
            "expected [] or [finished, started, cards, counts, open, first, lullaby, baton]",
        )?;
        if rows.is_empty() {
            return Ok(Self::default());
        }
        let [
            finished,
            started,
            cards,
            counts,
            open,
            first,
            lullaby,
            baton,
        ] = rows.as_slice()
        else {
            return Err(
                "expected exactly [finished, started, cards, counts, open, first, lullaby, baton]",
            );
        };
        let bits = |value: &serde_json::Value| {
            value
                .as_u64()
                .filter(|bits| *bits <= 0b111)
                .map(|bits| bits as u8)
                .ok_or("melody tag bits outside 0..=7")
        };
        let mut set = Self {
            finished: bits(finished)?,
            started: bits(started)?,
            melody_cards_finished: cards
                .as_u64()
                .and_then(|count| u16::try_from(count).ok())
                .ok_or("melody card count outside 0..=65535")?,
            lullaby_proccd: lullaby.as_bool().ok_or("lullaby proccd is not a bool")?,
            conductors_baton_triggered: baton
                .as_bool()
                .ok_or("Conductor's Baton triggered is not a bool")?,
            ..Self::default()
        };
        let Some([wah, cho, ki]) = counts.as_array().map(Vec::as_slice).and_then(|rows| {
            <&[serde_json::Value; 3]>::try_from(rows)
                .ok()
                .map(|[a, b, c]| [a, b, c])
        }) else {
            return Err("expected three melody started counts");
        };
        for (slot, count) in set.started_counts.iter_mut().zip([wah, cho, ki]) {
            *slot = count
                .as_u64()
                .and_then(|count| u16::try_from(count).ok())
                .ok_or("melody started count outside 0..=65535")?;
        }
        let open = open.as_array().ok_or("melody open plays are not a list")?;
        if open.len() > MELODY_OPEN_PLAYS {
            return Err("too many open melody plays");
        }
        for (slot, entry) in set.open.iter_mut().zip(open) {
            *slot = bits(entry)?;
        }
        set.open_len = open.len() as u8;
        let Some([wah, cho, ki]) = first.as_array().map(Vec::as_slice).and_then(|rows| {
            <&[serde_json::Value; 3]>::try_from(rows)
                .ok()
                .map(|[a, b, c]| [a, b, c])
        }) else {
            return Err("expected three melody first plays");
        };
        for (slot, uid) in set.first_uid.iter_mut().zip([wah, cho, ki]) {
            *slot = if uid.is_null() {
                None
            } else {
                Some(
                    uid.as_u64()
                        .and_then(|uid| u32::try_from(uid).ok())
                        .ok_or("melody first play uid outside u32")?,
                )
            };
        }
        if set.finished & !set.started != 0 {
            return Err("a finished melody tag never started");
        }
        if (set.finished == 0) != (set.melody_cards_finished == 0) {
            return Err("melody card count disagrees with the finished tags");
        }
        for tag in MelodyTag::ALL {
            if (set.started & tag.bit() != 0) != (set.started_count(tag) > 0) {
                return Err("melody started count disagrees with the started tags");
            }
            if set.first_uid[tag.index()].is_some() && set.finished & tag.bit() == 0 {
                return Err("a first melody play is recorded for an unfinished tag");
            }
        }
        if set.open[..usize::from(set.open_len)]
            .iter()
            .any(|first| first & !set.started != 0)
        {
            return Err("an open melody play is first for a tag that never started");
        }
        Ok(set)
    }

    /// [`Self::record_started`] over precomputed tag bits: count the start
    /// per tag and open the play. `None` when the open stack is full.
    pub fn record_started_bits(&mut self, bits: u8) -> Option<u8> {
        if bits == 0 {
            return Some(0);
        }
        let len = usize::from(self.open_len);
        if len >= MELODY_OPEN_PLAYS {
            return None;
        }
        let mut counts = self.started_counts;
        for tag in MelodyTag::ALL {
            if bits & tag.bit() != 0 {
                counts[tag.index()] = counts[tag.index()].checked_add(1)?;
            }
        }
        let first = bits & !self.started;
        self.started_counts = counts;
        self.started |= bits;
        self.open[len] = first;
        self.open_len += 1;
        Some(first)
    }

    /// The finish of the play of card `uid` whose card carries `bits`:
    /// close the innermost open play and keep the first-play uids exact.
    /// `None` when no play is open or the innermost one carries other tags.
    pub fn record_finished_bits(&mut self, bits: u8, uid: u32) -> Option<()> {
        if bits == 0 {
            return Some(());
        }
        let len = usize::from(self.open_len.checked_sub(1)?);
        let first = self.open[len];
        if first & !bits != 0 {
            return None;
        }
        self.open[len] = 0;
        self.open_len -= 1;
        for tag in MelodyTag::ALL {
            if bits & tag.bit() == 0 {
                continue;
            }
            let slot = &mut self.first_uid[tag.index()];
            if first & tag.bit() != 0 {
                *slot = Some(uid);
            } else if *slot == Some(uid) {
                // A later play of the turn's first card: its own walk must
                // not read the earlier play's answer.
                *slot = None;
            }
        }
        self.finished |= bits;
        self.melody_cards_finished = self.melody_cards_finished.saturating_add(1);
        Some(())
    }
}

/// The melody tag bits of a card's live `CardModel.Tags`.
///
/// `CardModel::get_Tags` (`0x82914`) caches `CanonicalTags`, which the
/// generated row carries. `KiWhip::get_Tags` (`0xf3862`) is the one Fool
/// override: `newobj <>z__ReadOnlySingleElementList<CardTag>::.ctor(8)`
/// (MemberRef `0x0a0017ca` on a TypeSpec over that compiler-generated
/// TypeDef), the single tag `Ki`, although KiWhip declares no
/// `CanonicalTags`. No other v0.113.0 card overrides `get_Tags` (every
/// `get_Tags` method in the assembly was listed).
pub fn card_tag_bits(spec: &crate::catalog::CardSpec) -> u8 {
    if spec.identity.id == crate::ids::CardId::KiWhip {
        return MelodyTag::Ki.bit();
    }
    MelodyTag::bits_of(spec.row.tags)
}

/// Whether a card's live `CardModel.Tags` contain `tag` (see
/// [`card_tag_bits`]).
pub fn card_carries(spec: &crate::catalog::CardSpec, tag: MelodyTag) -> bool {
    card_tag_bits(spec) & tag.bit() != 0
}

/// Whether a pool row's live `CardModel.Tags` contain the tag named `tag`:
/// [`card_tag_bits`] for a card id and its generated row, for the
/// generators that filter a card pool by tag before any card exists
/// (#4293).
///
/// v0.113.1 `KiWhip::get_Tags` (RVA `0xf3936`) is still the override
/// [`card_tag_bits`] cites: `ldc.i4.8` (`CardTag.Ki`) into a single-element
/// list (IL_0001-IL_0002), replacing the empty `CanonicalTags` the row was
/// generated from (`CardModel::get_Tags` RVA `0x82964` caches
/// `get_CanonicalTags` at IL_0018 only when not overridden). Ocarina's pool
/// predicate reads that live list (`Ocarina/<>c::<BeforeHandDraw>b__5_1`
/// RVA `0x36ac62`, `callvirt CardModel::get_Tags` at IL_0002), as does
/// Bottled Song's per-tag one (`BottledSong/<>c__DisplayClass6_1::
/// <OnUse>b__2` RVA `0x3906cf` IL_0002), so Ki Whip is a Ki card in both
/// pools: site
/// fights 9SQCSWKPQAYT nodes 43, 44 and 47 each dealt the Ocarina card a
/// 19-card pool's shuffle picks, Ki Whip included at its `GenerateAllCards`
/// place, and an 18-card pool's do not.
pub fn row_carries_tag(id: crate::ids::CardId, row_tags: &[&str], tag: &str) -> bool {
    if id == crate::ids::CardId::KiWhip {
        return tag == MelodyTag::Ki.name();
    }
    row_tags.contains(&tag)
}

/// Record a started CardPlay body in the melody history. Returns the tags
/// for which this play is `IsFirstPlayThisTurn`.
///
/// Native `CardModel.OnPlayWrapper` appends one `CardPlayStartedEntry` per
/// generated CardPlay; the engine calls this beside Normality's started-play
/// count. A melody-tagged start on the monster side refuses: its entry is
/// outside the player-side window the own-side-end clear models, and no
/// admitted root has been shown to reach one.
pub(crate) fn note_play_started(
    state: &mut crate::hot::HotState,
    spec: &crate::catalog::CardSpec,
) -> Result<u8, crate::engine::EngineRefusal> {
    let bits = card_tag_bits(spec);
    if bits == 0 {
        return Ok(0);
    }
    if !state.player_side_active {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayStarted on the monster side",
        ));
    }
    let mut melody = state.fanouts.fool_melody();
    let first =
        melody
            .record_started_bits(bits)
            .ok_or(crate::engine::EngineRefusal::CounterOverflow(
                "melody open CardPlays",
            ))?;
    state.fanouts.set_fool_melody(melody);
    Ok(first)
}

/// Record a finished CardPlay in the melody history
/// (`CombatHistory.CardPlayFinished`, the entries `PlayedThisTurn` and
/// `MelodyCardsPlayedThisTurn` read).
pub(crate) fn note_play_finished(
    state: &mut crate::hot::HotState,
    spec: &crate::catalog::CardSpec,
    uid: u32,
) -> Result<(), crate::engine::EngineRefusal> {
    let bits = card_tag_bits(spec);
    if bits == 0 {
        return Ok(());
    }
    if !state.player_side_active {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayFinished on the monster side",
        ));
    }
    let mut melody = state.fanouts.fool_melody();
    melody
        .record_finished_bits(bits, uid)
        .ok_or(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayFinished without its open CardPlayStarted",
        ))?;
    state.fanouts.set_fool_melody(melody);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::CardId;

    /// v0.114.0 `MelodyCmd.PlayedThisTurn` (`0x14de80`) reads
    /// `CardPlaysStarted`: a melody counts from its play's start, before it
    /// finishes, so it is visible inside its own OnPlay.
    #[test]
    fn v0114_a_melody_counts_from_its_start() {
        let mut set = MelodySet::default();
        assert_eq!(set.melodies_this_turn(), 0);
        let first = set
            .record_started_bits(MelodyTag::Cho.bit() | MelodyTag::Ki.bit())
            .unwrap();
        assert_eq!(first, MelodyTag::Cho.bit() | MelodyTag::Ki.bit());
        // Still in Play: nothing has finished.
        assert_eq!(set.finished, 0);
        assert!(set.played_this_turn(MelodyTag::Cho));
        assert!(set.played_this_turn(MelodyTag::Ki));
        assert!(!set.played_this_turn(MelodyTag::Wah));
        assert_eq!(set.melodies_this_turn(), 2);
        set.record_finished_bits(MelodyTag::Cho.bit() | MelodyTag::Ki.bit(), 7)
            .unwrap();
        assert_eq!(set.melodies_this_turn(), 2);
        set.clear();
        assert!(!set.played_this_turn(MelodyTag::Cho));
    }

    /// #4293: Ki Whip's generated row carries no tag, its live `Tags` the one
    /// `Ki`; every other row reads its own tags.
    #[test]
    fn row_carries_tag_reads_ki_whips_override() {
        let row = |id| crate::content_tables::card_row(id, 0).unwrap().tags;
        assert!(row(CardId::KiWhip).is_empty());
        assert!(row_carries_tag(CardId::KiWhip, row(CardId::KiWhip), "Ki"));
        assert!(!row_carries_tag(CardId::KiWhip, row(CardId::KiWhip), "Wah"));
        assert!(!row_carries_tag(
            CardId::KiWhip,
            row(CardId::KiWhip),
            "Shoot"
        ));
        assert!(row_carries_tag(CardId::KiChant, row(CardId::KiChant), "Ki"));
        assert!(!row_carries_tag(
            CardId::StrikeFool,
            row(CardId::StrikeFool),
            "Ki"
        ));
    }

    /// #4293: the Ocarina and Bottled Song pool under a full profile is the
    /// 19 melody cards in `GenerateAllCards` order, Ki Whip after Ki Verse.
    /// The three 9SQCSWKPQAYT Ocarina fights pick from exactly this pool.
    #[test]
    fn the_melody_pool_holds_ki_whip_in_pool_order() {
        let pool = crate::engine::potions::bottled_song_pool(
            &crate::boundary::FULLY_UNLOCKED_CARD_POOL_EPOCHS,
        );
        assert_eq!(
            pool,
            [
                CardId::ChoBarbs,
                CardId::ChoChorus,
                CardId::ChoFirm,
                CardId::ChoKi,
                CardId::ChoLimbs,
                CardId::ChoReady,
                CardId::KiChant,
                CardId::KiHop,
                CardId::KiRest,
                CardId::KiVerse,
                CardId::KiWhip,
                CardId::WahBlast,
                CardId::WahCho,
                CardId::WahChoKi,
                CardId::WahHammer,
                CardId::WahKi,
                CardId::WahSymphony,
                CardId::WahSweep,
                CardId::WahTouch,
            ]
        );
    }
}
