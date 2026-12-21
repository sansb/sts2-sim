//! The Fool's melodies: `MelodyCmd` (v0.113.0, #4181; v0.115.0, #4726).
//!
//! Authority: v0.115.0 `sts2.dll`, SHA-256
//! `370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d`
//! (the archived `sim/dll-archive/v0.115.0` copy).
//!
//! A melody is one of three card tags, `Wah` 6, `Cho` 7 and `Ki` 8
//! (`MelodyCmd::IsMelodyTag` `0x154c34`: `tag - 6 <= 2` unsigned,
//! IL_000c-IL_0010). `MelodyCmd` keeps no state of its own; every query reads
//! `CombatManager.History`.
//!
//! # v0.115.0: melodies are held, and can be lost
//!
//! v0.115.0 replaces v0.114.0's "played this turn" queries
//! (`PlayedThisTurn`, `PlayedWah/Cho/KiThisTurn`, `IsFirstPlayThisTurn`,
//! `MelodiesThisTurn`, all removed) with one walk over the turn's history:
//!
//! * `MelodyCmd.MelodyEntriesThisTurn(player)` (`0x154bd4`) is
//!   `History.Entries.Where(<>c__DisplayClass11_0::<MelodyEntriesThisTurn>b__0)`
//!   (`0x45b8b0`): every `CardPlayStartedEntry` or `MelodiesLostEntry`
//!   (IL_000c-IL_001e) that `HappenedThisTurn` against the player's combat
//!   state (IL_0025-IL_002c), in history order.
//! * `MelodyCmd.Walk(player, cardPlay)` (`0x154ad4`) folds those entries into
//!   a `MelodyWalk(Held, Resets, ReachedPlay)` (`MelodyWalk::.ctor`
//!   `0x45b6be`). For each entry: an `IsResetFor(entry, player)` entry
//!   (`0x154c18`: `entry is MelodiesLostEntry && entry.Actor ==
//!   player.Creature`) clears `Held` and counts one reset (IL_002c-IL_003f);
//!   a `CardPlayStartedEntry` of another player is skipped
//!   (IL_0041-IL_005a); when `cardPlay` is given and the entry is that very
//!   play, the walk stops there and returns `ReachedPlay = true` with `Held`
//!   as it stood just BEFORE the play (IL_005c-IL_0073); otherwise `Held`
//!   gains the entry card's melody tags (`Tags.Where(IsMelodyTag)`,
//!   `UnionWith`, IL_0075-IL_00a7). At the end, `ReachedPlay = false`
//!   (IL_00c3-IL_00cb).
//! * `HasMelody(player, tag)` (`0x154974`) is `Walk(player, null).Held
//!   .Contains(tag)` after `ThrowIfNotMelodyTag`; `HasWahMelody`
//!   (`0x154957`), `HasChoMelody` (`0x154960`) and `HasKiMelody`
//!   (`0x154969`) pass 6, 7, 8: [`MelodySet::has_melody`].
//! * `MelodyCount(player)` (`0x1549ec`) is `Walk(player, null).Held.Count`:
//!   [`MelodySet::melody_count`].
//! * `IsFirstPlayOfMelody(cardPlay, tag)` (`0x15499c`) is `Walk(
//!   cardPlay.Player, cardPlay)`: `ReachedPlay` (IL_001f-IL_0026), the card's
//!   live `Tags` contain the tag (IL_0028-IL_0039), and the tag is NOT in
//!   `Held` before the play (IL_003b-IL_004b): [`MelodyPlay::first`].
//! * `AllMelodiesCompletion(cardPlay)` (`0x154a10`): `Walk(cardPlay.Player,
//!   cardPlay)`; the held count is `Held.Union(card.Tags.Where(IsMelodyTag))
//!   .Count()` when the play was reached (IL_0030-IL_006c), `Held.Count`
//!   otherwise (IL_0022-IL_002e); `Resets` when that count is 3
//!   (IL_006d-IL_0087), else null: [`MelodyPlay::completion`].
//!   `AllMelodiesCompletion(player)` (`0x154a98`) is `Walk(player, null)`'s
//!   `Resets` when `Held.Count == 3`, else null:
//!   [`MelodySet::all_melodies_completion`]. A completion is named by the
//!   number of resets before it, so a full set held again after a
//!   `LoseAll` is a new completion.
//! * `LoseAll(player)` (`0x154bb4`) is `History.MelodiesLost(player.Creature
//!   .CombatState, player)` (IL_0001-IL_0017): `CombatHistory::MelodiesLost`
//!   (`0x15a875`) adds a `MelodiesLostEntry(player, RoundNumber,
//!   CurrentSide, ...)` (`MelodiesLostEntry::.ctor` `0x15b2cf`: actor
//!   `player.Creature`) through `CombatHistory::Add` (`0x15a9a6`), the same
//!   `IsLiveCombat`-gated append `CardPlayStarted` (`0x15a6d8`) uses:
//!   [`MelodySet::lose_all`]. Steady Cadence's `<OnPlay>d__8` (`0x4215fc`
//!   IL_0133) is its only caller in the assembly.
//! * `PlayMelodyVfx` (`0x154c90`, body `<PlayMelodyVfx>d__15` `0x45b8e4`)
//!   only creates `NWahVfx` / `NChoVfx` / `NKiVfx` and waits: presentation.
//!
//! "This turn" is `CombatHistoryEntry.HappenedThisTurn` against the
//! player's combat state, the same window the engine's other
//! `*_this_turn` history counters reset on (`turn.rs`'s own-side-end clear).
//!
//! # The exact summary
//!
//! [`MelodySet`] carries what those queries can still observe: `Held` and
//! `Resets` as of now (the walk with no play), and, for each play whose
//! answers can still be asked, its `(first, completion)` pair. A play's pair
//! depends only on the entries before its own `CardPlayStartedEntry`, so it
//! is fixed when the play starts ([`MelodySet::record_started_bits`]); the
//! readers (`TunePower`, `SongPathPower`, `ViolentChordPower`, `MotifPower`,
//! `LostLutePower`, `LullabyPower`, `ConductorsBaton`) ask it only from that
//! play's own `AfterCardPlayed` walk, after its `CardPlayFinished`. A pair
//! that answers nothing (no first tag and no completion) is not stored.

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

