//! The opening shuffle: a bare `UnstableShuffle` over the run's `Shuffle` stream.
//!
//! # Why "bare" is a measured fact, not an assumption
//!
//! `CardPile::RandomizeOrderInternal` (v0.113.0 `0x135db4`, body
//! byte-identical to v0.111.0 `0x11ea84` apart from the new `Player`
//! parameter) is `ListExtensions.UnstableShuffle` (IL_0013) and then
//! `Hook::ModifyShuffleOrder` (`0x11a684`) with `isInitialShuffle: true`
//! (`ldc.i4.1`, IL_0036).
//!
//! At v0.113.0 that hook still has exactly one implementor besides the no-op
//! base: `PerfectFit::ModifyShuffleOrder` (`0xe2659`), whose first two
//! instructions are `ldarg.3; brfalse.s` — it returns immediately when
//! `isInitialShuffle` is true. So the opening shuffle is the
//! `UnstableShuffle` and nothing else.
//!
//! **If a future build gives that hook Glam-style breadth, this is the line
//! that breaks** — which is why the claim lives here with its RVA rather than
//! being implied by the absence of a call.
//!
//! # What the shuffle spends
//!
//! Since v0.113.0, `UnstableShuffle` (`0x1287f0`) draws one
//! `NextUnsignedLong` from the `Shuffle` stream, seeds a child `Rng` with it
//! and runs the Fisher-Yates on the child
//! ([`crate::rng::Xoshiro256StarStar::shuffle`]). The stream advances by
//! exactly [`crate::rng::SHUFFLE_PARENT_DRAWS`] per shuffle, for any pile
//! length, including an empty one.
//!
//! # Order of the input matters
//!
//! The pile enters in **save-array order**: `pile = list(deck)`
//! (frozen Python `start_combat`, deleted #2827), matching `Player::PopulateCombatState`
//! (`0x117a90`), which clones `Deck.Cards.ToList()` into the draw pile in
//! order. The shuffle permutes *that* list, and the replay deal maps input-log
//! instance `k` to the k-th card of the first shuffle cycle over it.

use crate::rng::Xoshiro256StarStar;

/// Permute `pile` in place with one `UnstableShuffle`, consuming exactly
/// [`crate::rng::SHUFFLE_PARENT_DRAWS`] draws from `stream`.
///
/// Returns the number of draws consumed, so the caller can assert the
/// consumption against the recorded counter rather than trusting it (I6).
pub fn opening_shuffle<T>(stream: &mut Xoshiro256StarStar, pile: &mut [T]) -> u64 {
    let before = stream.counter;
    // `Xoshiro256StarStar::shuffle` is the `UnstableShuffle` port; it only
    // errors on a bound that does not fit `i32`, which a pile length cannot
    // reach.
    stream
        .shuffle(pile)
        .expect("a pile length always fits the shuffle bound");
    stream.counter - before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SHUFFLE_PARENT_DRAWS;

    #[test]
    fn the_opening_shuffle_spends_one_parent_draw() {
        let mut stream = Xoshiro256StarStar::from_seed(11);
        let mut pile: Vec<u32> = (0..10).collect();
        assert_eq!(
            opening_shuffle(&mut stream, &mut pile),
            SHUFFLE_PARENT_DRAWS
        );
        assert_eq!(stream.counter, SHUFFLE_PARENT_DRAWS);
    }

    #[test]
    fn a_single_card_pile_still_spends_the_seed_draw() {
        let mut stream = Xoshiro256StarStar::from_seed(11);
        let mut pile = [7_u32];
        assert_eq!(
            opening_shuffle(&mut stream, &mut pile),
            SHUFFLE_PARENT_DRAWS
        );
        assert_eq!(pile, [7]);
    }

    #[test]
    fn an_empty_pile_still_spends_the_seed_draw() {
        let mut stream = Xoshiro256StarStar::from_seed(11);
        let mut pile: [u32; 0] = [];
        assert_eq!(
            opening_shuffle(&mut stream, &mut pile),
            SHUFFLE_PARENT_DRAWS
        );
    }
}
