"""#4281: a choice the capture did not record.

A fight played through a card selector pushed over the game's screens holds
each paused action's `ResumeAction` and no `PlayerChoice`. The answer is read
from that action's completed-action checkpoint
(`recorded::unrecorded_choice_answers` in `engine/src/recorded.rs`, where the
rule and its evidence are stated). The engine applies the rule; this file
holds the census driver, `eval_suite.replay_recorded_line`, to its half over a
scripted session: when it asks, which checkpoint it hands over, and how it
settles an answer that names one of several identical cards. The Rust
resolver's half is `engine/tests/recorded_unrecorded_choice.rs`.

Every fixture is synthetic.
"""
import pathlib
import sys

import pytest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "engine" / "tools"))

import eval_suite  # noqa: E402
import rust_replay  # noqa: E402

HEADBUTT, STRIKE, PACT = 5, 6, 7


def _select(index):
    return {"kind": "select", "answer": {"kind": "option_index", "index": index}}


def _context(card, index):
    return (f"finished action execution PlayCardAction card: CARD.{card} (1) "
            f"index: {index} targetid: ")


class _Session:
    """Headbutt opens a choice; Burning Pact carries its choice in the wire.

    `answers` is what the engine reads from a checkpoint, per request kind.
    `bad` are select indexes after which a later Strike is not in hand, and
    `off` are those after which a finished play misses its checkpoint.
    """

    def __init__(self, answers, bad=(), off=()):
        self.answers, self.bad, self.off = answers, set(bad), set(off)
        self.asked = []
        self.loads = 0
        self.load(None)
        self.loads = 0
        self.root = self.state

    def load(self, _document):
        self.loads += 1
        self.state = {"player": {"turn": 1, "hp": 40}, "monsters": [],
                      "piles": {"hand": [
                          {"uid": HEADBUTT, "id": "HEADBUTT"},
                          {"uid": STRIKE, "id": "STRIKE"},
                          {"uid": PACT, "id": "BURNING_PACT"}]}}
        self.picked = None
        return {"ok": {"digest": "root"}}

    def ask(self, request):
        command = request["cmd"]
        player = dict(self.state["player"])
        if command == "legal":
            if player.get("pending"):
                return {"actions": [_select(0), _select(1)]}
            # The pact is offered once per card it could exhaust, as the
            # engine offers a play that carries its own selection.
            return {"actions": [{"kind": "play", "uid": HEADBUTT},
                                {"kind": "play", "uid": STRIKE},
                                {"kind": "play", "uid": PACT,
                                 "selection": HEADBUTT},
                                {"kind": "play", "uid": PACT,
                                 "selection": STRIKE},
                                {"kind": "end"}]}
        if command == "unrecorded_choice":
            self.asked.append(request)
            kind = "play" if "play" in request else "select"
            answers = self.answers.get(kind)
            if answers is None:
                raise ValueError("Rust replay refused: no offered answer "
                                 "reaches the game's checkpoint")
            return {"actions": answers}
        if command == "reaches_checkpoint":
            return {"reaches": self.picked not in self.off}
        if command == "apply":
            action = request["action"]
            piles = self.state["piles"]
            if action["kind"] == "select":
                self.picked = action["answer"]["index"]
                player.pop("pending")
                if self.picked in self.bad:
                    piles = {"hand": [c for c in piles["hand"]
                                      if c["uid"] != STRIKE]}
            elif player.get("pending"):
                raise ValueError("Rust replay refused: input while pending")
            elif action == {"kind": "play", "uid": HEADBUTT}:
                player["pending"] = ["headbutt_select"]
            elif action["kind"] == "end":
                player["over"] = True
            self.state = dict(self.state, player=player, piles=piles)
            return {"digest": "d", "native_checkpoints": []}
        if command == "project":
            return {"state": self.state}
        raise AssertionError(request)


def _play(index, card):
    return {"event_type": "GameAction", "action": {
        "type": "NetPlayCardAction", "combat_card_index": index,
        "card_id": f"CARD.{card}"}}


def _resume():
    return {"event_type": "ResumeAction", "action_id": 0}


def _choice():
    return {"event_type": "PlayerChoice", "choice_id": 0, "result": {
        "type": "CombatCard", "combat_card_indexes": [STRIKE]}}


def _end():
    return {"event_type": "GameAction", "action": {
        "type": "NetEndPlayerTurnAction", "turn_number": 1}}


def _checksums(*contexts):
    return [{"checksum": {"id": i, "value": 0}, "context": context,
             "full_state": {"row": i}}
            for i, context in enumerate(contexts)]


@pytest.fixture
def census(monkeypatch):
    monkeypatch.setattr(eval_suite, "_deal_uid_map",
                        lambda root, replay: (lambda index: index))
    monkeypatch.setattr(eval_suite, "check_native_checkpoint",
                        lambda state, native: None)
    monkeypatch.setattr(eval_suite, "power_mismatch_rows",
                        lambda state, native: [])
    monkeypatch.setattr(rust_replay, "_selection", lambda *a: _select(1))

    def run(session, events, contexts):
        return eval_suite.replay_recorded_line(
            session, session.root,
            {"events": events, "checksums": _checksums(*contexts)})
    return run


HEADBUTT_LINE = [_play(HEADBUTT, "HEADBUTT"), _resume(),
                 _play(STRIKE, "STRIKE"), _end()]
CONTEXTS = ("After player turn start", _context("HEADBUTT", HEADBUTT),
            _context("STRIKE", STRIKE))


