//! Opt-in capture of the native checkpoints one wire action spans (#3242).
//!
//! A Rust wire action is one `apply`, but native can log a completed-action
//! checkpoint (`finished action execution …`) partway through the same work.
//! The `.mcr` certification census compares each such checkpoint against a
//! Rust state, so a checkpoint that falls inside one `apply` has to be
//! observed at its own boundary, not approximated by the state the wire ends
//! in. Two boundaries are inhabited:
//!
//! - [`NativeCheckpointKind::VoidFormEndTurnRequest`]: Void Form's OnPlay
//!   (`VoidForm/<OnPlay>d__5::MoveNext` RVA `0x3c69e8` IL_0131) calls
//!   `PlayerCmd::EndTurn` (RVA `0x13362f`), which only calls
//!   `SetReadyToEndTurn` (IL_0029). The PlayCardAction therefore finishes,
//!   and native writes its checkpoint, before the turn ends; Rust services
//!   the request inside the same `apply` (`service_void_form_end_turn`).
//! - [`NativeCheckpointKind::AutoPostHookFinished`]:
//!   `CombatManager/<EndPlayerTurnPhaseOneInternal>d__130::MoveNext` RVA
//!   `0x3f4a4c` sets Phase 4 (IL_01f1), builds ONE `HookPlayerChoiceContext`
//!   (IL_020c) for the whole `Hook.AfterAutoPostPlayPhaseEntered` dispatch
//!   (IL_022d; `Hook/<AfterAutoPostPlayPhaseEntered>d__57` RVA `0x3cb794`
//!   walks every listener under that one context) and waits for it
//!   (IL_023c, IL_0338) before the rest of the turn end. When a listener's
//!   task yields — Stampede's `CardCmd::AutoPlay`
//!   (`StampedePower/<AfterAutoPostPlayPhaseEntered>d__4` RVA `0x345e94`
//!   IL_00bf), Howl from Beyond, I Am Invincible — the context runs as a
//!   `GenericHookGameAction` whose checkpoint is written when the whole
//!   dispatch completes. Rust's boundary is the AutoPost Phase exhausting
//!   its listener list, before `finish_player_turn_after_auto_post`.
//!
//! One more boundary sits inside the opening's deal rather than an `apply`
//! (#3392):
//!
//! - [`NativeCheckpointKind::AfterPlayerTurnStart`]:
//!   `CombatManager/<StartTurn>d__100::MoveNext` RVA `0x3f781c` runs
//!   `Hook.AfterSideTurnStart` (IL_07bf) and each player's
//!   `OrbQueue.AfterTurnStart` (IL_08b5), writes the "After player turn
//!   start" checksum (IL_096f `ldstr`, IL_0975 `GenerateChecksum`), and only
//!   then calls `RunAutoPrePlayPhase` (IL_0b1e). So a turn-one AutoPre that
//!   moves state (Imbued's AutoPlay, #3381) runs AFTER the capture's opening
//!   checksum, while the opening Rust hands back has already run it, or is
//!   parked inside it on the Imbued card's own choice (#3817). The
//!   boundary is observed only on turn one: the census compares no later
//!   turn-start checksum, so no `apply` ever reports it.
//!
//! Recording is off unless a caller wraps a transition in [`record`]; the
//! observation sites are cold paths only, so search and ordinary traffic pay
//! one thread-local read on the rare turns that reach them and nothing else.
//! Recording observes; it never changes the transition.

use std::cell::RefCell;

use crate::catalog::Catalog;
use crate::hot::HotState;

use super::EngineRefusal;

/// Which native checkpoint boundary a recorded state sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCheckpointKind {
    /// The state after a Void Form play, before its requested EndTurn.
    VoidFormEndTurnRequest,
    /// The state after the whole AfterAutoPostPlayPhaseEntered dispatch.
    AutoPostHookFinished,
    /// Turn one's state at native's "After player turn start" checksum,
    /// before `RunAutoPrePlayPhase` (#3392).
    AfterPlayerTurnStart,
}

impl NativeCheckpointKind {
    /// The stable wire name `diff-serve` and `entry --native-checkpoints`
    /// report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VoidFormEndTurnRequest => "void_form_end_turn_request",
            Self::AutoPostHookFinished => "auto_post_hook_finished",
            Self::AfterPlayerTurnStart => "after_player_turn_start",
        }
    }
}

/// One recorded boundary: the state there, or why the engine cannot write
/// it (#4520). A refusal is kept in its place, so a reader fails that
/// checkpoint by name rather than reading a list one short.
pub type RecordedCheckpoint = (NativeCheckpointKind, Result<HotState, EngineRefusal>);

type Recorded = Vec<RecordedCheckpoint>;

thread_local! {
    static RECORDER: RefCell<Option<Recorded>> = const { RefCell::new(None) };
}

/// Run `transition` with recording on and return every boundary state it
/// passed, in order. Nested calls restore the outer recorder.
pub fn record<T>(transition: impl FnOnce() -> T) -> (T, Recorded) {
    let outer = RECORDER.with(|recorder| recorder.replace(Some(Vec::new())));
    let result = transition();
    let recorded = RECORDER
        .with(|recorder| recorder.replace(outer))
        .unwrap_or_default();
    (result, recorded)
}

/// Whether a caller is currently recording native checkpoints on this thread (#4539).
#[inline(always)]
pub(crate) fn is_recording() -> bool {
    RECORDER.with(|recorder| recorder.borrow().is_some())
}

