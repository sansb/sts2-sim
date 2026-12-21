//! The deferred-choice hook-action queue (#3387): a choice begun inside a
//! listener of a deferred-choice `Hook` walk resolves in a queued
//! `GenericHookGameAction`, after the rest of the walk and of the enclosing
//! action.
//!
//! # Native
//!
//! v0.111.0, SHA-256 `9cb4f1ad…`. Six `Hook` walks give each listener its
//! own `HookPlayerChoiceContext` and await
//! `AssignTaskAndWaitForPauseOrCompletion` rather than the listener's task:
//! `<AfterDeath>d__28` `0x3cd984` (IL_008f, IL_00b6), `<AfterDiedToDoom>d__30`
//! `0x3cdb4c` (IL_007e, IL_0099), `<BeforeSideTurnStart>d__74` `0x3d39a8`
//! (IL_007e, IL_00a5), `<BeforeSideTurnEnd>d__80` `0x3d34f4` (IL_0093/00bd,
//! IL_01ab/01d8, IL_02c9/02f6; `WhenAll` IL_03a8), `<BeforeFlush>d__33`
//! `0x3d2acc` (IL_008f/00b3, IL_01a1/01c8; `WhenAll` IL_027a) and
//! `<AfterSideTurnEnd>d__81` `0x3d11c0` (IL_0093/00bd, `WhenAll` IL_016c;
//! IL_0219/0246, `WhenAll` IL_02f8). That await
//! (`<AssignTaskAndWaitForPauseOrCompletion>d__34` `0x3d62fc` IL_0053-0070)
//! is a `WhenAny` of the listener's task and the context's paused source.
//!
//! `HookPlayerChoiceContext/<SignalPlayerChoiceBegun>d__37` `0x3d64f4`, on a
//! listener's first choice: `GenerateHookAction` (IL_01b1-01ce), wait for the
//! listener's task to be assigned (IL_01de-0244), `SetChoiceContext`
//! (IL_025c-0263), and for the local player (IL_0268-0279)
//! `RequestEnqueueHookAction` (IL_0282-028e), release the paused source so the
//! walk moves on (IL_0293-0299), wait for the hook action to start
//! (`ExecutionStartedTask`, IL_029e-02f9), and only then
//! `PauseActionForPlayerChoice` (IL_02fe-0310). A later choice of the same
//! listener pauses its already-running hook action directly (IL_00e7-010b),
//! so it is sequential.
//!
//! `ActionQueueSynchronizer.RequestEnqueueHookAction` `0x1105b0` enqueues
//! locally (IL_00b7-00be, `EnqueueHookAction` `0x110840` IL_00e9-00f0), and
//! `ActionQueueSet.EnqueueWithoutSynchronizing` `0x10e970` stamps the next
//! action id (IL_0091-00a4) and appends it to the BACK of the owner's queue
//! (IL_02da-02e1). `GetReadyAction` `0x10ec90` takes the lowest-id front
//! action (IL_036d-041b), and `ActionExecutor/<ExecuteActions>d__28`
//! `0x3d4310` runs one action at a time: it awaits the running action
//! (IL_0143-0177), runs `CheckWinCondition` (IL_0334) and only then takes the
//! next ready action (IL_0472). `GenericHookGameAction/<ExecuteAction>d__`
//! `0x3d50d0` releases `ExecutionStarted` (IL_008d-0092) and awaits the
//! listener's task (IL_0098-009d).
//!
//! The option list is read once the hook action has started:
//! `CardSelectCmd/<FromCombatPile>d__20` `0x3e5e84` awaits the signal at
//! IL_00ae and reads `pile.Cards` at IL_0114-0141, and `<FromHand>d__28`
//! `0x3e7568` signals at IL_00b3 and reads the Hand at IL_010f-014c.
//!
//! So a choice begun inside a player action (a PlayCardAction or a potion's
//! action) resolves after the whole action has finished, in enqueue order,
//! and sees the piles as the action left them. A death during EndTurn (turn
//! end, enemy turn, turn start) is different: that flow is `CombatManager`'s
//! own, not a queued action, and nothing in it waits on the queue
//! (`FinishedExecutingActions` is awaited only by `<StartCombatInternal>d__98`
//! `0x3f71b0` and `RunReplay`). That is refused by name.
//!
//! v0.115.0 (SHA-256 `370a9fc5…f76d`) holds the player side's hook actions
//! instead of running them concurrently. `ActionQueueSynchronizer::
//! SetCombatState` `0x12be10` gains arm 4 `EndTurnPhaseOne` (`HoldHookActions`
//! IL_0432) and arm 5 `EndTurnPhaseOneFlush` (`ReleaseHookActions` IL_048f);
//! `GetReadyAction` `0x12a7a8` skips a held hook action (IL_028e).
//! `<AfterAllPlayersReadyToEndTurn>d__133` sets state 4 before the player's
//! end-turn walks, `<EndPlayerTurnPhaseOneInternal>d__136` `0x4630f0` passes
//! the state-5 release as `Hook.BeforeSideTurnEnd`'s callback after the last
//! listener is assigned (IL_046e/IL_047f), and `<BeforeSideTurnEnd>d__84`
//! `0x43b748` runs that callback before awaiting completions (IL_03a2). So a
//! player-side choice's hook action waits until the stage's listeners have
//! all reached their first choice, then runs in enqueue order before the
//! remaining listener tasks finish. `BeforeFlush` and every enemy-side walk
//! (state 6 `NotPlayPhase`, null callback) keep the concurrent behaviour.
//! Neither model is built: every end-turn hook-action choice still refuses
//! by name, here (`EndTurn deaths`) and in `puzzle::DeferredChoiceListener`.
//!
//! # Listeners that can begin a choice
//!
//! An override census of every `<Hook>d__N::MoveNext` body of the three walks
//! without a side-turn `WhenAll` finds one: `GremlinHorn/<AfterDeath>d__6`
//! `0x326170`, which awaits `GainEnergy` (IL_0062) and then
//! `CardPileCmd.Draw(choiceContext, Cards, Owner, false)` (IL_00d9) as its
//! tail (`leave` IL_0131). No AfterDiedToDoom, BeforeFlush or
//! BeforeSideTurnStart listener reaches a player choice. The side-turn walks'
//! choosing listeners stay under `puzzle::DeferredChoiceListener` (#3386),
//! which counts their unprompted selects with the same scope as the Horn's
//! Draw and refuses them by name under a named wall (#3485).
//!
//! # Model
//!
//! Gremlin Horn's Draw runs on the resumable Draw frame with
//! [`DrawCaller::GremlinHorn`] whenever Hellraiser or Stratagem is live. If
//! it suspends inside a player action, the Draw frame, its children and the
//! pending choice are detached into the state's transient queue
//! ([`HotState::queue_deferred_hook_draw`]) and the listener returns, so the
//! walk and the enclosing action run on. When the public transaction has
//! driven its frames back to its base, [`publish_queued`] re-attaches the
//! segment on top and publishes it as an ordinary parked Draw, whose
//! ActionReplay root is the public action. Answers resume its frames
//! directly. The queue itself is never serialized.
//!
//! A Hellraiser AutoPlay under the Draw keeps its card in Play while the
//! enclosing action finishes, because native routes a finishing card by
//! reference (`play::take_manual_play_instance`). The queued action pins the
//! Play pile to exactly those suspended cards, as it pins the Hand and Draw
//! piles its option lists read. A select command that resolves without a
//! prompt still signals natively, so Rust refuses it by name
//! ([`AUTO_RESOLVED_CHOICE`]).
//!
//! # A choice of the enclosing action (#3903)
//!
//! The enclosing action can pause on a choice of its own while a hook action
//! is queued behind it. The queued action sits at the back of the owner's
//! queue and the paused action at its front, so the game asks the action's
//! choice first and the hook action's after the action has finished. Native
//! witnesses: `fixtures/issue3822_native/horn_piece_club.json` and
//! `horn_club_piece.json` (the Horn's Seeker Strike choice is queued, then
//! Iron Club's Draw pauses the PlayCardAction; the game reports the
//! PlayCardAction in `GatheringPlayerChoice` first), and
//! `horn_after_answer.json` (the kill comes after the action's own answer).
//!
//! When that choice is a receipt-owned park (`engine::puzzle`), the parked
//! state does not hold the queue: `puzzle::park` drops it from the snapshot.
//! Every answer re-executes the action from its receipt, and the listener
//! queues its hook action again during that execution, in the same state,
//! so the queue is rebuilt rather than carried. A kill that comes after the
//! relic's answer queues its choice inside the re-execution the same way.
//! Once the last answer has finished the action, [`publish_queued`]
//! publishes the hook action on the same receipt.
//!
//! The option list is read when the hook action starts, so cards that left
//! the Hand or the Draw pile in between are no longer offered, and a choice
//! left with one option is taken without asking ([`moved_choice`]; native
//! witnesses `horn_seeker_short.json` and `horn_sculpting_moved.json`).
//!
//! A listener's first choice can also begin inside a receipt-owned Draw
//! nested in its own Draw, where Rust stack rather than frames lies between
//! them. That hook action runs on a re-run of the listener
//! ([`receipt_choice_in_listener`]).
//!
//! # Not modeled (each refuses by name)
//!
//! * **A queue that must cross the boundary** ([`SECOND_HOOK_ACTION`],
//!   [`BESIDE_A_CHOICE`]). A second hook action queued behind the first, or
//!   a FRAME-owned choice of the enclosing action resolving while a hook
//!   action waits, parks a state that still owns a continuation that is not
//!   on its stack. `CanonicalStateV2` has no carrier for a detached segment,
//!   and a frame-owned park is answered by resuming its frames, not by
//!   re-executing the action, so nothing rebuilds the queue. Carrying the
//!   queue would change the boundary format.
//! * **EndTurn deaths** ([`OUTSIDE_PLAYER_ACTION`]). The EndTurn flow is
//!   `CombatManager`'s own, and the hook action would run concurrently with
//!   it (see above).
//! * **A moved choice with nothing left to ask** ([`CHOICE_SOURCE_MOVED`]):
//!   a Stratagem pick whose Draw pile moved, and a Seeker Strike or
//!   Sculpting Strike choice whose every option has gone.
//!
//! [`DrawCaller::GremlinHorn`]: crate::hot::DrawCaller::GremlinHorn
//! [`HotState::queue_deferred_hook_draw`]: crate::hot::HotState::queue_deferred_hook_draw

use std::cell::Cell;

use crate::catalog::Catalog;
use crate::hot::{DrawCaller, HotState};

use super::{EngineRefusal, Event};

/// A choice from a Gremlin Horn Draw during EndTurn (see the module docs).
pub(crate) const OUTSIDE_PLAYER_ACTION: &str = "Gremlin Horn Draw choice outside a player action";
/// A choice from a Gremlin Horn Draw on the rootless legacy path, which
/// cannot publish the deferred Draw's ActionReplay root.
pub(crate) const WITHOUT_RECEIPT: &str =
    "Gremlin Horn Draw choice without an action replay receipt";