/// Capacity of [`MelodySet::open`]: plays with a stored pair that have
/// started and not yet finished, nested inside one another. A deeper nest
/// refuses by name rather than dropping an entry.
pub const MELODY_OPEN_PLAYS: usize = 6;

/// Capacity of [`MelodySet::walks`]: finished plays with a stored pair whose
/// card is still in Play (its `AfterCardPlayed` walk may still ask).
pub const MELODY_WALKS: usize = 8;

/// The completions a paid-completion set can name: `HashSet<int>` keys
/// `0..64`, one bit each. A 65th completion in one turn refuses by name.
pub const MELODY_COMPLETIONS: u16 = 64;

/// The three melody tags held: `Held.Count == 3`.
const ALL_HELD: u8 = 0b111;

/// One play's answers, fixed at its `CardPlayStartedEntry`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MelodyPlay {
    /// The played card's uid.
    pub uid: u32,
    /// `IsFirstPlayOfMelody(cardPlay, tag)` per tag (bits Wah, Cho, Ki): the
    /// card carries the tag and `Held` before the play does not.
    pub first: u8,
    /// `AllMelodiesCompletion(cardPlay)`: `Resets` before the play when
    /// `Held` before it, with the card's own melody tags, is all three.
    pub completion: Option<u16>,
}

impl MelodyPlay {
    /// Whether every answer is the empty one (not stored).
    pub fn is_trivial(self) -> bool {
        self.first == 0 && self.completion.is_none()
    }

    fn to_wire(self) -> serde_json::Value {
        serde_json::json!([self.uid, self.first, self.completion])
    }

    fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        let Some([uid, first, completion]) = value
            .as_array()
            .and_then(|rows| <&[serde_json::Value; 3]>::try_from(rows.as_slice()).ok())
        else {
            return Err("a melody play is [uid, first bits, completion or null]");
        };
        let play = Self {
            uid: uid
                .as_u64()
                .and_then(|uid| u32::try_from(uid).ok())
                .ok_or("melody play uid outside u32")?,
            first: first
                .as_u64()
                .filter(|bits| *bits <= u64::from(ALL_HELD))
                .map(|bits| bits as u8)
                .ok_or("melody tag bits outside 0..=7")?,
            completion: if completion.is_null() {
                None
            } else {
                Some(
                    completion
                        .as_u64()
                        .and_then(|value| u16::try_from(value).ok())
                        .ok_or("melody completion outside 0..=65535")?,
                )
            },
        };
        if play.is_trivial() {
            return Err("a stored melody play answers nothing");
        }
        Ok(play)
    }
}

