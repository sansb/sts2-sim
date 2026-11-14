"""The baseline run policy and the human-choice tables it reads, without the game.

`harness/baseline_policy.py` and `harness/human_stats.py` are plain Python;
the records here are synthetic (no player's run is committed).
"""
import importlib.util
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name):
    spec = importlib.util.spec_from_file_location(f"{name}_under_test", HERE / "harness" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


HS = _load("human_stats")
BP = _load("baseline_policy")

CHAR = "CHARACTER.SILENT"
STATS = {"characters": {CHAR: {
    "cards": {"CARD.FOOTWORK": 3.0, "CARD.SLICE": -3.0, "CARD.NEUTRALIZE": 0.5, "skip": 0.0},
    "relics": {"RELIC.GOOD": 2.0, "RELIC.BAD": -1.0},
    "ancients": {"LEAD_PAPERWEIGHT": -1.0, "ARCANE_SCROLL": 1.0},
    "events": {"THIS_OR_THAT": {"THIS_OR_THAT.pages.INITIAL.options.ORNATE": 9.0,
                                "THIS_OR_THAT.pages.INITIAL.options.PLAIN": 2.0}},
    "heal_below": 0.4,
    "upgrade_rate": {"CARD.NEUTRALIZE": 0.9, "CARD.FOOTWORK": 0.2},
}}}


def _state(**kw):
    return {"character": CHAR, "hp": 50, "max_hp": 70, "gold": 99, "act_floor": 6,
            "potion_slots_open": True, "deck": ["CARD.STRIKE_SILENT", "CARD.FOOTWORK"], **kw}


def _d(kind, options, **kw):
    state = kw.pop("state", _state())
    return {"kind": kind, "state": state, "options": options, **kw}


def test_the_fit_ranks_what_players_pick_over_what_they_pass():
    offers = [(1.0, ["A", "B", "C"], "A")] * 20 + [(1.0, ["B", "C", "D"], "B")] * 20 \
        + [(1.0, ["C", "D", "E"], None)] * 20
    u = HS.fit_choices(offers)
    assert u["A"] > u["B"] > u["C"]
    assert u["skip"] > u["D"] and u["skip"] > u["E"]


def test_the_fit_weighs_winning_runs_more():
    u = HS.fit_choices([(3.0, ["A", "B"], "A"), (1.0, ["A", "B"], "B")])
    assert u["A"] > u["B"]


def test_build_reads_offers_rests_and_events_from_runs(tmp_path):
    point = lambda room, **ps: {"rooms": [{"room_type": room}], "player_stats": [
        {"max_hp": 70, "current_hp": 70, "hp_healed": 0, **ps}]}
    run = {"ascension": 10, "win": True, "players": [{"character": CHAR, "deck": [
        {"id": "CARD.FOOTWORK", "current_upgrade_level": 1}] * 3}],
        "map_point_history": [[
            point("monster", card_choices=[{"card": {"id": "CARD.FOOTWORK"}, "was_picked": True},
                                           {"card": {"id": "CARD.SLICE"}, "was_picked": False}]),
            point("shop", card_choices=[{"card": {"id": "CARD.SLICE"}, "was_picked": False}]),
            point("rest_site", rest_site_choices=["HEAL"], current_hp=40, hp_healed=20),
            point("event", event_choices=[{"title": {"key": "THIS_OR_THAT.pages.INITIAL.options.PLAIN.title"}}]),
        ]]}
    (tmp_path / "a.run").write_text(json.dumps(run))
    stats = HS.build([tmp_path])
    c = stats["characters"][CHAR]
    assert c["offers"] == 1                     # the shop floor is not an offer
    assert c["cards"]["CARD.FOOTWORK"] > c["cards"]["CARD.SLICE"]
    assert c["events"]["THIS_OR_THAT"] == {"THIS_OR_THAT.pages.INITIAL.options.PLAIN": 3.0}
    assert c["upgrade_rate"]["CARD.FOOTWORK"] == 1.0
    assert c["heal_below"] > 20 / 70            # rested at 20/70


def test_a_card_reward_takes_the_best_card_or_skips():
    p = BP.BaselinePolicy(STATS)
    opts = [{"id": "CARD.SLICE", "upgrades": 0}, {"id": "CARD.FOOTWORK", "upgrades": 0}]
    assert p(_d("card_reward", opts)) == 1
    assert p(_d("card_reward", [{"id": "CARD.SLICE", "upgrades": 0}])) is None


def test_removal_takes_the_worst_card_and_an_upgrade_the_most_upgraded():
    p = BP.BaselinePolicy(STATS)
    deck = [{"id": "CARD.FOOTWORK", "upgrades": 0}, {"id": "CARD.STRIKE_SILENT", "upgrades": 0},
            {"id": "CARD.NEUTRALIZE", "upgrades": 0}]
    assert p(_d("select_cards", deck, min=1, max=1, purpose="DeckForRemoval")) == [1]
    assert p(_d("select_cards", deck, min=1, max=1, purpose="DeckForUpgrade")) == [2]
    assert p(_d("select_cards", deck, min=0, max=1, purpose="ChooseACardScreen")) == [0]


def test_rest_heals_below_the_players_threshold():
    p = BP.BaselinePolicy(STATS)
    opts = [{"id": "HEAL", "enabled": True}, {"id": "SMITH", "enabled": True}]
    assert p(_d("rest", opts, state=_state(hp=20))) == 0
    assert p(_d("rest", opts, state=_state(hp=60))) == 1


def test_events_take_the_players_favourite_and_neow_the_best_relic():
    p = BP.BaselinePolicy(STATS)
    opts = [{"key": "THIS_OR_THAT.pages.INITIAL.options.PLAIN", "locked": False},
            {"key": "THIS_OR_THAT.pages.INITIAL.options.ORNATE", "locked": False}]
    assert p(_d("event", opts, event="EVENT.THIS_OR_THAT")) == 1
    neow = [{"key": "NEOW.pages.INITIAL.options.LEAD_PAPERWEIGHT", "relic": "RELIC.LEAD_PAPERWEIGHT"},
            {"key": "NEOW.pages.INITIAL.options.ARCANE_SCROLL", "relic": "RELIC.ARCANE_SCROLL"}]
    assert p(_d("event", neow, event="EVENT.NEOW")) == 1


def test_the_map_avoids_elites_when_hurt_and_rests_instead():
    p = BP.BaselinePolicy(STATS)
    opts = [{"type": "Elite"}, {"type": "RestSite"}, {"type": "Monster"}]
    assert p(_d("map", opts, state=_state(hp=20))) == 1
    assert p(_d("map", opts, state=_state(hp=70))) == 0


def test_the_shop_removes_a_basic_card_before_buying():
    p = BP.BaselinePolicy(STATS)
    opts = [{"kind": "card", "item": "CARD.FOOTWORK", "cost": 80},
            {"kind": "card_removal", "item": None, "cost": 75}]
    assert p(_d("shop", opts, state=_state(gold=100))) == 1
    assert p(_d("shop", opts, state=_state(gold=50))) is None