/// Run `rehearsal` with recording off and restore the caller's recorder.
///
/// A rehearsal runs a command on a state it then throws away, and passes the
/// same observation sites as the transition that follows it. Native wrote one
/// checkpoint for the boundary, so only the committed transition may report
/// it: a root whose catalog reaches Alchemize rehearses every public action
/// (`engine::apply_public_action_with_replay`), and its End Turn past an
/// AutoPost listener reported the boundary twice, which the census refuses
/// (#3756).
pub(crate) fn unrecorded<T>(rehearsal: impl FnOnce() -> T) -> T {
    let outer = RECORDER.with(|recorder| recorder.replace(None));
    let result = rehearsal();
    RECORDER.with(|recorder| recorder.replace(outer));
    result
}

/// Record `state` at `kind`'s boundary when a caller is recording.
///
/// A player who died earlier in this action is recorded stripped (#4502).
/// Native strips the corpse in the `Kill`
/// (`<KillWithoutCheckingWinCondition>d__21` `0x44b358` IL_0517), so a
/// checkpoint written after the death sees a stripped corpse. The engine
/// strips the rest of the corpse only at the action's end
/// ([`super::damage::strip_dead_player_powers_at_action_end`]), so the
/// recorded copy is stripped here. The live state is not touched, so the
/// walks still running when the player died see what they saw before.
#[cold]
#[inline(never)]
pub(crate) fn observe(kind: NativeCheckpointKind, state: &HotState, catalog: &Catalog) {
    RECORDER.with(|recorder| {
        if let Some(recorded) = recorder.borrow_mut().as_mut() {
            let mut checkpoint = state.clone();
            // A strip that refuses may have written part of the copy, so the
            // copy is dropped and the refusal recorded in its place (#4520).
            // The action-end strip runs on later piles and may succeed, so
            // the boundary must still fail by name, never vanish.
            let checkpoint = super::damage::strip_dead_player_powers_at_action_end(
                &mut checkpoint,
                catalog,
                &mut Vec::new(),
            )
            .map(|()| checkpoint);
            recorded.push((kind, checkpoint));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observe_outside_record_is_a_no_op_and_record_restores_the_outer_recorder() {
        let state = HotState::at_defaults();
        let catalog = crate::catalog::CatalogBuilder::new().build();
        observe(
            NativeCheckpointKind::VoidFormEndTurnRequest,
            &state,
            &catalog,
        );
        let ((), outer) = record(|| {
            observe(NativeCheckpointKind::AutoPostHookFinished, &state, &catalog);
            let ((), inner) = record(|| {
                observe(
                    NativeCheckpointKind::VoidFormEndTurnRequest,
                    &state,
                    &catalog,
                );
            });
            assert_eq!(inner.len(), 1);
            assert_eq!(inner[0].0, NativeCheckpointKind::VoidFormEndTurnRequest);
            observe(NativeCheckpointKind::AutoPostHookFinished, &state, &catalog);
        });
        let kinds: Vec<_> = outer.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            [
                NativeCheckpointKind::AutoPostHookFinished,
                NativeCheckpointKind::AutoPostHookFinished,
            ]
        );
        let ((), after) = record(|| {});
        assert!(after.is_empty());
    }

    /// #4520: a corpse whose strip refuses records the refusal in the
    /// boundary's place, never a half-stripped copy and never a list one
    /// short. Sword Sage's `AfterRemoved` walks the hand with a catalog that
    /// does not know its card, so the strip refuses.
    #[test]
    fn a_corpse_whose_strip_refuses_records_the_refusal() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::hot::{CARD_FLAG_DEFAULT_PHYSICAL_STATE, HotCard, PileId};
        use crate::ids::{CardId, PowerId};
        use crate::powers::SlotWire;
        let mut builder = CatalogBuilder::new();
        let strike = builder
            .intern(CardIdentity {
                id: CardId::StrikeIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let known = builder.build();
        let mut state = HotState::at_defaults();
        state.piles.get_mut(PileId::Hand).make_mut().push(HotCard {
            uid: 0,
            atom: strike,
            flags: CARD_FLAG_DEFAULT_PHYSICAL_STATE,
        });
        state.next_card_uid = 1;
        state.powers.set(PowerId::SwordSage, SlotWire::Int, 2);
        state.hp = 0;
        state.history.over = true;
        state.fanouts.set_player_hooks_deactivated(true);
        let unknown = CatalogBuilder::new().build();
        let ((), recorded) = record(|| {
            observe(NativeCheckpointKind::AutoPostHookFinished, &state, &unknown);
        });
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, NativeCheckpointKind::AutoPostHookFinished);
        assert!(recorded[0].1.is_err(), "{:?}", recorded[0].1.as_ref().err());
        let ((), recorded) = record(|| {
            observe(NativeCheckpointKind::AutoPostHookFinished, &state, &known);
        });
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].1.as_ref().unwrap().powers.is_empty());
    }

    #[test]
    fn an_unrecorded_rehearsal_reports_nothing_and_keeps_the_callers_recorder() {
        let state = HotState::at_defaults();
        let catalog = crate::catalog::CatalogBuilder::new().build();
        let ((), recorded) = record(|| {
            observe(
                NativeCheckpointKind::VoidFormEndTurnRequest,
                &state,
                &catalog,
            );
            let inner = unrecorded(|| {
                observe(NativeCheckpointKind::AutoPostHookFinished, &state, &catalog);
                // A recorder opened inside the rehearsal is its own.
                record(|| observe(NativeCheckpointKind::AutoPostHookFinished, &state, &catalog)).1
            });
            assert_eq!(inner.len(), 1);
            observe(NativeCheckpointKind::AutoPostHookFinished, &state, &catalog);
        });
        let kinds: Vec<_> = recorded.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            [
                NativeCheckpointKind::VoidFormEndTurnRequest,
                NativeCheckpointKind::AutoPostHookFinished,
            ]
        );
        // Outside any recorder it is a plain call.
        assert_eq!(unrecorded(|| 7), 7);
        let ((), after) = record(|| {});
        assert!(after.is_empty());
    }
}