/// The this-turn melody history of one player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MelodySet {
    /// Tags with a `CardPlaysFinished` entry this turn (bits Wah, Cho, Ki).
    /// No v0.115.0 rule reads it (the ISMCTS policy's features do).
    pub finished: u8,
    /// Tags with a `CardPlaysStarted` entry this turn (bits Wah, Cho, Ki),
    /// resets notwithstanding: the bound [`Self::held`] lives in.
    pub started: u8,
    /// Finished plays of melody-tagged cards this turn (policy features).
    pub melody_cards_finished: u16,
    /// Per tag (Wah, Cho, Ki), the owner's `CardPlaysStarted` entries this
    /// turn whose card carries it. v0.115.0's Lost Lute and Motif read
    /// `IsFirstPlayOfMelody` instead; the count stays on the wire.
    pub started_counts: [u16; 3],
    /// `Walk(player, null).Held` (bits Wah, Cho, Ki).
    pub held: u8,
    /// `Walk(player, null).Resets`: the player's `MelodiesLostEntry`s this
    /// turn.
    pub resets: u16,
    /// Started, unfinished plays with a stored pair, innermost last. Plays
    /// nest, so the play that finishes is always the innermost open one.
    pub open: [MelodyPlay; MELODY_OPEN_PLAYS],
    /// How many entries of [`Self::open`] are live.
    pub open_len: u8,
    /// Finished plays with a stored pair whose card is still in Play, oldest
    /// first, at most one per uid.
    pub walks: [MelodyPlay; MELODY_WALKS],
    /// How many entries of [`Self::walks`] are live.
    pub walks_len: u8,
    /// `LullabyPower.Data.paidCompletions` (v0.115.0 `HashSet<int>`, `Data`
    /// `.ctor` `0x3928f6`), one bit per completion. Its writers are
    /// `AfterApplied` (`0xb1348`) and `<AfterCardPlayed>d__10` (`0x39290c`),
    /// both inside the owner's own turn, and `BeforeSideTurnStart`
    /// (`0xb138c`) clears it at the owner's side start; clearing it with the
    /// rest of this set at the owner's own side end is the same observation,
    /// since no completion can be paid between the two.
    pub lullaby_paid: u64,
    /// `ConductorsBaton._triggeredCompletions` (v0.115.0 `HashSet<int>`,
    /// created in `.ctor` `0x9ce44`), one bit per completion. Its only
    /// writer and reader is the relic's `<AfterCardPlayed>d__6`
    /// (`0x372eac`), and `BeforeSideTurnStart` (`0x9cd5c`) clears it at the
    /// owner's side start; cleared with this set, as [`Self::lullaby_paid`].
    pub baton_paid: u64,
}

impl MelodySet {
    /// `HasMelody(player, tag)` (`0x154974`): `Walk(player, null).Held
    /// .Contains(tag)`. Ki Rest, Wah Blast and Cho Limbs read it.
    pub fn has_melody(self, tag: MelodyTag) -> bool {
        self.held & tag.bit() != 0
    }

    /// `MelodyCount(player)` (`0x1549ec`): `Walk(player, null).Held.Count`.
    /// Coda's cost, Harmonic Shield, Melodic Shot, Rhythm Strike and Steady
    /// Cadence read it.
    pub fn melody_count(self) -> i32 {
        self.held.count_ones() as i32
    }

    /// `AllMelodiesCompletion(player)` (`0x154a98`): `Resets` when all three
    /// are held (IL_0014-IL_0034), else null.
    pub fn all_melodies_completion(self) -> Option<u16> {
        (self.held == ALL_HELD).then_some(self.resets)
    }

    /// The owner's started plays this turn whose card carries `tag`.
    pub fn started_count(self, tag: MelodyTag) -> u16 {
        self.started_counts[tag.index()]
    }