/// A second hook action queued behind the first.
pub(crate) const SECOND_HOOK_ACTION: &str = "second deferred hook action";
/// The enclosing action begins its own choice while a hook action is queued.
pub(crate) const BESIDE_A_CHOICE: &str = "choice beside a deferred hook action";
/// The enclosing action ends the combat while a hook action is queued.
pub(crate) const AT_COMBAT_END: &str = "deferred hook action at combat end";
/// The enclosing action requests Void Form's end of turn.
pub(crate) const BESIDE_VOID_FORM_END_TURN: &str =
    "deferred hook action beside a Void Form end-turn request";
/// The Hand or Draw pile changed between the choice beginning and the hook
/// action starting.
pub(crate) const CHOICE_SOURCE_MOVED: &str = "deferred hook action choice source moved";
/// A deferred choice whose option list has not been audited.
pub(crate) const UNAUDITED_CHOICE: &str = "unaudited deferred hook action choice";
/// A deferred choice above a suspended card play that is not a Hellraiser
/// AutoPlay of the Draw's own card (the only card play the Draw child
/// grammar nests, `play::rooted_draw_child_suffix_is_exact`).
pub(crate) const UNMODELED_CARD_PLAY: &str = "deferred hook action above an unmodeled card play";
/// The Play pile, once the enclosing action has finished, is not exactly the
/// queued hook action's own suspended card plays as they were when its
/// choice began.
///
/// Native keeps a suspended AutoPlayed card in Play while the enclosing
/// action finishes, and routes the enclosing card by reference
/// (`play::take_manual_play_instance`). Anything else touching Play in
/// between is not audited.
pub(crate) const PLAY_PILE_MOVED: &str = "deferred hook action Play pile moved";
/// A select command inside the listener that resolved without a prompt.
///
/// Native signals the listener's context before reading the pile and before
/// deciding whether a prompt is needed: `CardSelectCmd/<FromCombatPile>d__20`
/// RVA `0x3e5e84` signals at IL_00a2-00ae, reads `pile.Cards` at
/// IL_010c-013b and auto-takes at IL_0140-017c; `<FromHand>d__28` RVA
/// `0x3e7568` signals at IL_00a7-00b3, reads at IL_010d-014c and auto-takes
/// at IL_0152-018d. Only `IsEnding`/`IsOverOrEnding` (IL_0036) or a set
/// `Selector` (IL_0077-007c / IL_007c-0081) skips the signal. So even an
/// auto-resolved selection queues the rest of the listener as a hook
/// action, behind the enclosing action. Rust resolves it inline, so it
/// refuses.
pub(crate) const AUTO_RESOLVED_CHOICE: &str =
    "deferred hook action choice resolved without a prompt";

/// Which kind of public transaction is running (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActionScope {
    /// No replay-capable transaction (the legacy path or a bare test call).
    Rootless,
    /// A PlayCardAction or a potion's action, or a Select resuming one.
    PlayerAction,
    /// EndTurn, or a Select resuming one.
    OtherAction,
}

thread_local! {
    static SCOPE: Cell<ActionScope> = const { Cell::new(ActionScope::Rootless) };
}

/// The running transaction's scope, restored on drop.
pub(crate) struct ScopeGuard(ActionScope);

impl ScopeGuard {
    pub(crate) fn enter(scope: ActionScope) -> Self {
        Self(SCOPE.with(|cell| cell.replace(scope)))
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SCOPE.with(|cell| cell.set(self.0));
    }
}

fn scope() -> ActionScope {
    SCOPE.with(Cell::get)
}

thread_local! {
    /// Select commands that signalled the innermost unsignalled
    /// deferred-choice listener without prompting (`None`: no such listener
    /// is running). See [`AUTO_RESOLVED_CHOICE`].
    static UNPROMPTED_SIGNALS: Cell<Option<u32>> = const { Cell::new(None) };
}

/// A deferred-choice listener that has not yet signalled its context, for
/// the duration of its Draw (#3387), or of a side-turn / death walk's
/// listeners (`puzzle::DeferredChoiceListener`, #3485). Nested listeners (a
/// death inside the Draw runs its own `AfterDeath` walk, and so its own
/// context) save and restore the outer count.
pub(crate) struct UnsignaledListener(Option<u32>);

impl UnsignaledListener {
    /// Count the unprompted selects of a listener whose deferral Rust does
    /// not model.
    pub(crate) fn enter() -> Self {
        Self(UNPROMPTED_SIGNALS.with(|cell| cell.replace(Some(0))))
    }

    /// A listener whose later peers are proven to commute with a choice and
    /// its continuation (`puzzle::DeferredChoiceListener::enter(None)`):
    /// resolving inline is exact, so its selects are not counted, and they
    /// are not charged to an enclosing listener either (the choice signals
    /// this listener's own context).
    pub(crate) fn exempt() -> Self {
        Self(UNPROMPTED_SIGNALS.with(|cell| cell.replace(None)))
    }

    pub(crate) fn unprompted_signals(&self) -> u32 {
        UNPROMPTED_SIGNALS.with(Cell::get).unwrap_or(0)
    }
}

impl Drop for UnsignaledListener {
    fn drop(&mut self) {
        UNPROMPTED_SIGNALS.with(|cell| cell.set(self.0));
    }
}

/// Record that a native `CardSelectCmd` has just resolved without a prompt
/// on the running listener's context (#3387, [`AUTO_RESOLVED_CHOICE`]).
/// Callers are the Rust arms that take the option list directly:
/// `draw::stratagem_after_shuffle`, Seeker Strike's short-list arm, and
/// `selection::execute`'s auto-take. Each passes whether native would
/// signal at all: the combat is not ending, and no `Selector` is set.
/// Outside a counted deferred-choice listener this is a no-op.
pub(crate) fn note_unprompted_select(signals: bool) {
    if signals {
        UNPROMPTED_SIGNALS.with(|cell| {
            if let Some(count) = cell.get() {
                cell.set(Some(count.saturating_add(1)));
            }
        });
    }
}

/// The unprompted selects the innermost counted listener has resolved so far
/// (0 when no counted listener is running).
pub(crate) fn unprompted_selects_counted() -> u32 {
    UNPROMPTED_SIGNALS.with(Cell::get).unwrap_or(0)
}

/// The innermost counted listener has become its own running hook action
/// (its first prompt was asked in native order,
/// `puzzle::side_end_deferral_started`): a later select pauses that action
/// directly (`HookPlayerChoiceContext/<SignalPlayerChoiceBegun>d__37` RVA
/// `0x3d64f4` IL_00e7-010b, v0.111.0), so it is sequential and no longer
/// counted.
pub(crate) fn stop_counting_unprompted_selects() {
    UNPROMPTED_SIGNALS.with(|cell| cell.set(None));
}

/// The scope of a replay-capable transaction applying `action`, on a state
/// whose ActionReplay root (if any) names `root`: a Play or a UsePotion is a
/// queued player action, and so is a Select that resumes one. Everything
/// else is EndTurn's.
pub(crate) fn scope_for(
    action: &super::Action,
    root: Option<crate::hot::ActionReplayRootAction>,
) -> ActionScope {
    use crate::hot::ActionReplayRootAction;
    match (action, root) {
        (super::Action::Play { .. } | super::Action::UsePotion { .. }, _)
        | (
            super::Action::Select { .. },
            Some(ActionReplayRootAction::Play { .. } | ActionReplayRootAction::UsePotion { .. }),
        ) => ActionScope::PlayerAction,
        _ => ActionScope::OtherAction,
    }
}

/// Whether the deferred choice's option list was audited: native reads it
/// only once the hook action has started, from a pile [`publish_queued`]
/// pins (the Hand and the Draw pile, with each card's instance state).
///
/// * Stratagem's `AfterShuffle` selection: `StratagemPower/<AfterShuffle>d__4`
///   RVA `0x34688c` awaits `CardSelectCmd.FromCombatPile` over the owner's
///   Draw pile (IL_0045-0078), which reads `pile.Cards` only after the
///   signal (`<FromCombatPile>d__20` `0x3e5e84` IL_00ae, then
///   IL_010c-013b).
/// * A Hellraiser-AutoPlayed Seeker Strike's selection:
///   `SeekerStrike/<OnPlay>d__5::MoveNext` RVA `0x3b9754` shuffles the Draw
///   pile's cards with `CombatCardSelection` into `cardOptions`
///   (IL_00ed-0138), BEFORE the signal, and awaits
///   `FromCombatPile(Draw, filter: cardOptions.Contains)` (IL_013d-0172). The
///   RNG is spent in the listener's prefix in both engines. Once the hook
///   action starts, the options are the live Draw pile filtered by the
///   short list, and the answer moves the pick into the Hand (whose cap
///   reads the Hand).
/// * A Hellraiser-AutoPlayed Sculpting Strike's selection:
///   `SculptingStrike/<OnPlay>d__7::MoveNext` RVA `0x3b8cec` awaits
///   `FromHand` with its Ethereal filter (IL_00de-0115). `<FromHand>d__28`
///   `0x3e7568` signals at IL_00b3 and reads the Hand at IL_010d-014c. The
///   filter reads the card's local keywords (instance state).
///
/// Hellraiser passes the walk's context to the AutoPlay:
/// `HellraiserPower/<AfterCardDrawnEarly>d__7::MoveNext` RVA `0x33c1a8`
/// calls `CardCmd.AutoPlay(choiceContext, card, …)` at IL_011e-012e. So a
/// Strike's selection signals the Horn listener's context.
fn deferred_choice_is_audited(state: &HotState, catalog: &Catalog) -> bool {
    use crate::hot::{CardPlaySource, PendingSelectionKind};
    use crate::ids::CardId;
    let Some(pending) = state.pending.as_deref() else {
        return false;
    };
    if pending.stratagem_draw_record(&state.frames).is_some() {
        return true;
    }
    state
        .pending_card_play(pending)
        .and_then(|(play, card)| Some((play, catalog.spec(card.atom)?)))
        .is_some_and(|(play, spec)| {
            play.source == CardPlaySource::Hellraiser
                && play.pending_choice
                && matches!(
                    (spec.identity.id, play.selection_kind),
                    (
                        CardId::SeekerStrike,
                        Some(PendingSelectionKind::SeekerStrike)
                    ) | (CardId::SculptingStrike, Some(PendingSelectionKind::Program))
                )
        })
}

/// Whether every card play in the suspended segment above `depth` is a
/// Hellraiser AutoPlay: the one card play the Draw child grammar nests.
/// Native leaves that card in the Play pile while the enclosing action
/// finishes.
fn segment_card_plays_are_hellraiser(state: &HotState, depth: usize) -> bool {
    state.frames.as_slice()[depth..]
        .iter()
        .all(|frame| match *frame {
            crate::frame::Frame::CardPlay { record } => state
                .frames
                .card_play(record)
                .is_some_and(|play| play.source == crate::hot::CardPlaySource::Hellraiser),
            _ => true,
        })
}

/// The re-run of a listener did not reach the state its hook action began in.
pub(crate) const LISTENER_RERUN_DIVERGED: &str = "deferred hook action listener re-run diverged";