def test_a_resume_with_the_choice_open_asks_the_paused_plays_checkpoint(census):
    session = _Session({"select": [_select(1)]})
    line = census(session, HEADBUTT_LINE, CONTEXTS)
    assert line["actions"] == [{"kind": "play", "uid": HEADBUTT}, _select(1),
                               {"kind": "play", "uid": STRIKE}, {"kind": "end"}]
    # The Headbutt's own row: the first completed input, not the turn start.
    assert session.asked == [{"cmd": "unrecorded_choice",
                              "checkpoint": {"row": 1}}]
    assert session.loads == 1


def test_a_recorded_choice_is_not_asked_about(census):
    session = _Session({"select": [_select(0)]})
    events = [HEADBUTT_LINE[0], _choice(), *HEADBUTT_LINE[1:]]
    line = census(session, events, CONTEXTS)
    assert line["actions"][1] == _select(1)
    assert session.asked == []
    # Nor one recorded after the resume and before the next input.
    session = _Session({"select": [_select(0)]})
    events = [HEADBUTT_LINE[0], _resume(), _choice(), *HEADBUTT_LINE[2:]]
    assert census(session, events, CONTEXTS)["actions"][1] == _select(1)
    assert session.asked == []


def test_no_answer_and_no_checkpoint_diverge_by_name(census):
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(_Session({}), HEADBUTT_LINE, CONTEXTS)
    assert (caught.value.check, caught.value.step) == ("unrecorded_choice", 1)
    assert "no offered answer" in str(caught.value)
    # The row is another input's, or there is none.
    for contexts in (("After player turn start", _context("HEADBUTT", 99)),
                     ("After player turn start",)):
        session = _Session({"select": [_select(1)]})
        with pytest.raises(eval_suite.LineDiverged) as caught:
            census(session, HEADBUTT_LINE, contexts)
        assert caught.value.check == "unrecorded_choice"
        assert session.asked == []


def test_identical_cards_are_settled_by_the_rest_of_the_line(census):
    # The first of two interchangeable answers leaves the Strike the line
    # plays next out of hand; the second is taken on a second attempt.
    session = _Session({"select": [_select(0), _select(1)]}, bad={0})
    line = census(session, HEADBUTT_LINE, CONTEXTS)
    assert line["actions"][1] == _select(1)
    assert session.loads == 2
    # With one answer there is nothing to try, and the divergence stands.
    session = _Session({"select": [_select(0)]}, bad={0})
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "card_identity"
    assert session.loads == 1


def test_identical_cards_are_settled_by_a_later_checkpoint(census):
    # Both answers resolve every input; only the second keeps the finished
    # plays on their checkpoints.
    session = _Session({"select": [_select(0), _select(1)]}, off={0})
    assert census(session, HEADBUTT_LINE, CONTEXTS)["actions"][1] == _select(1)
    # When neither does, nothing says which card it was: no line known to be
    # off a checkpoint is returned.
    session = _Session({"select": [_select(0), _select(1)]}, off={0, 1})
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "unrecorded_choice"
    assert "all 2 ways" in str(caught.value)
    assert "the first: checkpoint" in str(caught.value)
    assert session.loads == 2
    # Nor is one returned because the other attempt diverged.
    session = _Session({"select": [_select(0), _select(1)]}, off={0}, bad={1})
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "unrecorded_choice"
    # A single answer is not second-guessed.
    session = _Session({"select": [_select(0)]}, off={0})
    assert census(session, HEADBUTT_LINE, CONTEXTS)["actions"][1] == _select(0)
    assert session.loads == 1


def test_a_plays_own_selection_is_read_from_the_plays_checkpoint(census):
    events = [_play(STRIKE, "STRIKE"), _play(PACT, "BURNING_PACT"), _resume(),
              _end()]
    contexts = ("After player turn start", _context("STRIKE", STRIKE),
                _context("BURNING_PACT", PACT))
    taken = {"kind": "play", "uid": PACT, "selection": HEADBUTT}
    session = _Session({"play": [taken]})
    line = census(session, events, contexts)
    assert line["actions"][1] == taken
    # The row of the play not applied yet, and the play as recorded.
    assert session.asked == [{"cmd": "unrecorded_choice",
                              "checkpoint": {"row": 2},
                              "play": {"kind": "play", "uid": PACT}}]
    # No answer, or no resume after the play: `not_legal`, as before.
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(_Session({}), events, contexts)
    assert caught.value.check == "not_legal"
    session = _Session({"play": [taken]})
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, [events[0], events[1], _end()], contexts)
    assert caught.value.check == "not_legal"
    assert session.asked == []


def test_identical_cards_no_attempt_settles_are_refused_by_name(census):
    # Every attempt diverges: the first attempt's divergence is named inside
    # the refusal, not reported as though the choice had been read.
    session = _Session({"select": [_select(0), _select(1)]}, bad={0, 1})
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "unrecorded_choice"
    assert "the first: card_identity" in str(caught.value)
    # The retries are bounded, and running out of them is said.
    many = [_select(index) for index in range(70)]
    session = _Session({"select": many}, bad=set(range(70)))
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(session, HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "unrecorded_choice"
    assert "more remain" in str(caught.value)
    assert session.loads == eval_suite.UNRECORDED_CHOICE_RETRIES + 1


def test_an_over_budget_unrecorded_choice_keeps_the_budgets_name(census):
    class _OverBudget(_Session):
        def ask(self, request):
            if request["cmd"] == "unrecorded_choice":
                raise ValueError(
                    "Rust replay refused: recorded selection is over the "
                    "answer budget: an unrecorded choice needs more than 4096 "
                    "answers applied")
            return super().ask(request)
    with pytest.raises(eval_suite.LineDiverged) as caught:
        census(_OverBudget({}), HEADBUTT_LINE, CONTEXTS)
    assert caught.value.check == "selection_budget"