    /// The pair `Walk(player, cardPlay)` gives a play of a card with melody
    /// `bits` that starts now.
    pub fn pair_for_start(self, uid: u32, bits: u8) -> MelodyPlay {
        MelodyPlay {
            uid,
            first: bits & !self.held,
            completion: (self.held | bits == ALL_HELD).then_some(self.resets),
        }
    }

    /// The answers for the finished play of card `uid` whose
    /// `AfterCardPlayed` walk is running: its stored pair, or the empty
    /// one when none was stored.
    pub fn finished_play(self, uid: u32) -> MelodyPlay {
        self.walks[..usize::from(self.walks_len)]
            .iter()
            .copied()
            .find(|play| play.uid == uid)
            .unwrap_or(MelodyPlay {
                uid,
                ..MelodyPlay::default()
            })
    }

    /// `MelodyCmd.LoseAll` (`0x154bb4`): the reset entry clears `Held` and
    /// counts one more reset for every later walk (`Walk` IL_002c-IL_003f).
    /// `None` when the count would overflow.
    pub fn lose_all(&mut self) -> Option<()> {
        self.resets = self.resets.checked_add(1)?;
        self.held = 0;
        Some(())
    }

    /// `paidCompletions.Add(completion)` on a one-bit-per-completion set:
    /// whether it was new. `None` past [`MELODY_COMPLETIONS`].
    pub fn insert_paid(paid: &mut u64, completion: u16) -> Option<bool> {
        if completion >= MELODY_COMPLETIONS {
            return None;
        }
        let bit = 1u64 << completion;
        let fresh = *paid & bit == 0;
        *paid |= bit;
        Some(fresh)
    }

    /// The turn boundary: every `HappenedThisTurn` window closes.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A play of card `uid` whose card carries melody `bits` started: fix
    /// its pair, count the start per tag and add its tags to `Held`. `None`
    /// when a stored pair finds the open stack full or a count overflows.
    pub fn record_started_bits(&mut self, uid: u32, bits: u8) -> Option<MelodyPlay> {
        let pair = self.pair_for_start(uid, bits);
        if !pair.is_trivial() {
            let len = usize::from(self.open_len);
            if len >= MELODY_OPEN_PLAYS || self.open[..len].iter().any(|open| open.uid == uid) {
                return None;
            }
            self.open[len] = pair;
            self.open_len += 1;
        }
        if bits != 0 {
            let mut counts = self.started_counts;
            for tag in MelodyTag::ALL {
                if bits & tag.bit() != 0 {
                    counts[tag.index()] = counts[tag.index()].checked_add(1)?;
                }
            }
            self.started_counts = counts;
            self.started |= bits;
            self.held |= bits;
        }
        Some(pair)
    }

    /// The finish of the play of card `uid` whose card carries `bits`: close
    /// its open pair (if it stored one) and keep it for the play's
    /// `AfterCardPlayed` walk. `in_play` says whether a card is still in
    /// Play: a finished play's walk runs while its card is there, so every
    /// other stored pair whose card has left can no longer be asked. `None`
    /// when the play's open pair is not the innermost one or the walk store
    /// is full.
    pub fn record_finished_bits(
        &mut self,
        bits: u8,
        uid: u32,
        in_play: impl Fn(u32) -> bool,
    ) -> Option<()> {
        let len = usize::from(self.open_len);
        let pair = match self.open[..len].iter().position(|open| open.uid == uid) {
            Some(index) if index + 1 == len => {
                let pair = self.open[index];
                self.open[index] = MelodyPlay::default();
                self.open_len -= 1;
                pair
            }
            Some(_) => return None,
            None => MelodyPlay::default(),
        };
        let mut kept = [MelodyPlay::default(); MELODY_WALKS];
        let mut kept_len = 0;
        for walk in &self.walks[..usize::from(self.walks_len)] {
            if walk.uid != uid && in_play(walk.uid) {
                kept[kept_len] = *walk;
                kept_len += 1;
            }
        }
        if !pair.is_trivial() {
            if kept_len >= MELODY_WALKS {
                return None;
            }
            kept[kept_len] = pair;
            kept_len += 1;
        }
        self.walks = kept;
        self.walks_len = kept_len as u8;
        if bits != 0 {
            self.finished |= bits;
            self.melody_cards_finished = self.melody_cards_finished.saturating_add(1);
        }
        Some(())
    }
}