/// The hook action a listener re-run is to start.
struct HookRun {
    /// The listener's state at its first choice.
    expect: HotState,
    /// The state the hook action starts in: the finished action's state
    /// with the listener's frames and choice re-attached.
    replace: HotState,
    /// The answer the game takes without asking, if any.
    auto: Option<crate::hot::ActionReplayAnswer>,
    /// Length of the event list when the re-run began.
    events: usize,
    /// How many listener Draws were running when the hook action started.
    started: Option<u32>,
}

thread_local! {
    /// How many deferred-choice listener Draws are running.
    static LISTENERS: Cell<u32> = const { Cell::new(0) };
    /// The state a receipt-owned Draw inside the listener suspended in, on
    /// the pass that only queues the hook action.
    static FIRST_CHOICE: std::cell::RefCell<Option<HotState>> =
        const { std::cell::RefCell::new(None) };
    static HOOK_RUN: std::cell::RefCell<Option<HookRun>> = const { std::cell::RefCell::new(None) };
    /// The restart states of the hook action [`publish_queued`] has just
    /// published ([`take_published_restart`]).
    static PUBLISHED_RESTART: std::cell::RefCell<Option<(HotState, HotState)>> =
        const { std::cell::RefCell::new(None) };
}

struct ListenerGuard(());

impl ListenerGuard {
    fn enter() -> Self {
        LISTENERS.with(|running| running.set(running.get().saturating_add(1)));
        Self(())
    }
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        LISTENERS.with(|running| running.set(running.get().saturating_sub(1)));
    }
}

struct HookRunGuard(Option<HookRun>);

impl HookRunGuard {
    fn arm(run: HookRun) -> Self {
        Self(HOOK_RUN.with(|slot| slot.borrow_mut().replace(run)))
    }

    fn started(&self) -> bool {
        HOOK_RUN.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|run| run.started.is_some())
        })
    }
}

impl Drop for HookRunGuard {
    fn drop(&mut self) {
        HOOK_RUN.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

/// A choice a receipt-owned Draw has suspended on (#3903): if it is the
/// first choice of a running deferred-choice listener, it starts that
/// listener's hook action instead of being answered in place.
///
/// # Native
///
/// A Draw issued inside the listener's own command runs on the listener's
/// `HookPlayerChoiceContext`, whatever issues it. Hellraiser passes the
/// Draw's context to the Strike it AutoPlays
/// (`HellraiserPower/<AfterCardDrawnEarly>d__7` RVA `0x33c1a8` IL_011e-012e,
/// v0.111.0, SHA-256 `9cb4f1ad…`); that card's wrapper passes it to
/// `Hook.AfterCardPlayed` (`CardModel/<OnPlayWrapper>d__339` RVA `0x31b8d0`
/// IL_0874); and that walk hands it to each listener
/// (`Hook/<AfterCardPlayed>d__16` RVA `0x3ccbf4` IL_004d-0070). So Iron
/// Club's `CardPileCmd.Draw(choiceContext, 1, Owner, false)`
/// (`IronClub/<AfterCardPlayed>d__19` RVA `0x326f78` IL_0083-0095) and the
/// Strike it draws are on it too. The first choice begun there moves the
/// WHOLE rest of the listener into the queued hook action (the module
/// docs): the AutoPlayed card's own remainder, the rest of the Strike's
/// `AfterCardPlayed` walk, its routing, and the rest of the listener's
/// Draw, all after the enclosing action. Native witness:
/// `fixtures/issue3822_native/horn_club_nested.json`.
///
/// # Model
///
/// That remainder is Rust stack between the listener's Draw frame and the
/// receipt-owned Draw, so no frame carries it.
///
/// * **Queueing.** With no hook action started, the choice unwinds to the
///   listener ([`deferred_listener_draw`]) with the state it suspended in.
///   The listener detaches its frames and the choice into the queue, as it
///   does for a frame-owned choice, and the action runs on. The published
///   park holds a receipt-owned Draw, so its answers re-execute the action
///   from its receipt.
/// * **Running.** Once the action has finished and an answer is at hand (a
///   tape answer, or the one option the game takes unasked),
///   [`run_started`] re-runs the listener's Draw from the state it was
///   issued in. When the re-run reaches the same first choice, in the same
///   state, that state is replaced by the finished action's state with the
///   listener's frames re-attached, and the choice is answered in place.
///   The listener's Rust stack then runs on as the hook action: the locals
///   it holds are the locals the native continuation holds, and the state
///   it reads is the one the enclosing action left. The enclosing plays
///   are not on the stack, as they are not in the game by then
///   (`ActionExecutor/<ExecuteActions>d__28` RVA `0x3d4310` awaits the
///   running action, IL_0143-0177, before it takes the next ready one,
///   IL_0472).
///
/// The re-run is exact or refused: a re-run that does not reach the
/// recorded first-choice state refuses by name
/// ([`LISTENER_RERUN_DIVERGED`]).
pub(crate) fn receipt_choice_in_listener(
    state: &mut HotState,
    events: &mut Vec<Event>,
) -> Result<Option<crate::hot::ActionReplayAnswer>, EngineRefusal> {
    let listeners = LISTENERS.with(Cell::get);
    if listeners == 0 {
        return Ok(None);
    }
    if state.fanouts.hook_action_is_running() {
        // A later choice of the running hook action is sequential in it. A
        // listener nested inside it would queue a hook action of its own.
        let nested = HOOK_RUN.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|run| run.started)
                .is_some_and(|level| listeners > level)
        });
        return if nested {
            Err(EngineRefusal::PowerOrderNotModeled(SECOND_HOOK_ACTION))
        } else {
            Ok(None)
        };
    }
    HOOK_RUN.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(run) = slot.as_mut() else {
            #[cfg(test)]
            hit(|hits| hits.receipt_choices_queued += 1);
            FIRST_CHOICE.with(|first| *first.borrow_mut() = Some(state.clone()));
            return Err(EngineRefusal::MalformedArgs(super::puzzle::PARK_SITE));
        };
        if run.expect != *state {
            return Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED));
        }
        *state = run.replace.clone();
        // The re-run's events up to here were the first pass's.
        events.truncate(run.events);
        run.started = Some(listeners);
        // Later selects of the listener are sequential in its running hook
        // action (`<SignalPlayerChoiceBegun>d__37` RVA `0x3d64f4`
        // IL_00e7-010b).
        UNPROMPTED_SIGNALS.with(|cell| cell.set(None));
        #[cfg(test)]
        hit(|hits| hits.hook_actions_started += 1);
        Ok(run.auto)
    })
}

/// Run the published hook action whose first choice began inside a
/// receipt-owned Draw ([`receipt_choice_in_listener`]): `next` is the
/// finished action's state with the choice published, `restart` the
/// listener's entry and first-choice states. On return `next` is the state
/// the hook action stopped in: finished, or pending a later frame-owned
/// choice. A later receipt-owned choice unwinds as a park.
pub(crate) fn run_started(
    next: &mut HotState,
    restart: (HotState, HotState),
    auto: Option<crate::hot::ActionReplayAnswer>,
    catalog: &Catalog,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let (mut listener, expect) = restart;
    let mut replace = next.clone();
    replace.fanouts.set_hook_action_running(true);
    let run = HookRunGuard::arm(HookRun {
        expect,
        replace,
        auto,
        events: events.len(),
        started: None,
    });
    let outcome = listener_draw(
        &mut listener,
        catalog,
        1,
        DrawCaller::GremlinHorn,
        events,
        true,
    );
    let started = run.started();
    drop(run);
    outcome?;
    if !started {
        return Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED));
    }
    listener.fanouts.set_hook_action_running(false);
    *next = listener;
    Ok(())
}

/// Issue one deferred-choice listener's `CardPileCmd.Draw` of `n` cards on
/// the resumable frame (#3387). If it completes, the listener continues; if
/// it begins a choice, the choice is queued as a hook action and the
/// listener returns (see the module docs). A select command that resolves
/// without a prompt still signals natively, so it refuses
/// ([`AUTO_RESOLVED_CHOICE`]).
pub(crate) fn deferred_listener_draw(
    state: &mut HotState,
    catalog: &Catalog,
    n: usize,
    caller: DrawCaller,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    listener_draw(state, catalog, n, caller, events, false)
}

/// [`deferred_listener_draw`], or (`rerun`) the same Draw re-run to start
/// its hook action ([`run_started`]).
fn listener_draw(
    state: &mut HotState,
    catalog: &Catalog,
    n: usize,
    caller: DrawCaller,
    events: &mut Vec<Event>,
    rerun: bool,
) -> Result<(), EngineRefusal> {
    if caller != DrawCaller::GremlinHorn {
        return Err(EngineRefusal::ContinuationNotModeled);
    }
    let depth = state.frames.len();
    let word_base = state.frames.word_len();
    let entry = state.clone();
    let running = ListenerGuard::enter();
    let listener = UnsignaledListener::enter();
    let outcome = super::draw::draw_cards_for_potion(state, catalog, n, caller, events);
    let first_choice = FIRST_CHOICE.with(|first| first.borrow_mut().take());
    drop(running);
    if rerun {
        // The hook action ran on this stack, or parked, or the re-run
        // diverged ([`run_started`] tells which).
        return match (outcome, first_choice) {
            (_, Some(_)) => Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED)),
            (outcome, None) => outcome.map(|_| ()),
        };
    }
    let (drawn, receipt_owned) = match (outcome, first_choice) {
        (Err(EngineRefusal::MalformedArgs(site)), Some(suspended))
            if site == super::puzzle::PARK_SITE =>
        {
            *state = suspended;
            (super::draw::PotionDrawResult::Suspended, true)
        }
        // A first choice that something swallowed or rewrote.
        (_, Some(_)) => return Err(EngineRefusal::ContinuationNotModeled),
        (outcome, None) => (outcome?, false),
    };
    if listener.unprompted_signals() > 0 {
        return Err(EngineRefusal::PowerOrderNotModeled(AUTO_RESOLVED_CHOICE));
    }
    drop(listener);
    match drawn {
        super::draw::PotionDrawResult::Complete => return Ok(()),
        super::draw::PotionDrawResult::Suspended => {}
    }
    if state.pending.is_none() || state.frames.len() <= depth {
        return Err(EngineRefusal::ContinuationNotModeled);
    }
    match scope() {
        ActionScope::PlayerAction => {}
        ActionScope::OtherAction => {
            return Err(EngineRefusal::PowerOrderNotModeled(OUTSIDE_PLAYER_ACTION));
        }
        ActionScope::Rootless => return Err(EngineRefusal::PowerOrderNotModeled(WITHOUT_RECEIPT)),
    }
    // A second hook action behind a queued one, or one a listener nested in
    // a running hook action would queue (#3903).
    if state.fanouts.deferred_hook_action_is_queued() || state.fanouts.hook_action_is_running() {
        return Err(EngineRefusal::PowerOrderNotModeled(SECOND_HOOK_ACTION));
    }
    if !deferred_choice_is_audited(state, catalog) {
        return Err(EngineRefusal::PowerOrderNotModeled(UNAUDITED_CHOICE));
    }
    if !segment_card_plays_are_hellraiser(state, depth) {
        return Err(EngineRefusal::PowerOrderNotModeled(UNMODELED_CARD_PLAY));
    }
    #[cfg(test)]
    hit(|hits| hits.queued += 1);
    state
        .queue_deferred_hook_draw(depth, word_base, receipt_owned.then_some(entry))
        .ok_or(EngineRefusal::ContinuationNotModeled)
}