impl MelodySet {
    /// The boundary wire form: `[]` for the empty turn, otherwise
    /// `[finished bits, started bits, melody cards finished, [Wah, Cho, Ki
    /// started counts], [open plays, innermost last], [finished plays still
    /// in Play], Lullaby paid completions, Conductor's Baton paid
    /// completions, held bits, resets]`, a play being `[uid, first bits,
    /// completion or null]` and a paid set one bit per completion.
    ///
    /// v0.115.0 (#4726) keeps the first four slots; the v0.114.0
    /// `[open first bits]`, `[first-play uids]`, Lullaby proccd and Baton
    /// triggered slots become the play pairs and the two paid sets, and
    /// `Held` / `Resets` follow.
    pub fn to_wire(self) -> serde_json::Value {
        if self == Self::default() {
            return serde_json::Value::Array(Vec::new());
        }
        let plays =
            |plays: &[MelodyPlay]| plays.iter().map(|play| play.to_wire()).collect::<Vec<_>>();
        serde_json::json!([
            self.finished,
            self.started,
            self.melody_cards_finished,
            self.started_counts,
            plays(&self.open[..usize::from(self.open_len)]),
            plays(&self.walks[..usize::from(self.walks_len)]),
            self.lullaby_paid,
            self.baton_paid,
            self.held,
            self.resets,
        ])
    }

    /// Parse [`Self::to_wire`]. A finished tag must also have started (a
    /// `CardPlaysFinished` entry always follows its `CardPlaysStarted`), the
    /// melody-card count is zero exactly when no tag finished, a tag has a
    /// started count exactly when it started, a held or first tag started,
    /// a completion or a paid completion is at most `Resets`, and no uid is
    /// stored twice in one list.
    pub fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        const SHAPE: &str = "expected exactly [finished, started, cards, counts, open, walks, \
             lullaby paid, baton paid, held, resets]";
        let rows = value.as_array().ok_or(SHAPE)?;
        if rows.is_empty() {
            return Ok(Self::default());
        }
        let [
            finished,
            started,
            cards,
            counts,
            open,
            walks,
            lullaby,
            baton,
            held,
            resets,
        ] = rows.as_slice()
        else {
            return Err(SHAPE);
        };
        let bits = |value: &serde_json::Value| {
            value
                .as_u64()
                .filter(|bits| *bits <= u64::from(ALL_HELD))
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
            held: bits(held)?,
            resets: resets
                .as_u64()
                .and_then(|count| u16::try_from(count).ok())
                .ok_or("melody resets outside 0..=65535")?,
            lullaby_paid: lullaby.as_u64().ok_or("Lullaby paid completions")?,
            baton_paid: baton.as_u64().ok_or("Conductor's Baton paid completions")?,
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
            *slot = MelodyPlay::from_wire(entry)?;
        }
        set.open_len = open.len() as u8;
        let walks = walks
            .as_array()
            .ok_or("melody finished plays are not a list")?;
        if walks.len() > MELODY_WALKS {
            return Err("too many finished melody plays");
        }
        for (slot, entry) in set.walks.iter_mut().zip(walks) {
            *slot = MelodyPlay::from_wire(entry)?;
        }
        set.walks_len = walks.len() as u8;
        if set.finished & !set.started != 0 {
            return Err("a finished melody tag never started");
        }
        if (set.finished == 0) != (set.melody_cards_finished == 0) {
            return Err("melody card count disagrees with the finished tags");
        }
        if set.held & !set.started != 0 {
            return Err("a held melody tag never started");
        }
        for tag in MelodyTag::ALL {
            if (set.started & tag.bit() != 0) != (set.started_count(tag) > 0) {
                return Err("melody started count disagrees with the started tags");
            }
        }
        for plays in [
            &set.open[..usize::from(set.open_len)],
            &set.walks[..usize::from(set.walks_len)],
        ] {
            for (index, play) in plays.iter().enumerate() {
                if play.first & !set.started != 0 {
                    return Err("a melody play is first for a tag that never started");
                }
                if play
                    .completion
                    .is_some_and(|completion| completion > set.resets)
                {
                    return Err("a melody completion after the last reset");
                }
                if plays[..index].iter().any(|other| other.uid == play.uid) {
                    return Err("a melody play uid is stored twice");
                }
            }
        }
        let limit = u32::from(set.resets.min(MELODY_COMPLETIONS - 1)) + 1;
        for paid in [set.lullaby_paid, set.baton_paid] {
            if limit < 64 && paid >> limit != 0 {
                return Err("a paid melody completion after the last reset");
            }
        }
        Ok(set)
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

/// Whether a card is in the Play pile: a finished play's `AfterCardPlayed`
/// walk runs while its card is still there (the result routing follows the
/// walk), so a stored pair whose card has left Play can never be asked again.
fn in_play(state: &crate::hot::HotState, uid: u32) -> bool {
    state
        .piles
        .get(crate::hot::PileId::Play)
        .as_slice()
        .iter()
        .any(|card| card.uid == uid)
}

/// Record a started CardPlay body of card `uid` in the melody history.
///
/// Native `CardModel.OnPlayWrapper` appends one `CardPlayStartedEntry` per
/// generated CardPlay (`CombatHistory::CardPlayStarted` `0x15a6d8`); the
/// engine calls this beside Normality's started-play count. A play whose
/// pair answers something, or that carries a melody tag, on the monster side
/// refuses: its entry is outside the player-side window the own-side-end
/// clear models, and no admitted root has been shown to reach one. Every
/// other play is the empty pair and changes nothing (every non-Fool fight).
pub(crate) fn note_play_started(
    state: &mut crate::hot::HotState,
    spec: &crate::catalog::CardSpec,
    uid: u32,
) -> Result<(), crate::engine::EngineRefusal> {
    let bits = card_tag_bits(spec);
    let mut melody = state.fanouts.fool_melody();
    if bits == 0 && melody.pair_for_start(uid, 0).is_trivial() {
        return Ok(());
    }
    if !state.player_side_active {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayStarted on the monster side",
        ));
    }
    melody
        .record_started_bits(uid, bits)
        .ok_or(crate::engine::EngineRefusal::CounterOverflow(
            "melody open CardPlays",
        ))?;
    state.fanouts.set_fool_melody(melody);
    Ok(())
}

/// Record a finished CardPlay of card `uid` in the melody history
/// (`CombatHistory.CardPlayFinished`): close its open pair and keep it for
/// its `AfterCardPlayed` walk ([`MelodySet::record_finished_bits`]).
pub(crate) fn note_play_finished(
    state: &mut crate::hot::HotState,
    spec: &crate::catalog::CardSpec,
    uid: u32,
) -> Result<(), crate::engine::EngineRefusal> {
    let bits = card_tag_bits(spec);
    let melody = state.fanouts.fool_melody();
    if bits == 0 && melody == MelodySet::default() {
        return Ok(());
    }
    if !state.player_side_active {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayFinished on the monster side",
        ));
    }
    let mut updated = melody;
    updated
        .record_finished_bits(bits, uid, |other| in_play(state, other))
        .ok_or(crate::engine::EngineRefusal::MalformedArgs(
            "melody CardPlayFinished outside its open CardPlayStarted",
        ))?;
    state.fanouts.set_fool_melody(updated);
    Ok(())
}

/// The answers `IsFirstPlayOfMelody(cardPlay, tag)` and
/// `AllMelodiesCompletion(cardPlay)` give for the finished play of card
/// `uid`, asked from its own `AfterCardPlayed` walk. The card must still be
/// in Play: a stored pair is dropped once its card has left Play
/// ([`MelodySet::record_finished_bits`]), so a card that left and came back
/// could read a pruned pair as empty. Refuses by name instead.
pub(crate) fn finished_play(
    state: &crate::hot::HotState,
    uid: u32,
) -> Result<MelodyPlay, crate::engine::EngineRefusal> {
    if !in_play(state, uid) {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "melody AfterCardPlayed query for a card outside Play",
        ));
    }
    Ok(state.fanouts.fool_melody().finished_play(uid))
}