/// What [`publish_queued`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Published {
    /// No hook action was queued.
    Nothing,
    /// The hook action's choice is the state's pending choice.
    Parked,
    /// As `Parked`, and the Hand or the Draw pile moved since the choice
    /// began: the caller re-reads the option list ([`moved_choice`]).
    Moved,
}

/// Publish the queued hook action once the public transaction's own frames
/// have drained to its base (#3387): the executor's next ready action.
pub(crate) fn publish_queued(state: &mut HotState) -> Result<Published, EngineRefusal> {
    if !state.fanouts.deferred_hook_action_is_queued() {
        return Ok(Published::Nothing);
    }
    // The action's own choice resolves first, with the hook action still
    // queued behind it: that queue would have to cross the boundary.
    if state.pending.is_some() {
        return Err(EngineRefusal::PowerOrderNotModeled(BESIDE_A_CHOICE));
    }
    if !(state.frames.is_empty()
        || matches!(
            state.frames.as_slice(),
            [crate::frame::Frame::ActionReplay { .. }]
        ))
    {
        return Err(EngineRefusal::ContinuationNotModeled);
    }
    // `CheckWinCondition` (`0x3d4310` IL_0334) runs before the next ready
    // action is taken; what an ending combat does with a queued hook action
    // is not modeled.
    if state.history.over {
        return Err(EngineRefusal::PowerOrderNotModeled(AT_COMBAT_END));
    }
    if state.fanouts.void_form_end_turn_requested() {
        return Err(EngineRefusal::PowerOrderNotModeled(
            BESIDE_VOID_FORM_END_TURN,
        ));
    }
    let moved = !state.deferred_hook_choice_piles_are_unmoved();
    if !state.deferred_hook_play_pile_is_the_segments() {
        return Err(EngineRefusal::PowerOrderNotModeled(PLAY_PILE_MOVED));
    }
    let restart = match state.deferred_hook_listener_restart() {
        None => None,
        // The finished action's stack is not the bottom of the one the
        // listener's Draw was issued on: there is nothing to re-run it on.
        Some(None) => return Err(EngineRefusal::ContinuationNotModeled),
        Some(restart) => restart,
    };
    state
        .publish_deferred_hook_draw()
        .ok_or(EngineRefusal::ContinuationNotModeled)?;
    PUBLISHED_RESTART.with(|slot| *slot.borrow_mut() = restart);
    #[cfg(test)]
    hit(|hits| hits.published += 1);
    if !moved {
        return Ok(Published::Parked);
    }
    moved_choice(state)
}

/// The published hook action's choice when the Hand or the Draw pile moved
/// between the choice beginning and the hook action starting (#3903).
///
/// The game reads the option list only once the hook action has started
/// (the module docs): `CardSelectCmd/<FromCombatPile>d__20` RVA `0x3e5e84`
/// (v0.111.0, SHA-256 `9cb4f1ad…`) reads `pile.Cards` through its filter at
/// IL_010c-013b, after the signal's await (IL_00ae-0106). It returns nothing
/// for an empty list (IL_0140-0155), takes the whole list without asking
/// when it holds no more than `MinSelect` cards and no manual confirmation
/// is required (IL_015a-017c), and asks otherwise. `<FromHand>d__28` RVA
/// `0x3e7568` has the same three arms (IL_010d-014c, IL_0152-018d).
///
/// * **Seeker Strike.** Its filter is the short list it shuffled before the
///   signal (`SeekerStrike/<OnPlay>d__5` RVA `0x3b9754` IL_00ed-0172), so the
///   options are the short-listed cards the Draw pile still holds, and the
///   record is narrowed to them here.
/// * **Sculpting Strike.** `FromHand` over the live Hand
///   (`SculptingStrike/<OnPlay>d__7` RVA `0x3b8cec` IL_00de-0115); this
///   crate derives that option list from the live Hand at every read.
/// * **Stratagem** is refused by name: its moved reshuffle pick has no
///   native witness.
///
/// The caller (`engine::apply_action_into_replay`) then counts the legal
/// answers: two or more are asked for, one is taken unasked (`MinSelect` is
/// 1 for both cards), and none is refused by name, because the play would
/// resume with no pick, which no frame cursor carries.
fn moved_choice(state: &mut HotState) -> Result<Published, EngineRefusal> {
    let moved = EngineRefusal::PowerOrderNotModeled(CHOICE_SOURCE_MOVED);
    let Some(pending) = state.pending.as_deref() else {
        return Err(EngineRefusal::ContinuationNotModeled);
    };
    if pending.stratagem_draw_record(&state.frames).is_some() {
        return Err(moved);
    }
    if state.narrow_deferred_seeker_short_list().is_some() {
        #[cfg(test)]
        hit(|hits| hits.narrowed += 1);
    }
    Ok(Published::Moved)
}

/// The listener's entry and first-choice states for the hook action
/// [`publish_queued`] has just published, when its first choice began
/// inside a receipt-owned Draw ([`run_started`]).
pub(crate) fn take_published_restart() -> Option<(HotState, HotState)> {
    PUBLISHED_RESTART.with(|slot| slot.borrow_mut().take())
}

/// The refusal for a moved choice with no option left ([`moved_choice`]).
pub(crate) fn moved_choice_is_empty() -> EngineRefusal {
    EngineRefusal::PowerOrderNotModeled(CHOICE_SOURCE_MOVED)
}

/// Record a moved choice taken without asking (#2700 branch witness).
#[cfg(test)]
pub(crate) fn note_auto_take() {
    hit(|hits| hits.auto_taken += 1);
}

/// Test-only branch witnesses (#2700).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BranchHits {
    /// Choices queued as a deferred hook action.
    pub queued: u32,
    /// Queued hook actions published at the end of their transaction.
    pub published: u32,
    /// Published Seeker Strike choices whose short list was re-read.
    pub narrowed: u32,
    /// Published moved choices left with one option, taken unasked.
    pub auto_taken: u32,
    /// First choices of a listener that began inside a receipt-owned Draw
    /// and unwound to the listener to be queued.
    pub receipt_choices_queued: u32,
    /// Hook actions started on their listener's re-run stack.
    pub hook_actions_started: u32,
}

#[cfg(test)]
thread_local! {
    static BRANCH_HITS: Cell<BranchHits> = const {
        Cell::new(BranchHits {
            queued: 0,
            published: 0,
            narrowed: 0,
            auto_taken: 0,
            receipt_choices_queued: 0,
            hook_actions_started: 0,
        })
    };
}

#[cfg(test)]
pub(crate) fn take_branch_hits() -> BranchHits {
    BRANCH_HITS.with(|hits| hits.replace(BranchHits::default()))
}

#[cfg(test)]
fn hit(update: impl FnOnce(&mut BranchHits)) {
    BRANCH_HITS.with(|hits| {
        let mut value = hits.get();
        update(&mut value);
        hits.set(value);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::HotBoundary;
    use crate::catalog::{CardAtom, CardIdentity, CatalogBuilder};
    use crate::engine::admission::{PHASE_ORDINARY_ACTIONS, admit};
    use crate::engine::{Action, SelectionRef, apply_action, legal_actions};
    use crate::hot::{CARD_FLAG_DEFAULT_PHYSICAL_STATE, HotCard, HotMonster, PileId};
    use crate::ids::CardId;
    use crate::ids::{MonsterKind, PowerId, RelicId};
    use crate::powers::SlotWire;

    fn card(uid: u32, atom: CardAtom) -> HotCard {
        HotCard {
            uid,
            atom,
            flags: CARD_FLAG_DEFAULT_PHYSICAL_STATE,
        }
    }

    /// Canonical round trip plus admission: every published state must load.
    fn cold(state: &HotState, catalog: &Catalog) -> (HotState, Catalog) {
        let wire = HotBoundary::try_to_canonical(state, catalog).unwrap();
        let loaded_catalog = HotBoundary::catalog_from_canonical(&wire).unwrap();
        let loaded = HotBoundary::from_canonical(&wire, &loaded_catalog).unwrap();
        assert_eq!(
            HotBoundary::try_to_canonical(&loaded, &loaded_catalog).unwrap(),
            wire
        );
        assert_eq!(admit(&wire, &loaded, &loaded_catalog), Ok(()));
        (loaded, loaded_catalog)
    }

    /// Drive every legal answer from `parked` to a state with no pending
    /// choice, round-tripping and admitting every parked state on the way.
    fn every_answer_to_terminal(parked: &HotState, catalog: &Catalog) -> (Vec<HotState>, usize) {
        let mut work = vec![parked.clone()];
        let mut terminals = Vec::new();
        let mut visited = 0;
        while let Some(state) = work.pop() {
            visited += 1;
            assert!(visited < 10_000, "unbounded answer tree");
            let (loaded, loaded_catalog) = cold(&state, catalog);
            assert_eq!(loaded, state);
            let actions = legal_actions(&loaded, &loaded_catalog);
            assert!(!actions.is_empty());
            for action in actions {
                let next = apply_action(&loaded, &loaded_catalog, &action)
                    .unwrap_or_else(|error| panic!("{action:?}: {error:?}"))
                    .state;
                if next.pending.is_some() {
                    work.push(next);
                } else {
                    assert!(next.frames.is_empty());
                    cold(&next, catalog);
                    terminals.push(next);
                }
            }
        }
        (terminals, visited)
    }

    struct Fixture {
        state: HotState,
        catalog: Catalog,
        atoms: Vec<CardAtom>,
    }

    /// A Toadpole fight holding Gremlin Horn (and `extra` relics), with one
    /// Toadpole per `hps` entry (uids and slots in roster order) and `cards`
    /// interned in order.
    fn fixture(cards: &[CardId], extra: &[RelicId], hps: &[i32]) -> Fixture {
        let mut builder = CatalogBuilder::new();
        let atoms = cards
            .iter()
            .map(|id| {
                builder
                    .intern_reachable(CardIdentity {
                        id: *id,
                        upgrade: 0,
                        enchantment: None,
                    })
                    .unwrap()
            })
            .collect();
        builder.intern_monster(MonsterKind::Toadpole).unwrap();
        let mut relics = vec![RelicId::RelicGremlinHorn];
        relics.extend_from_slice(extra);
        builder.set_relics_ordered(&relics, false).unwrap();
        let catalog = builder.build();
        let mut state = HotState::at_defaults();
        state.hp = 50;
        state.max_hp = 50;
        state.energy = 3;
        state.player_phase = PHASE_ORDINARY_ACTIONS;
        state.next_card_uid = 20;
        state.exact_piles = true;
        state.fanouts.set_gremlin_horn_owned(true);
        for stream in [
            crate::hot::RngStream::Rng,
            crate::hot::RngStream::Sel,
            crate::hot::RngStream::Targets,
        ] {
            state.rng.set(
                stream,
                crate::hot::RngStreamState {
                    words: [1, 2, 3, 4],
                    counter: 0,
                },
            );
        }
        let monsters = hps
            .iter()
            .enumerate()
            .map(|(index, &hp)| {
                let mut monster = HotMonster::new(MonsterKind::Toadpole, hp);
                monster.max_hp = hp;
                monster.uid = index as u32;
                monster.slot = index as i32;
                monster
            })
            .collect();
        state.monsters = std::sync::Arc::new(monsters);
        Fixture {
            state,
            catalog,
            atoms,
        }
    }

    fn push(fixture: &mut Fixture, pile: PileId, cards: impl IntoIterator<Item = HotCard>) {
        let cards: Vec<HotCard> = cards.into_iter().collect();
        for card in &cards {
            if card.uid != crate::hot::LEGACY_CARD_UID {
                fixture.state.next_card_uid =
                    fixture.state.next_card_uid.max(card.uid.saturating_add(1));
            }
        }
        fixture.state.piles.get_mut(pile).make_mut().extend(cards);
    }

    const STRIKE_THE_WEAK_TOADPOLE: Action = Action::Play {
        uid: 1,
        target: Some(0),
        selection: SelectionRef::NONE,
    };

    /// Strike (6) in Hand kills a 5-HP Toadpole beside a 1,000-HP one; the
    /// Draw pile is empty and five Defends sit in the Discard pile, so the
    /// Horn's one-card Draw reshuffles five cards against Stratagem 2.
    fn stratagem_kill() -> Fixture {
        let mut fixture = fixture(
            &[CardId::StrikeIronclad, CardId::DefendIronclad],
            &[],
            &[5, 1_000],
        );
        let (strike, defend) = (fixture.atoms[0], fixture.atoms[1]);
        fixture
            .state
            .powers
            .set(PowerId::Stratagem, SlotWire::Int, 2);
        push(&mut fixture, PileId::Hand, [card(1, strike)]);
        push(
            &mut fixture,
            PileId::Discard,
            (2..7).map(|uid| card(uid, defend)),
        );
        fixture
    }

    /// The published hook action's Draw record, asserting its stack shape.
    fn published_horn_draw(parked: &HotState) -> crate::hot::DrawRecord {
        assert!(parked.pending.is_some());
        assert!(!parked.fanouts.deferred_hook_action_is_queued());
        let [
            crate::frame::Frame::ActionReplay { .. },
            crate::frame::Frame::Draw { record },
            ..,
        ] = parked.frames.as_slice()
        else {
            panic!("{:#?}", parked.frames);
        };
        let draw = parked.frames.draw(*record).unwrap().to_owned();
        assert_eq!(draw.caller, DrawCaller::GremlinHorn);
        assert_eq!(draw.requested, 1);
        draw
    }

    /// #3387 AfterDeath witness, Stratagem: the Horn's Draw reshuffles and
    /// Stratagem's selection begins inside the AfterDeath listener. Native
    /// queues the rest of the Draw as a hook action, so the Strike's play
    /// finishes BEFORE the choice appears; the parked document is an ordinary
    /// Draw rooted at the Play, and every answer then finishes the Draw once.
    #[test]
    fn stratagem_choice_in_a_horn_draw_waits_for_the_play_to_finish() {
        let fixture = stratagem_kill();
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        assert!(catalog.requires_action_replay());
        take_branch_hits();
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(
            take_branch_hits(),
            BranchHits {
                queued: 1,
                published: 1,
                ..BranchHits::default()
            }
        );
        let draw = published_horn_draw(&parked);
        assert_eq!(draw.completed, 0);
        assert!(
            parked
                .pending
                .as_deref()
                .unwrap()
                .stratagem_draw_record(&parked.frames)
                .is_some()
        );
        // The ordering witness: the enclosing play finished first.
        assert_eq!(parked.history.card_plays_finished_combat, 1);
        assert!(
            parked
                .piles
                .get(PileId::Discard)
                .as_slice()
                .iter()
                .any(|card| card.uid == 1),
            "the Strike reached the Discard pile before the choice"
        );
        assert!(parked.monsters[0].hp <= 0);
        // GainEnergy (IL_0062) ran in the listener's prefix.
        assert_eq!(parked.energy, state.energy - 1 + 1);
        assert_eq!(parked.piles.get(PileId::Draw).len(), 5);
        // Boundary round trip of the parked hook action.
        cold(&parked, &catalog);

        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!(visited, 1);
        assert_eq!(terminals.len(), 20); // P(5, 2) ordered picks.
        let mut hands = std::collections::BTreeSet::new();
        for terminal in &terminals {
            // Two picked by Stratagem, then the Horn's one card.
            assert_eq!(terminal.piles.get(PileId::Hand).len(), 3);
            assert_eq!(terminal.cards_drawn_combat, 1);
            assert_eq!(terminal.history.card_plays_finished_combat, 1);
            assert_eq!(terminal.energy, state.energy);
            assert!(terminal.frames.is_empty());
            hands.insert(
                terminal
                    .piles
                    .get(PileId::Hand)
                    .as_slice()
                    .iter()
                    .map(|card| card.uid)
                    .collect::<Vec<_>>(),
            );
        }
        assert!(hands.len() > 1, "the answer must be observable");
    }

    /// Hellraiser 1, the Strike in Hand, and `top` on top of a Draw pile of
    /// Defends (none when `defends` is false), with `discard` Defends in the
    /// Discard pile.
    fn hellraiser_kill(top: CardId, defends: bool, discard: u32, stratagem: i32) -> Fixture {
        let mut fixture = fixture(
            &[CardId::StrikeIronclad, top, CardId::DefendIronclad],
            &[],
            &[5, 1_000],
        );
        let (strike, top, defend) = (fixture.atoms[0], fixture.atoms[1], fixture.atoms[2]);
        fixture
            .state
            .powers
            .set(PowerId::Hellraiser, SlotWire::Int, 1);
        if stratagem > 0 {
            fixture
                .state
                .powers
                .set(PowerId::Stratagem, SlotWire::Int, stratagem);
        }
        crate::engine::turn::hydrate_after_side_turn_end_power_order_for_test(&mut fixture.state);
        push(&mut fixture, PileId::Hand, [card(1, strike)]);
        push(&mut fixture, PileId::Draw, [card(2, top)]);
        if defends {
            push(
                &mut fixture,
                PileId::Draw,
                (10..15).map(|uid| card(uid, defend)),
            );
        }
        push(
            &mut fixture,
            PileId::Discard,
            (15..15 + discard).map(|uid| card(uid, defend)),
        );
        fixture
    }

    fn uids(state: &HotState, pile: PileId) -> Vec<u32> {
        state
            .piles
            .get(pile)
            .as_slice()
            .iter()
            .map(|card| card.uid)
            .collect()
    }

    /// Strike the weak Toadpole in `fixture` and return the parked hook
    /// action. Asserts that it was queued and published once, that the
    /// Strike finished (it is in the Discard pile) while the Horn card the
    /// Hellraiser AutoPlayed (uid 2) is still in Play, and that the parked
    /// state round-trips.
    fn park_hellraiser_choice(fixture: &Fixture) -> (HotState, Catalog) {
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        assert!(catalog.requires_action_replay());
        take_branch_hits();
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(
            take_branch_hits(),
            BranchHits {
                queued: 1,
                published: 1,
                ..BranchHits::default()
            }
        );
        let draw = published_horn_draw(&parked);
        assert_eq!(draw.card_uid, Some(2));
        // The ordering witness: the enclosing Strike finished by reference
        // beside the suspended AutoPlay, which is still in Play.
        assert_eq!(parked.history.card_plays_finished_combat, 1);
        assert_eq!(uids(&parked, PileId::Play), vec![2]);
        assert!(uids(&parked, PileId::Discard).contains(&1));
        assert!(parked.monsters[0].hp <= 0);
        let [
            crate::frame::Frame::ActionReplay { .. },
            crate::frame::Frame::Draw { .. },
            crate::frame::Frame::CardPlay { record },
            ..,
        ] = parked.frames.as_slice()
        else {
            panic!("{:#?}", parked.frames);
        };
        let child = parked.frames.card_play(*record).unwrap();
        assert_eq!(child.uid, 2);
        assert_eq!(child.source, crate::hot::CardPlaySource::Hellraiser);
        cold(&parked, &catalog);
        (parked, catalog)
    }

    /// #3387 gap 1, Seeker Strike: the Horn draws a Seeker, which Hellraiser
    /// AutoPlays, and the Seeker's short-list selection is the choice. It is
    /// deferred behind the Strike. Once the Strike has finished, every
    /// answer moves one short-listed Defend into the Hand and then finishes
    /// the Seeker after the Strike.
    #[test]
    fn a_hellraiser_seeker_choice_in_a_horn_draw_waits_for_the_play_to_finish() {
        let fixture = hellraiser_kill(CardId::SeekerStrike, true, 0, 0);
        let (parked, catalog) = park_hellraiser_choice(&fixture);
        assert!(deferred_choice_is_audited(&parked, &catalog));
        assert_eq!(parked.piles.get(PileId::Draw).len(), 5);
        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!(visited, 1);
        assert_eq!(terminals.len(), 3);
        let mut picks = std::collections::BTreeSet::new();
        for terminal in &terminals {
            let hand = uids(terminal, PileId::Hand);
            assert_eq!(hand.len(), 1);
            assert!((10..15).contains(&hand[0]));
            picks.insert(hand[0]);
            assert_eq!(uids(terminal, PileId::Discard), vec![1, 2]);
            assert!(terminal.piles.get(PileId::Play).is_empty());
            assert_eq!(terminal.history.card_plays_finished_combat, 2);
            assert_eq!(terminal.piles.get(PileId::Draw).len(), 4);
        }
        assert_eq!(picks.len(), 3, "the answer must be observable");
    }

    /// #3387 gap 1, Sculpting Strike: the AutoPlayed Sculpting's Hand
    /// selection is deferred behind the Strike. Every answer changes exactly
    /// the picked Hand card (it gains Ethereal).
    #[test]
    fn a_hellraiser_sculpting_choice_in_a_horn_draw_waits_for_the_play_to_finish() {
        let mut fixture = hellraiser_kill(CardId::SculptingStrike, true, 0, 0);
        let defend = fixture.atoms[2];
        push(
            &mut fixture,
            PileId::Hand,
            (30..32).map(|uid| card(uid, defend)),
        );
        let (parked, catalog) = park_hellraiser_choice(&fixture);
        assert!(deferred_choice_is_audited(&parked, &catalog));
        assert_eq!(uids(&parked, PileId::Hand), vec![30, 31]);
        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!(visited, 1);
        assert_eq!(terminals.len(), 2);
        let mut marked = std::collections::BTreeSet::new();
        for terminal in &terminals {
            assert_eq!(uids(terminal, PileId::Hand), vec![30, 31]);
            assert_eq!(uids(terminal, PileId::Discard), vec![1, 2]);
            let changed = [30, 31]
                .into_iter()
                .filter(|&uid| {
                    let before = parked
                        .piles
                        .get(PileId::Hand)
                        .as_slice()
                        .iter()
                        .find(|card| card.uid == uid)
                        .map(|card| (*card, parked.card_states.get(uid)));
                    let after = terminal
                        .piles
                        .get(PileId::Hand)
                        .as_slice()
                        .iter()
                        .find(|card| card.uid == uid)
                        .map(|card| (*card, terminal.card_states.get(uid)));
                    before != after
                })
                .collect::<Vec<_>>();
            assert_eq!(changed.len(), 1, "exactly the pick changed");
            marked.insert(changed[0]);
        }
        assert_eq!(marked.len(), 2);
    }

    /// #3387 gap 1, Pommel Strike: the AutoPlayed Pommel's own Draw
    /// reshuffles against Stratagem, so the selection sits above the Pommel's
    /// card play. It is deferred behind the Strike. The Strike reaches the
    /// Discard pile only after the reshuffle, so it is not in the Draw pile.
    #[test]
    fn a_stratagem_choice_above_a_hellraiser_pommel_waits_for_the_play_to_finish() {
        let fixture = hellraiser_kill(CardId::PommelStrike, false, 5, 2);
        let (parked, catalog) = park_hellraiser_choice(&fixture);
        assert!(deferred_choice_is_audited(&parked, &catalog));
        assert!(
            parked
                .pending
                .as_deref()
                .unwrap()
                .stratagem_draw_record(&parked.frames)
                .is_some()
        );
        assert_eq!(uids(&parked, PileId::Discard), vec![1]);
        assert_eq!(parked.piles.get(PileId::Draw).len(), 5);
        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!(visited, 1);
        assert_eq!(terminals.len(), 20); // P(5, 2)
        for terminal in &terminals {
            // Two Stratagem picks, then the Pommel's own one card.
            assert_eq!(terminal.piles.get(PileId::Hand).len(), 3);
            assert_eq!(uids(terminal, PileId::Discard), vec![1, 2]);
            assert!(terminal.piles.get(PileId::Play).is_empty());
            assert_eq!(terminal.history.card_plays_finished_combat, 2);
        }
    }

    /// #3387 gap 1, auto-resolved selections. Native signals the Horn
    /// listener's context even when a select command takes its option list
    /// without a prompt, and that defers the rest of the listener. Rust
    /// resolves it inline, so each case refuses by name:
    /// - a Seeker whose short list is empty;
    /// - a Sculpting with one Hand candidate;
    /// - a reshuffle that leaves no more cards than Stratagem's Amount.
    #[test]
    fn an_auto_resolved_choice_in_a_horn_draw_refuses_by_name() {
        let seeker = hellraiser_kill(CardId::SeekerStrike, false, 0, 0);
        let mut sculpting = hellraiser_kill(CardId::SculptingStrike, true, 0, 0);
        let defend = sculpting.atoms[2];
        push(&mut sculpting, PileId::Hand, [card(30, defend)]);
        let mut stratagem = stratagem_kill();
        stratagem
            .state
            .piles
            .get_mut(PileId::Discard)
            .make_mut()
            .truncate(2);
        for fixture in [seeker, sculpting, stratagem] {
            let (state, catalog) = cold(&fixture.state, &fixture.catalog);
            take_branch_hits();
            assert_eq!(
                apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE).map(|_| ()),
                Err(EngineRefusal::PowerOrderNotModeled(AUTO_RESOLVED_CHOICE))
            );
            assert_eq!(take_branch_hits(), BranchHits::default());
        }
    }

    /// #3387: the unsignaled-listener scope. Outside a listener, a note is a
    /// no-op. A note that native would not signal (ending, or a `Selector`
    /// set) is not counted. A nested listener restores the outer count.
    #[test]
    fn unprompted_select_notes_count_only_inside_the_innermost_listener() {
        note_unprompted_select(true);
        assert_eq!(UNPROMPTED_SIGNALS.with(Cell::get), None);
        let listener = UnsignaledListener::enter();
        note_unprompted_select(false);
        assert_eq!(listener.unprompted_signals(), 0);
        {
            let inner = UnsignaledListener::enter();
            note_unprompted_select(true);
            assert_eq!(inner.unprompted_signals(), 1);
        }
        assert_eq!(
            listener.unprompted_signals(),
            0,
            "a nested listener restores"
        );
        note_unprompted_select(true);
        assert_eq!(listener.unprompted_signals(), 1);
        drop(listener);
        assert_eq!(UNPROMPTED_SIGNALS.with(Cell::get), None);
    }

    /// #3387 non-choice witness under Hellraiser: the Horn draws a plain
    /// Strike, which Hellraiser AutoPlays inline. Nothing is queued and no
    /// select command runs.
    #[test]
    fn a_hellraiser_autoplay_without_a_choice_completes_inside_the_listener() {
        let fixture = hellraiser_kill(CardId::StrikeIronclad, true, 0, 0);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        take_branch_hits();
        let done = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(take_branch_hits(), BranchHits::default());
        assert!(done.pending.is_none());
        assert!(done.frames.is_empty());
        assert!(done.piles.get(PileId::Play).is_empty());
        // The AutoPlayed Strike finished inside the listener, before the
        // enclosing Strike.
        assert_eq!(uids(&done, PileId::Discard), vec![2, 1]);
        assert_eq!(done.history.card_plays_finished_combat, 2);
    }

    /// #3387 non-choice witness: with Stratagem live but a non-empty Draw
    /// pile the Horn's Draw runs on the frame, completes inside the
    /// listener, and nothing is queued; the result is the synchronous
    /// command's (one card drawn, one energy gained, no frame).
    #[test]
    fn a_horn_draw_that_begins_no_choice_completes_inside_the_listener() {
        let mut fixture = stratagem_kill();
        let defend = fixture.atoms[1];
        push(&mut fixture, PileId::Draw, [card(9, defend)]);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        take_branch_hits();
        let done = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(take_branch_hits(), BranchHits::default());
        assert!(done.pending.is_none());
        assert!(done.frames.is_empty());
        assert!(!done.fanouts.deferred_hook_action_is_queued());
        assert_eq!(done.piles.get(PileId::Hand).as_slice()[0].uid, 9);
        assert_eq!(done.cards_drawn_combat, 1);
        assert_eq!(done.energy, state.energy);

        // The same fight with Stratagem absent keeps the synchronous
        // command, with the same piles and energy.
        let mut plain = fixture.state.clone();
        plain.powers.set(PowerId::Stratagem, SlotWire::Int, 0);
        let (plain, plain_catalog) = cold(&plain, &fixture.catalog);
        let reference = apply_action(&plain, &plain_catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(reference.piles, done.piles);
        assert_eq!(reference.energy, done.energy);
        assert_eq!(reference.monsters, done.monsters);
    }

    /// #3387 scope witness: a Doom kill at the enemy side end is a death in
    /// EndTurn, which is not a queued action; a choice its Horn Draw begins
    /// refuses by name.
    #[test]
    fn a_horn_choice_during_end_turn_refuses_by_name() {
        let mut fixture = stratagem_kill();
        fixture.state.piles.get_mut(PileId::Hand).make_mut().clear();
        fixture.state.monsters_mut()[0]
            .powers
            .set(PowerId::Doom, SlotWire::Int, 5);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        assert_eq!(
            apply_action(&state, &catalog, &Action::EndTurn).map(|_| ()),
            Err(EngineRefusal::PowerOrderNotModeled(OUTSIDE_PLAYER_ACTION))
        );
    }

    /// [`stratagem_kill`] (with `extra` relics) with its Horn Draw issued
    /// directly in a player action's scope: the choice is queued and not yet
    /// published.
    fn queued_stratagem(extra: &[RelicId]) -> (HotState, Catalog) {
        let base = stratagem_kill();
        let mut fixture = fixture(
            &[CardId::StrikeIronclad, CardId::DefendIronclad],
            extra,
            &[5, 1_000],
        );
        assert_eq!(fixture.atoms, base.atoms);
        fixture.state = base.state;
        let (mut state, catalog) = cold(&fixture.state, &fixture.catalog);
        let _scope = ScopeGuard::enter(ActionScope::PlayerAction);
        take_branch_hits();
        super::super::draw::gremlin_horn_draw(&mut state, &catalog, &mut Vec::new()).unwrap();
        assert_eq!(take_branch_hits().queued, 1);
        assert!(state.fanouts.deferred_hook_action_is_queued());
        assert!(state.pending.is_none());
        assert!(state.frames.is_empty());
        (state, catalog)
    }

    /// Empty the Draw pile back into the Discard pile, so the next Draw
    /// reshuffles against Stratagem again.
    fn restock_discard(state: &mut HotState) {
        let cards = std::mem::take(state.piles.get_mut(PileId::Draw).make_mut());
        state
            .piles
            .get_mut(PileId::Discard)
            .make_mut()
            .extend(cards);
    }

    /// #3387 branch witnesses for [`deferred_listener_draw`]'s refusals.
    #[test]
    fn deferred_listener_draw_refuses_each_unmodeled_context_by_name() {
        let fixture = stratagem_kill();
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        let draw = |scope: Option<ActionScope>, state: &HotState, catalog: &Catalog| {
            let mut state = state.clone();
            let _scope = scope.map(ScopeGuard::enter);
            super::super::draw::gremlin_horn_draw(&mut state, catalog, &mut Vec::new())
        };
        assert_eq!(
            draw(None, &state, &catalog),
            Err(EngineRefusal::PowerOrderNotModeled(WITHOUT_RECEIPT))
        );
        assert_eq!(
            draw(Some(ActionScope::OtherAction), &state, &catalog),
            Err(EngineRefusal::PowerOrderNotModeled(OUTSIDE_PLAYER_ACTION))
        );
        // A receipt re-execution queues the choice as the first run did
        // (#3903): the hook action is formed again on every answer.
        let mut replayed = state.clone();
        take_branch_hits();
        assert_eq!(
            super::super::puzzle::with_tape_for_test(Vec::new(), || {
                let _scope = ScopeGuard::enter(ActionScope::PlayerAction);
                super::super::draw::gremlin_horn_draw(&mut replayed, &catalog, &mut Vec::new())
            }),
            Ok(())
        );
        assert_eq!(take_branch_hits().queued, 1);
        assert!(replayed.fanouts.deferred_hook_action_is_queued());
        // A caller other than the Horn is not a deferred listener Draw.
        assert_eq!(
            deferred_listener_draw(
                &mut state.clone(),
                &catalog,
                1,
                DrawCaller::JossPaper,
                &mut Vec::new()
            ),
            Err(EngineRefusal::ContinuationNotModeled)
        );
        // A second reshuffle choice while the first is queued.
        let (mut queued, catalog) = queued_stratagem(&[RelicId::RelicCentennialPuzzle]);
        restock_discard(&mut queued);
        assert_eq!(
            draw(Some(ActionScope::PlayerAction), &queued, &catalog),
            Err(EngineRefusal::PowerOrderNotModeled(SECOND_HOOK_ACTION))
        );
    }

    /// #3387: only Stratagem's Draw selection and a Hellraiser-AutoPlayed
    /// Seeker or Sculpting selection are audited deferred choices, and only a
    /// Hellraiser AutoPlay may sit in a queued segment.
    #[test]
    fn only_audited_choices_can_be_deferred() {
        let mut fixture = fixture(&[CardId::Armaments, CardId::DefendIronclad], &[], &[1_000]);
        let (armaments, defend) = (fixture.atoms[0], fixture.atoms[1]);
        push(&mut fixture, PileId::Hand, [card(1, armaments)]);
        push(
            &mut fixture,
            PileId::Hand,
            (2..4).map(|uid| card(uid, defend)),
        );
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        assert!(!deferred_choice_is_audited(&state, &catalog));
        let play = Action::Play {
            uid: 1,
            target: None,
            selection: SelectionRef::NONE,
        };
        let parked = apply_action(&state, &catalog, &play).unwrap().state;
        assert!(
            parked
                .pending_card_play(parked.pending.as_deref().unwrap())
                .is_some()
        );
        assert!(!deferred_choice_is_audited(&parked, &catalog));
        // A manual card play (Armaments' own selection) is not a segment
        // child the Draw grammar nests.
        assert!(!segment_card_plays_are_hellraiser(&parked, 0));

        let fixture = stratagem_kill();
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert!(deferred_choice_is_audited(&parked, &catalog));
        assert!(segment_card_plays_are_hellraiser(&parked, 0));

        let fixture = hellraiser_kill(CardId::SeekerStrike, true, 0, 0);
        let (parked, _) = park_hellraiser_choice(&fixture);
        assert!(segment_card_plays_are_hellraiser(&parked, 0));
    }

    // ---- #3903: a first choice inside a receipt-owned Draw ------------------

    /// Gremlin Horn and Iron Club with Hellraiser live: the manual Strike
    /// (uid 1) kills the weak Toadpole, the Horn draws a plain Strike
    /// (uid 2) that is Iron Club's fourth card, and Iron Club draws
    /// `club_draw` (uid 3).
    fn club_nested(club_draw: CardId) -> Fixture {
        let mut fixture = fixture(
            &[CardId::StrikeIronclad, club_draw, CardId::DefendIronclad],
            &[RelicId::RelicIronClub],
            &[5, 1_000],
        );
        let (strike, drawn, defend) = (fixture.atoms[0], fixture.atoms[1], fixture.atoms[2]);
        fixture
            .state
            .powers
            .set(PowerId::Hellraiser, SlotWire::Int, 1);
        crate::engine::turn::hydrate_after_side_turn_end_power_order_for_test(&mut fixture.state);
        assert!(fixture.state.fanouts.set_iron_club_cards(3));
        push(&mut fixture, PileId::Hand, [card(1, strike)]);
        push(
            &mut fixture,
            PileId::Draw,
            [card(2, strike), card(3, drawn)],
        );
        push(
            &mut fixture,
            PileId::Draw,
            (10..15).map(|uid| card(uid, defend)),
        );
        fixture
    }

    fn draw_callers(state: &HotState) -> Vec<DrawCaller> {
        state
            .frames
            .as_slice()
            .iter()
            .filter_map(|frame| match *frame {
                crate::frame::Frame::Draw { record } => {
                    state.frames.draw(record).map(|draw| draw.caller)
                }
                _ => None,
            })
            .collect()
    }

    /// The listener's first choice begins inside Iron Club's Draw. The
    /// first pass queues it from the listener; the published park holds
    /// Iron Club's receipt-owned Draw above the Horn's, with both
    /// suspended Strikes in Play and the manual Strike finished. Every
    /// answer starts the hook action on the listener's re-run stack and
    /// finishes it: Seeker Strike, Iron Club's Draw, the plain Strike and
    /// the Horn's Draw, once each. (Native:
    /// `fixtures/issue3822_native/horn_club_nested.json`, replayed by
    /// `puzzle::tests::after_card_played`.)
    #[test]
    fn a_first_choice_inside_iron_clubs_draw_runs_as_the_listeners_hook_action() {
        let fixture = club_nested(CardId::SeekerStrike);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        take_branch_hits();
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        let hits = take_branch_hits();
        assert_eq!(
            (hits.queued, hits.published, hits.hook_actions_started),
            (1, 1, 0)
        );
        assert!(hits.receipt_choices_queued >= 1);
        assert_eq!(
            draw_callers(&parked),
            vec![DrawCaller::GremlinHorn, DrawCaller::IronClub]
        );
        assert!(super::super::puzzle::parked_draw_depth(&parked).is_some());
        assert_eq!(parked.history.card_plays_finished_combat, 2);
        assert_eq!(uids(&parked, PileId::Play), vec![2, 3]);
        assert!(uids(&parked, PileId::Discard).contains(&1));
        assert!(!parked.fanouts.hook_action_is_running());
        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!((terminals.len(), visited), (3, 1));
        assert!(take_branch_hits().hook_actions_started >= 3);
        for terminal in &terminals {
            assert_eq!(terminal.history.card_plays_finished_combat, 3);
            assert!(uids(terminal, PileId::Play).is_empty());
            // The manual Strike, the plain Strike and Seeker Strike.
            for uid in [1, 2, 3] {
                assert!(uids(terminal, PileId::Discard).contains(&uid));
            }
            assert_eq!(terminal.fanouts.iron_club_cards(), 2);
            assert!(!terminal.fanouts.hook_action_is_running());
        }
    }

    /// With no choice inside it, the nested Draw is no hook action at all.
    #[test]
    fn iron_clubs_draw_inside_the_listener_without_a_choice_stays_synchronous() {
        let fixture = club_nested(CardId::DefendIronclad);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        take_branch_hits();
        let done = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        assert_eq!(take_branch_hits(), BranchHits::default());
        assert!(done.pending.is_none() && done.frames.is_empty());
    }

    /// [`receipt_choice_in_listener`] arm by arm.
    #[test]
    fn a_receipt_choice_starts_a_hook_action_only_as_a_listeners_first() {
        let fixture = club_nested(CardId::SeekerStrike);
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        let gate = |state: &HotState| {
            let mut state = state.clone();
            receipt_choice_in_listener(&mut state, &mut Vec::new()).map(|answer| (answer, state))
        };
        // Outside any listener it is an ordinary receipt-owned choice.
        assert_eq!(gate(&parked), Ok((None, parked.clone())));
        let _listener = ListenerGuard::enter();
        // With no hook action to start, it unwinds to the listener.
        take_branch_hits();
        assert_eq!(
            gate(&parked).map(|_| ()),
            Err(EngineRefusal::MalformedArgs(
                super::super::puzzle::PARK_SITE
            ))
        );
        assert_eq!(take_branch_hits().receipt_choices_queued, 1);
        assert_eq!(
            FIRST_CHOICE.with(|first| first.borrow_mut().take()),
            Some(parked.clone())
        );
        // A re-run that reached another state refuses by name.
        let mut replace = parked.clone();
        replace.fanouts.set_hook_action_running(true);
        let arm = |expect: &HotState, started: Option<u32>| {
            HookRunGuard::arm(HookRun {
                expect: expect.clone(),
                replace: replace.clone(),
                auto: Some(crate::hot::ActionReplayAnswer::OptionIndex(0)),
                events: 0,
                started,
            })
        };
        let run = arm(&state, None);
        assert_eq!(
            gate(&parked).map(|_| ()),
            Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED))
        );
        assert!(!run.started());
        drop(run);
        // The matching state is replaced and handed the unasked answer.
        let run = arm(&parked, None);
        assert_eq!(
            gate(&parked),
            Ok((
                Some(crate::hot::ActionReplayAnswer::OptionIndex(0)),
                replace.clone()
            ))
        );
        assert!(run.started());
        // A later choice of the running hook action is sequential.
        assert_eq!(gate(&replace), Ok((None, replace.clone())));
        // One begun by a listener nested in it would queue a second.
        let _nested = ListenerGuard::enter();
        assert_eq!(
            gate(&replace).map(|_| ()),
            Err(EngineRefusal::PowerOrderNotModeled(SECOND_HOOK_ACTION))
        );
        drop(run);
        assert!(HOOK_RUN.with(|slot| slot.borrow().is_none()));
    }

    /// [`listener_draw`]'s and [`run_started`]'s refusals.
    #[test]
    fn a_listener_re_run_that_does_not_start_its_hook_action_refuses() {
        // A first choice that did not unwind as a park was swallowed.
        let plain = hellraiser_kill(CardId::DefendIronclad, true, 0, 0);
        let (state, catalog) = cold(&plain.state, &plain.catalog);
        let draw = |rerun: bool, first: Option<HotState>| {
            let _scope = ScopeGuard::enter(ActionScope::PlayerAction);
            FIRST_CHOICE.with(|slot| *slot.borrow_mut() = first);
            let mut state = state.clone();
            listener_draw(
                &mut state,
                &catalog,
                1,
                DrawCaller::GremlinHorn,
                &mut Vec::new(),
                rerun,
            )
        };
        assert_eq!(draw(false, None), Ok(()));
        assert_eq!(draw(true, None), Ok(()));
        assert_eq!(
            draw(false, Some(state.clone())),
            Err(EngineRefusal::ContinuationNotModeled)
        );
        assert_eq!(
            draw(true, Some(state.clone())),
            Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED))
        );
        assert!(FIRST_CHOICE.with(|slot| slot.borrow().is_none()));
        // A re-run that completes without reaching the first choice.
        let mut next = state.clone();
        assert_eq!(
            run_started(
                &mut next,
                (state.clone(), state.clone()),
                None,
                &catalog,
                &mut Vec::new()
            ),
            Err(EngineRefusal::PowerOrderNotModeled(LISTENER_RERUN_DIVERGED))
        );
        assert_eq!(next, state);
        // A frame-owned choice a listener nested in a running hook action
        // begins would be a second hook action.
        let seeker = hellraiser_kill(CardId::SeekerStrike, true, 0, 0);
        let (mut running, catalog) = cold(&seeker.state, &seeker.catalog);
        running.fanouts.set_hook_action_running(true);
        let _scope = ScopeGuard::enter(ActionScope::PlayerAction);
        assert_eq!(
            super::super::draw::gremlin_horn_draw(&mut running, &catalog, &mut Vec::new()),
            Err(EngineRefusal::PowerOrderNotModeled(SECOND_HOOK_ACTION))
        );
    }

    /// The listener is re-run only on the stack its Draw was issued on.
    #[test]
    fn a_receipt_owned_hook_action_restarts_only_on_the_stack_it_was_issued_on() {
        let fixture = club_nested(CardId::SeekerStrike);
        let (mut state, catalog) = cold(&fixture.state, &fixture.catalog);
        // The Horn's Draw as the kill issues it, with the plain Strike
        // already counted as Iron Club's fourth card.
        state.piles.get_mut(PileId::Hand).make_mut().clear();
        state.monsters_mut()[0].hp = 0;
        let queued = {
            let _scope = ScopeGuard::enter(ActionScope::PlayerAction);
            super::super::draw::gremlin_horn_draw(&mut state, &catalog, &mut Vec::new()).unwrap();
            state
        };
        assert!(queued.fanouts.deferred_hook_action_is_queued());
        assert!(queued.pending.is_none() && queued.frames.is_empty());
        // On the stack it was issued on it publishes with its restart.
        let mut published = queued.clone();
        assert_eq!(publish_queued(&mut published), Ok(Published::Parked));
        let (entry, first_choice) = take_published_restart().unwrap();
        assert!(entry.pending.is_none() && entry.frames.is_empty());
        assert_eq!(first_choice.frames, published.frames);
        assert_eq!(first_choice.pending, published.pending);
        // A frame-owned hook action publishes none.
        let (mut plain, _) = queued_stratagem(&[]);
        assert_eq!(publish_queued(&mut plain), Ok(Published::Parked));
        assert!(take_published_restart().is_none());
        // Above another stack there is nothing to re-run it on.
        let mut moved = queued;
        moved
            .frames
            .push(crate::frame::Frame::ConsumingShadowSideEnd { auth_uid: 0 });
        assert_eq!(moved.deferred_hook_listener_restart(), Some(None));
        assert_eq!(
            publish_queued(&mut moved),
            Err(EngineRefusal::ContinuationNotModeled)
        );
    }

    /// #3387 branch witnesses for [`publish_queued`].
    #[test]
    fn publish_queued_refuses_each_unmodeled_boundary_by_name() {
        let (queued, _) = queued_stratagem(&[]);
        let publish = |edit: &dyn Fn(&mut HotState)| {
            let mut state = queued.clone();
            edit(&mut state);
            publish_queued(&mut state).map(|published| (published, state))
        };
        let refusal = |edit: &dyn Fn(&mut HotState)| publish(edit).map(|(published, _)| published);

        // Nothing queued: nothing to publish.
        let mut empty = queued.clone();
        empty.fanouts.take_deferred_hook_action_for_test();
        assert_eq!(publish_queued(&mut empty), Ok(Published::Nothing));

        assert_eq!(
            refusal(&|state| {
                state.pending = Some(std::sync::Arc::new(
                    crate::hot::PendingSelection::relic_selection(),
                ));
            }),
            Err(EngineRefusal::PowerOrderNotModeled(BESIDE_A_CHOICE))
        );
        assert_eq!(
            refusal(&|state| state
                .frames
                .push(crate::frame::Frame::ConsumingShadowSideEnd { auth_uid: 0 })),
            Err(EngineRefusal::ContinuationNotModeled)
        );
        assert_eq!(
            refusal(&|state| state.history.over = true),
            Err(EngineRefusal::PowerOrderNotModeled(AT_COMBAT_END))
        );
        assert_eq!(
            refusal(&|state| state.fanouts.set_void_form_end_turn_requested(true)),
            Err(EngineRefusal::PowerOrderNotModeled(
                BESIDE_VOID_FORM_END_TURN
            ))
        );
        assert_eq!(
            refusal(&|state| {
                let card = state.piles.get_mut(PileId::Draw).make_mut().remove(0);
                state.piles.get_mut(PileId::Hand).make_mut().push(card);
            }),
            Err(EngineRefusal::PowerOrderNotModeled(CHOICE_SOURCE_MOVED))
        );
        assert_eq!(
            refusal(&|state| {
                let card = state.piles.get_mut(PileId::Draw).make_mut().remove(0);
                state.piles.get_mut(PileId::Discard).make_mut().push(card);
            }),
            Err(EngineRefusal::PowerOrderNotModeled(CHOICE_SOURCE_MOVED))
        );
        assert_eq!(
            refusal(&|state| {
                let card = state.piles.get(PileId::Hand).as_slice()[0];
                state.card_states.set(
                    card.uid,
                    crate::hot::CardInstanceState {
                        damage_growth: 3,
                        ..Default::default()
                    },
                );
            }),
            Err(EngineRefusal::PowerOrderNotModeled(CHOICE_SOURCE_MOVED))
        );
        // A card left in (or added to) Play beside the queued segment.
        assert_eq!(
            refusal(&|state| {
                let card = state.piles.get(PileId::Hand).as_slice()[0];
                state
                    .piles
                    .get_mut(PileId::Play)
                    .make_mut()
                    .push(HotCard { uid: 41, ..card });
            }),
            Err(EngineRefusal::PowerOrderNotModeled(PLAY_PILE_MOVED))
        );
        // A Discard-only change (as the enclosing card's own finish makes)
        // publishes.
        let (published, state) = publish(&|state| {
            let card = state.piles.get(PileId::Hand).as_slice()[0];
            state
                .piles
                .get_mut(PileId::Discard)
                .make_mut()
                .push(HotCard { uid: 40, ..card });
        })
        .unwrap();
        assert_eq!(published, Published::Parked);
        assert!(!state.fanouts.deferred_hook_action_is_queued());
        assert!(
            state
                .pending
                .as_deref()
                .unwrap()
                .stratagem_draw_record(&state.frames)
                .is_some()
        );
        assert!(matches!(
            state.frames.as_slice(),
            [crate::frame::Frame::Draw { .. }]
        ));

        // A Select transaction publishes on top of its existing root: the
        // segment's records are rebased past the root's words.
        let mut rooted = queued.clone();
        rooted
            .install_action_replay_root(&crate::hot::ActionReplayRecord {
                predecessor: std::sync::Arc::new(fixture_root()),
                action: crate::hot::ActionReplayRootAction::Play {
                    uid: 1,
                    target: Some(0),
                    selection_uid: None,
                },
                answers: Vec::new(),
            })
            .unwrap();
        let root_words = rooted.frames.word_len();
        assert!(root_words > 0);
        assert_eq!(publish_queued(&mut rooted), Ok(Published::Parked));
        let [
            crate::frame::Frame::ActionReplay { .. },
            crate::frame::Frame::Draw { record },
        ] = rooted.frames.as_slice()
        else {
            panic!("{:#?}", rooted.frames);
        };
        assert_eq!(rooted.pending.as_deref().unwrap().frame_record, *record);
        assert_eq!(
            rooted.frames.draw(*record).unwrap().caller,
            DrawCaller::GremlinHorn
        );
        assert!(
            rooted
                .pending
                .as_deref()
                .unwrap()
                .stratagem_draw_record(&rooted.frames)
                .is_some()
        );
    }

    fn fixture_root() -> HotState {
        stratagem_kill().state
    }

    /// #3387: every arm of [`scope_for`].
    #[test]
    fn scope_for_names_the_native_action_each_transaction_runs() {
        use crate::hot::ActionReplayRootAction;
        let play = ActionReplayRootAction::Play {
            uid: 1,
            target: None,
            selection_uid: None,
        };
        let potion = ActionReplayRootAction::UsePotion {
            slot: 0,
            target: None,
        };
        let select = Action::Select {
            answer: crate::engine::SelectionAnswer::OptionIndex(0),
        };
        assert_eq!(
            scope_for(&STRIKE_THE_WEAK_TOADPOLE, None),
            ActionScope::PlayerAction
        );
        assert_eq!(
            scope_for(
                &Action::UsePotion {
                    slot: 0,
                    target: None
                },
                None
            ),
            ActionScope::PlayerAction
        );
        assert_eq!(scope_for(&select, Some(play)), ActionScope::PlayerAction);
        assert_eq!(scope_for(&select, Some(potion)), ActionScope::PlayerAction);
        assert_eq!(
            scope_for(&select, Some(ActionReplayRootAction::EndTurn)),
            ActionScope::OtherAction
        );
        assert_eq!(scope_for(&select, None), ActionScope::OtherAction);
        assert_eq!(scope_for(&Action::EndTurn, None), ActionScope::OtherAction);
    }

    /// #3387 AfterDeath witness inside a potion's action: Explosive Ampoule
    /// kills the 5-HP Toadpole and spares the other; the Horn's reshuffle
    /// choice is published on the UsePotion root after the potion finishes.
    #[test]
    fn a_horn_choice_inside_a_potion_waits_for_the_potion_to_finish() {
        let mut fixture = stratagem_kill();
        fixture.state.piles.get_mut(PileId::Hand).make_mut().clear();
        assert!(fixture.state.fanouts.set_potion_belt(
            vec![Some(crate::ids::PotionId::ExplosiveAmpoule)],
            false,
            false,
            false,
            false,
            true,
        ));
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        let potion = Action::UsePotion {
            slot: 0,
            target: None,
        };
        let parked = apply_action(&state, &catalog, &potion).unwrap().state;
        published_horn_draw(&parked);
        let crate::frame::Frame::ActionReplay { record } = parked.frames.as_slice()[0] else {
            unreachable!()
        };
        assert!(matches!(
            parked.frames.action_replay(record).unwrap().action,
            crate::hot::ActionReplayRootAction::UsePotion { .. }
        ));
        assert!(parked.fanouts.potion_slots().iter().all(Option::is_none));
        assert!(parked.monsters[0].hp <= 0);
        assert!(parked.monsters[1].hp < 1_000);
        let (terminals, visited) = every_answer_to_terminal(&parked, &catalog);
        assert_eq!(visited, 1);
        assert_eq!(terminals.len(), 20);
        for terminal in &terminals {
            assert_eq!(terminal.piles.get(PileId::Hand).len(), 3);
        }
    }

    /// #3387: the boundary refuses a state still carrying a queued hook
    /// action, in both directions.
    #[test]
    fn a_queued_hook_action_never_crosses_the_boundary() {
        let (queued, catalog) = queued_stratagem(&[]);
        assert!(HotBoundary::try_to_canonical(&queued, &catalog).is_err());
        assert!(!crate::boundary::batch_nine_relic_state_is_exact(
            &queued, &catalog
        ));
    }

    /// #3387: a detached segment re-attaches onto a different base with
    /// every record index rebased, and a forged caller does not load.
    #[test]
    fn a_published_hook_action_rebases_onto_the_root_and_its_caller_is_pinned() {
        let fixture = stratagem_kill();
        let (state, catalog) = cold(&fixture.state, &fixture.catalog);
        let parked = apply_action(&state, &catalog, &STRIKE_THE_WEAK_TOADPOLE)
            .unwrap()
            .state;
        let crate::frame::Frame::ActionReplay { record: root } = parked.frames.as_slice()[0] else {
            unreachable!()
        };
        let crate::frame::Frame::Draw { record } = parked.frames.as_slice()[1] else {
            unreachable!()
        };
        assert!(parked.frames.action_replay(root).is_some());
        assert!(parked.frames.draw(record).is_some());
        assert_eq!(parked.pending.as_deref().unwrap().frame_record, record);

        let wire = HotBoundary::try_to_canonical(&parked, &catalog).unwrap();
        let text = wire.canonical_json();
        assert!(text.contains("\"gremlin_horn\""));
        for forged in ["\"joss_paper\"", "\"turn_start\"", "\"potion_epilogue\""] {
            let document: crate::canonical::CanonicalStateV2 =
                serde_json::from_str(&text.replace("\"gremlin_horn\"", forged)).unwrap();
            let loaded = HotBoundary::catalog_from_canonical(&document).and_then(|catalog| {
                HotBoundary::from_canonical(&document, &catalog).map(|state| (state, catalog))
            });
            let refused = match loaded {
                Err(_) => true,
                Ok((state, catalog)) => admit(&document, &state, &catalog).is_err(),
            };
            assert!(refused, "{forged}");
        }
    }
}