/// `MelodyCmd.LoseAll(player)` (`0x154bb4`, IL_0001-IL_0017): append the
/// player's `MelodiesLostEntry` ([`MelodySet::lose_all`]). It has no combat
/// gate of its own beyond `CombatHistory::Add`'s `IsLiveCombat`
/// (`0x15a9a6` IL_0001-IL_0009), which a live fight always passes, the same
/// append a `CardPlayStartedEntry` makes. On the monster side the entry
/// would fall outside the player-side window: refused by name.
pub(crate) fn lose_all(
    state: &mut crate::hot::HotState,
) -> Result<(), crate::engine::EngineRefusal> {
    if !state.player_side_active {
        return Err(crate::engine::EngineRefusal::MalformedArgs(
            "MelodyCmd.LoseAll on the monster side",
        ));
    }
    let mut melody = state.fanouts.fool_melody();
    melody
        .lose_all()
        .ok_or(crate::engine::EngineRefusal::CounterOverflow(
            "melody resets",
        ))?;
    state.fanouts.set_fool_melody(melody);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::CardId;

    const WAH: u8 = 0b001;
    const CHO: u8 = 0b010;
    const KI: u8 = 0b100;

    /// v0.115.0 `MelodyCmd.Walk` (`0x154ad4`): a melody is held from its
    /// play's start (the `CardPlayStartedEntry`), so it is visible inside its
    /// own OnPlay; `HasMelody` and `MelodyCount` read `Held`.
    #[test]
    fn a_melody_is_held_from_its_start() {
        let mut set = MelodySet::default();
        assert_eq!(set.melody_count(), 0);
        let pair = set.record_started_bits(7, CHO | KI).unwrap();
        assert_eq!(pair.first, CHO | KI);
        assert_eq!(pair.completion, None);
        assert_eq!(set.finished, 0);
        assert!(set.has_melody(MelodyTag::Cho));
        assert!(set.has_melody(MelodyTag::Ki));
        assert!(!set.has_melody(MelodyTag::Wah));
        assert_eq!(set.melody_count(), 2);
        set.record_finished_bits(CHO | KI, 7, |_| true).unwrap();
        assert_eq!(set.melody_count(), 2);
        assert_eq!(set.finished_play(7).first, CHO | KI);
        set.clear();
        assert!(!set.has_melody(MelodyTag::Cho));
    }

    /// `IsFirstPlayOfMelody` and `AllMelodiesCompletion(cardPlay)` read
    /// `Held` before the play; `LoseAll` clears `Held` and names the next
    /// completion by one more reset, so a tag is first again and a second
    /// full set is a second completion.
    #[test]
    fn lose_all_makes_a_tag_first_again_and_a_new_completion() {
        let mut set = MelodySet::default();
        set.record_started_bits(1, CHO | KI).unwrap();
        set.record_finished_bits(CHO | KI, 1, |_| true).unwrap();
        // A second Ki is not first; a Wah completes the set: completion 0.
        let ki = set.record_started_bits(2, KI).unwrap();
        assert_eq!((ki.first, ki.completion), (0, None));
        set.record_finished_bits(KI, 2, |_| true).unwrap();
        let wah = set.record_started_bits(3, WAH | CHO).unwrap();
        assert_eq!((wah.first, wah.completion), (WAH, Some(0)));
        set.record_finished_bits(WAH | CHO, 3, |_| true).unwrap();
        assert_eq!(set.all_melodies_completion(), Some(0));
        // A non-melody card played while all three are held answers the
        // completion too (`Held.Union({})` IL_0030-IL_006c).
        let strike = set.record_started_bits(4, 0).unwrap();
        assert_eq!((strike.first, strike.completion), (0, Some(0)));
        set.record_finished_bits(0, 4, |_| true).unwrap();
        // Steady Cadence: LoseAll.
        set.lose_all().unwrap();
        assert_eq!((set.held, set.resets, set.melody_count()), (0, 1, 0));
        assert_eq!(set.all_melodies_completion(), None);
        // The earlier plays' answers are fixed at their own starts.
        assert_eq!(set.finished_play(3).completion, Some(0));
        let again = set.record_started_bits(5, WAH | CHO | KI).unwrap();
        assert_eq!((again.first, again.completion), (WAH | CHO | KI, Some(1)));
        set.record_finished_bits(WAH | CHO | KI, 5, |_| true)
            .unwrap();
        assert_eq!(set.all_melodies_completion(), Some(1));
        // `paidCompletions.Add` is new once per completion.
        let mut paid = 0;
        assert_eq!(MelodySet::insert_paid(&mut paid, 0), Some(true));
        assert_eq!(MelodySet::insert_paid(&mut paid, 0), Some(false));
        assert_eq!(MelodySet::insert_paid(&mut paid, 1), Some(true));
        assert_eq!(MelodySet::insert_paid(&mut paid, MELODY_COMPLETIONS), None);
    }

    /// A finished pair stays while its card is in Play, and a later play of
    /// the same card replaces it; a pair whose card left Play is dropped at
    /// the next finish. A nested play's pair does not disturb its parent's.
    #[test]
    fn finished_pairs_follow_the_play_pile() {
        let mut set = MelodySet::default();
        // Lost Lute's walk: play 1 (Wah) finished; nested play 2 (Wah) is
        // not first; play 1's answer survives it.
        set.record_started_bits(1, WAH).unwrap();
        set.record_finished_bits(WAH, 1, |_| true).unwrap();
        set.lose_all().unwrap();
        set.record_started_bits(2, WAH).unwrap();
        set.record_finished_bits(WAH, 2, |uid| uid == 1 || uid == 2)
            .unwrap();
        assert_eq!(set.finished_play(1).first, WAH);
        assert_eq!(set.finished_play(2).first, WAH);
        // Card 1 left Play: the next finish drops its pair.
        set.record_started_bits(3, CHO).unwrap();
        set.record_finished_bits(CHO, 3, |uid| uid == 3).unwrap();
        assert_eq!(
            set.finished_play(1),
            MelodyPlay {
                uid: 1,
                ..MelodyPlay::default()
            }
        );
        assert_eq!(set.walks_len, 1);
        // A trivial replay of card 3 clears its stale pair.
        set.record_started_bits(3, 0).unwrap();
        set.record_finished_bits(0, 3, |_| true).unwrap();
        assert!(set.finished_play(3).is_trivial());
        // A non-innermost open pair refuses.
        set.record_started_bits(4, KI).unwrap();
        set.lose_all().unwrap();
        set.record_started_bits(5, KI).unwrap();
        assert_eq!(set.record_finished_bits(KI, 4, |_| true), None);
    }

    /// The wire form round-trips and rejects the shapes no play leaves.
    #[test]
    fn the_wire_form_round_trips() {
        let mut set = MelodySet::default();
        assert_eq!(set.to_wire(), serde_json::json!([]));
        set.record_started_bits(1, WAH | CHO | KI).unwrap();
        set.record_finished_bits(WAH | CHO | KI, 1, |_| true)
            .unwrap();
        MelodySet::insert_paid(&mut set.lullaby_paid, 0).unwrap();
        set.lose_all().unwrap();
        set.record_started_bits(2, CHO).unwrap();
        let wire = set.to_wire();
        assert_eq!(
            wire,
            serde_json::json!([7, 7, 1, [1, 2, 1], [[2, 2, null]], [[1, 7, 0]], 1, 0, 2, 1])
        );
        assert_eq!(MelodySet::from_wire(&wire), Ok(set));
        for bad in [
            serde_json::json!([7, 7, 1, [1, 1, 1], [], [], 0, 0, 0, 0, 0]),
            serde_json::json!([0, 1, 0, [0, 1, 0], [], [], 0, 0, 3, 0]),
            serde_json::json!([0, 2, 0, [0, 1, 0], [[2, 0, null]], [], 0, 0, 2, 0]),
            serde_json::json!([0, 2, 0, [0, 1, 0], [[2, 2, 1]], [], 0, 0, 2, 0]),
            serde_json::json!([0, 2, 0, [0, 1, 0], [], [], 2, 0, 2, 0]),
            serde_json::json!([
                0,
                2,
                0,
                [0, 1, 0],
                [],
                [[3, 2, null], [3, 2, null]],
                0,
                0,
                2,
                0
            ]),
        ] {
            assert!(MelodySet::from_wire(&bad).is_err(), "{bad}");
        }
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
