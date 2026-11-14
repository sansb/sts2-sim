"""The .run replay policy of `harness/replay_run.py`, without the game.

`replay_run.RunReplay` turns a recorded .run into choices for `run_env` and
compares what the game offers with the record. Driving it needs the CLR and
the DLL, which no CI lane has; what is pinned here is the plain-Python part:
how a recorded floor becomes a choice and which checks it records. The
records are synthetic (no player's run is committed).
"""
import collections
import importlib.util
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("replay_run_under_test",
                                              HERE / "harness" / "replay_run.py")
RR = importlib.util.module_from_spec(spec)
spec.loader.exec_module(RR)


def _floor(kind, room_type=None, **stats):
    return {"map_point_type": kind,
            "rooms": [{"room_type": room_type or kind, "model_id": None}],
            "player_stats": [{"player_id": 1, "max_hp": 80, "current_hp": 50,
                              "current_gold": 99, **stats}]}


def _record(*floors, win=True, relics=()):
    return {"seed": "SYNTHETIC1", "ascension": 10, "win": win,
            "map_point_history": [list(floors)],
            "players": [{"character": "CHARACTER.IRONCLAD",
                         "relics": [{"id": r, "floor_added_to_deck": f} for r, f in relics]}]}


def _decision(kind, floor, options, **extra):
    return {"kind": kind, "state": {"floor": floor, "potion_slots_open": True,
                                    "potion_slots": 3, "potions": []},
            "options": options, **extra}


def test_event_options_that_share_a_key_are_told_apart_by_their_variables():
    rec = _record(_floor("unknown", "event", event_choices=[{
        "title": {"key": "THE_FUTURE_OF_POTIONS.pages.INITIAL.options.POTION.title"},
        "variables": {"Rarity": {"type": "String", "string_value": "Uncommon"}}}]))
    pol = RR.RunReplay(rec)
    key = "THE_FUTURE_OF_POTIONS.pages.INITIAL.options.POTION"
    opts = [{"key": key, "locked": False, "vars": {"Rarity": "Common"}},
            {"key": key, "locked": False, "vars": {"Rarity": "Uncommon"}}]
    assert pol(_decision("event", 1, opts)) == 1
    assert pol.checks == [{"floor": 1, "kind": "event", "ok": True}]


def test_an_ancient_relic_option_matches_by_relic():
    rec = _record(_floor("ancient", "event", event_choices=[
        {"title": {"key": "LEAD_PAPERWEIGHT.title", "table": "relics"}}]))
    pol = RR.RunReplay(rec)
    opts = [{"key": "NEOW.pages.INITIAL.options.WINGED_BOOTS", "locked": False},
            {"key": "NEOW.pages.INITIAL.options.LEAD_PAPERWEIGHT", "locked": False}]
    assert pol(_decision("event", 1, opts)) == 1


def test_an_ancient_that_records_only_its_ancient_choice_is_followed():
    rec = _record(_floor("ancient", "event", ancient_choice=[
        {"title": {"key": "WINGED_BOOTS.title", "table": "relics"}, "was_chosen": False},
        {"title": {"key": "LEAFY_POULTICE.title", "table": "relics"}, "was_chosen": True}]))
    pol = RR.RunReplay(rec)
    opts = [{"key": "NEOW.pages.INITIAL.options.WINGED_BOOTS", "locked": False},
            {"key": "NEOW.pages.INITIAL.options.LEAFY_POULTICE", "locked": False}]
    assert pol(_decision("event", 1, opts)) == 1
    assert pol.checks == [{"floor": 1, "kind": "event", "ok": True}]


def test_a_card_reward_takes_its_chunk_and_the_picked_card():
    rec = _record(_floor("monster", card_choices=[
        {"card": {"id": "CARD.A"}, "was_picked": False},
        {"card": {"id": "CARD.B"}, "was_picked": True},
        {"card": {"id": "CARD.C"}, "was_picked": False}]))
    pol = RR.RunReplay(rec)
    opts = [{"id": "CARD.C"}, {"id": "CARD.A"}, {"id": "CARD.B"}]
    assert pol(_decision("card_reward", 1, opts)) == 2
    assert pol.checks[-1]["ok"]


def test_a_card_reward_offering_other_cards_fails_its_check():
    rec = _record(_floor("monster", card_choices=[
        {"card": {"id": "CARD.A"}, "was_picked": True}]))
    pol = RR.RunReplay(rec)
    assert pol(_decision("card_reward", 1, [{"id": "CARD.Z"}])) is None
    assert pol.checks[-1]["ok"] is False


def test_choose_a_card_screens_pick_what_cards_gained_records():
    # Room Full of Cheese: card_choices lists only the cards NOT picked.
    rec = _record(_floor("unknown", "event",
                         card_choices=[{"card": {"id": "CARD.X"}, "was_picked": False}],
                         cards_gained=[{"id": "CARD.P"}, {"id": "CARD.Q"}]))
    pol = RR.RunReplay(rec)
    opts = [{"id": "CARD.X"}, {"id": "CARD.Q"}, {"id": "CARD.P"}]
    # in the order cards_gained lists them: the order they join the deck
    assert pol(_decision("select_cards", 1, opts, min=2, max=2)) == [2, 1]


def test_two_card_rewards_on_a_floor_are_matched_by_what_they_offer():
    rec = _record(_floor("monster", card_choices=[
        {"card": {"id": "CARD.A"}, "was_picked": True}, {"card": {"id": "CARD.B"}, "was_picked": False},
        {"card": {"id": "CARD.C"}, "was_picked": False}, {"card": {"id": "CARD.D"}, "was_picked": True}]))
    pol = RR.RunReplay(rec)
    assert pol(_decision("card_reward", 1, [{"id": "CARD.C"}, {"id": "CARD.D"}])) == 1
    assert pol(_decision("card_reward", 1, [{"id": "CARD.B"}, {"id": "CARD.A"}])) == 1
    assert all(c["ok"] for c in pol.checks)


def test_the_upgraded_copy_is_the_one_a_later_deck_shows_upgraded():
    rec = _record(_floor("rest_site", upgraded_cards=["CARD.STONE_ARMOR"]))
    pol = RR.RunReplay(rec)
    pol.deck_hint = lambda floor: [{"id": "CARD.STONE_ARMOR", "upgrades": 0, "floor": 5},
                                   {"id": "CARD.STONE_ARMOR", "upgrades": 1, "floor": 6}]
    opts = [{"id": "CARD.STONE_ARMOR", "upgrades": 0, "floor": 5},
            {"id": "CARD.STONE_ARMOR", "upgrades": 0, "floor": 6}]
    assert pol(_decision("select_cards", 1, opts, min=1, max=1)) == [1]


def test_an_enchanted_copy_is_the_one_from_the_recorded_floor():
    rec = _record(_floor("unknown", "event", cards_enchanted=[
        {"card": {"id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 4}, "enchantment": "ENCHANTMENT.SPIRAL"}]))
    pol = RR.RunReplay(rec)
    opts = [{"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 1},
            {"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 4}]
    assert pol(_decision("select_cards", 1, opts, min=1, max=1)) == [1]


def test_copies_alike_but_for_their_place_follow_a_later_deck():
    rec = _record(_floor("unknown", "event", cards_enchanted=[
        {"card": {"id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1}, "enchantment": "ENCHANTMENT.SPIRAL"}]))
    pol = RR.RunReplay(rec)
    pol.deck_hint = lambda floor: [
        {"id": "CARD.STRIKE_SILENT", "upgrades": 0, "floor": 1},
        {"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 1},
        {"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 1, "enchantment": "SPIRAL"}]
    opts = [{"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 1},
            {"id": "CARD.DEFEND_SILENT", "upgrades": 0, "floor": 1}]
    assert pol(_decision("select_cards", 1, opts, min=1, max=1)) == [1]


def test_a_removal_takes_the_copy_with_the_recorded_upgrades():
    rec = _record(_floor("shop", cards_removed=[{"id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1}]))
    pol = RR.RunReplay(rec)
    opts = [{"id": "CARD.STRIKE_REGENT", "upgrades": 1, "floor": 1},
            {"id": "CARD.STRIKE_REGENT", "upgrades": 0, "floor": 1}]
    assert pol(_decision("select_cards", 1, opts, min=1, max=1)) == [1]


def test_card_rewards_are_opened_in_the_order_the_record_lists_them():
    rec = _record(_floor("monster", card_choices=[
        {"card": {"id": "CARD.A"}, "was_picked": True}, {"card": {"id": "CARD.B"}, "was_picked": False},
        {"card": {"id": "CARD.C"}, "was_picked": True}, {"card": {"id": "CARD.D"}, "was_picked": False}]))
    pol = RR.RunReplay(rec)
    opts = [{"type": "GoldReward"}, {"type": "CardReward", "cards": ["CARD.D", "CARD.C"]},
            {"type": "CardReward", "cards": ["CARD.B", "CARD.A"]}]
    assert pol(_decision("rewards", 1, opts)) == [0, 2, 1]


def test_the_removed_copy_is_the_one_a_later_deck_no_longer_has():
    rec = _record(_floor("shop", cards_removed=[{"id": "CARD.STRIKE_IRONCLAD"}]))
    pol = RR.RunReplay(rec)
    pol.deck_hint = lambda floor: [{"id": "CARD.STRIKE_IRONCLAD", "upgrades": 0, "floor": 1}]
    opts = [{"id": "CARD.STRIKE_IRONCLAD", "upgrades": 0, "floor": 1},
            {"id": "CARD.STRIKE_IRONCLAD", "upgrades": 0, "floor": 9}]
    assert pol(_decision("select_cards", 1, opts, min=1, max=1)) == [1]


def test_rewards_take_gold_cards_and_only_the_recorded_relics_and_potions():
    rec = _record(_floor("elite",
                         relic_choices=[{"choice": "RELIC.R", "was_picked": True}],
                         potion_choices=[{"choice": "POTION.P", "was_picked": False}]))
    pol = RR.RunReplay(rec)
    opts = [{"type": "GoldReward"}, {"type": "RelicReward", "relic": "RELIC.R"},
            {"type": "PotionReward", "potion": "POTION.P"}, {"type": "CardReward"}]
    assert pol(_decision("rewards", 1, opts)) == [0, 1, 3]
    assert all(c["ok"] for c in pol.checks)


def test_relics_are_taken_in_the_order_the_player_took_them():
    rec = _record(_floor("ancient", "event", relic_choices=[
        {"choice": "RELIC.SMALL_CAPSULE", "was_picked": True},
        {"choice": "RELIC.RED_MASK", "was_picked": True},
        {"choice": "RELIC.NEW_LEAF", "was_picked": True}]))
    pol = RR.RunReplay(rec)
    opts = [{"type": "RelicReward", "relic": r}
            for r in ("RELIC.NEW_LEAF", "RELIC.SMALL_CAPSULE", "RELIC.RED_MASK")]
    assert pol(_decision("rewards", 1, opts)) == [1, 2, 0]


class _Belt:
    def __init__(self):
        self.removed = []

    def remove_potion(self, p):
        self.removed.append(p)


def test_a_full_belt_throws_the_recorded_discard_away_before_the_new_potion():
    rec = _record(_floor("monster", potion_choices=[{"choice": "POTION.NEW", "was_picked": True}],
                         potion_discarded=["POTION.OLD"]))
    pol = RR.RunReplay(rec)
    pol.env = _Belt()
    d = _decision("rewards", 1, [{"type": "PotionReward", "potion": "POTION.NEW"}])
    d["state"].update(potion_slots=2, potions=["POTION.OLD", "POTION.KEEP"])
    assert pol(d) == [0]
    assert pol.env.removed == ["POTION.OLD"]


def test_potions_drunk_in_a_skipped_fight_leave_the_belt_before_its_rewards():
    rec = _record(_floor("monster", potion_choices=[{"choice": "POTION.NEW", "was_picked": True}],
                         potion_used=["POTION.DRUNK"]))
    pol = RR.RunReplay(rec)
    pol.env = _Belt()
    d = _decision("rewards", 1, [{"type": "PotionReward", "potion": "POTION.NEW"}])
    d["state"].update(potion_slots=2, potions=["POTION.DRUNK", "POTION.KEEP"])
    assert pol(d) == [0]
    assert pol.env.removed == ["POTION.DRUNK"]


def test_a_played_fight_spends_its_own_potions_and_the_rest_come_off_by_hand():
    # Drunk two: BLOCK in the fight (the game spent it), BLOOD after it.
    rec = _record(_floor("monster", potion_used=["POTION.BLOCK", "POTION.BLOOD"]))
    pol = RR.RunReplay(rec)
    pol.env = _Belt()
    pol.spent_in_fight = lambda floor, now: collections.Counter(["POTION.BLOCK"])
    d = _decision("rewards", 1, [{"type": "GoldReward"}])
    d["state"].update(potions=["POTION.BLOOD"])
    pol(d)
    assert pol.env.removed == ["POTION.BLOOD"]


def test_the_floor_the_player_died_on_stops_the_replay():
    rec = _record(_floor("monster"), _floor("elite"), win=False)
    pol = RR.RunReplay(rec)
    with pytest.raises(RR.StopReplay):
        pol(_decision("rewards", 2, [{"type": "GoldReward"}]))


def test_a_shop_checks_its_stock_and_buys_the_record():
    rec = _record(_floor("shop",
                         relic_choices=[{"choice": "RELIC.R", "was_picked": True}],
                         potion_choices=[{"choice": "POTION.P", "was_picked": False}],
                         card_choices=[{"card": {"id": "CARD.U"}, "was_picked": False}],
                         cards_gained=[{"id": "CARD.B"}], bought_relics=["RELIC.R"]))
    pol = RR.RunReplay(rec)
    stock = [{"kind": "relic", "item": "RELIC.R", "cost": 150},
             {"kind": "potion", "item": "POTION.P", "cost": 50},
             {"kind": "card", "item": "CARD.U", "cost": 50},
             {"kind": "card", "item": "CARD.B+", "cost": 75}]
    first = pol(_decision("shop", 1, stock, stock=stock))
    assert stock[first]["item"] == "CARD.B+"        # cards before relics
    second = pol(_decision("shop", 1, stock[:3], stock=stock[:3]))
    assert stock[second]["item"] == "RELIC.R"
    assert pol(_decision("shop", 1, stock[1:3], stock=stock[1:3])) is None
    assert {c["kind"] for c in pol.checks} == {"shop_relics", "shop_potions", "shop_cards"}
    assert all(c["ok"] for c in pol.checks)


def test_a_potion_drunk_in_a_shop_leaves_the_belt_before_buying():
    rec = _record(_floor("shop", bought_potions=["POTION.NEW"], potion_used=["POTION.OLD"]))
    pol = RR.RunReplay(rec)
    pol.env = _Belt()
    stock = [{"kind": "potion", "item": "POTION.NEW", "cost": 50}]
    assert pol(_decision("shop", 1, stock, stock=stock)) == 0
    assert pol.env.removed == ["POTION.OLD"]


def test_a_relic_that_changes_prices_is_bought_first():
    rec = _record(_floor("shop", cards_gained=[{"id": "CARD.B"}],
                         bought_relics=["RELIC.MEMBERSHIP_CARD"]))
    pol = RR.RunReplay(rec)
    stock = [{"kind": "card", "item": "CARD.B", "cost": 75},
             {"kind": "relic", "item": "RELIC.MEMBERSHIP_CARD", "cost": 150}]
    assert pol(_decision("shop", 1, stock, stock=stock)) == 1


def test_the_route_follows_the_recorded_room_types():
    rec = _record(_floor("ancient", "event"), _floor("monster"), _floor("rest_site"))

    class Env:
        def map_graph(self):
            return {(3, 0): {"type": "Ancient", "children": [(1, 1), (5, 1)]},
                    (1, 1): {"type": "Monster", "children": [(1, 2)]},
                    (5, 1): {"type": "Monster", "children": [(5, 2)]},
                    (1, 2): {"type": "Shop", "children": []},
                    (5, 2): {"type": "RestSite", "children": []}}

        def current_coord(self):
            return (3, 0)

    pol = RR.RunReplay(rec)
    pol.env = Env()
    opts = [{"type": "Monster", "col": 1, "row": 1}, {"type": "Monster", "col": 5, "row": 1}]
    assert pol(_decision("map", 1, opts)) == 1


def test_after_a_floor_deck_upgrades_and_relics_are_checked_then_hp_and_gold_pinned(monkeypatch):
    rec = _record(_floor("rest_site", upgraded_cards=["CARD.BASH"], current_gold=120,
                         current_hp=61, potion_used=["POTION.X"]),
                  relics=[("RELIC.BURNING_BLOOD", 1)])

    class Env:
        def __init__(self):
            self.gold = self.hp = None
            self.removed = []

        def set_gold(self, g):
            self.gold = g

        def set_hp(self, h):
            self.hp = h

        def remove_potion(self, p):
            self.removed.append(p)

    after = {"floor": 1, "max_hp": 80, "gold": 120,
             "deck": ["CARD.STRIKE_IRONCLAD", "CARD.BASH+"], "relics": ["RELIC.BURNING_BLOOD"],
             "potions": ["POTION.X"]}
    pol = RR.RunReplay(rec)
    pol.prev_deck = collections.Counter(["CARD.STRIKE_IRONCLAD", "CARD.BASH"])
    pol.prev_plus = collections.Counter()
    pol.prev_relics = collections.Counter(["RELIC.BURNING_BLOOD"])
    env = Env()
    monkeypatch.setattr(RR, "env_summary", lambda _env: after)
    pol.after_floor(env)
    kinds = {c["kind"]: c["ok"] for c in pol.checks}
    assert kinds == {"deck": True, "upgrades": True, "relics": True, "max_hp": True, "gold": True}
    assert (env.gold, env.hp, env.removed) == (120, 61, ["POTION.X"])


def _cs(context, last=None, cards=None):
    c = {"checksum": {"id": 0, "value": 0}, "context": context}
    if last is not None:
        c["full_state"] = {"last_executed_action_id": last,
                           "players": [{"piles": [{"cards": [{}] * cards}]}]}
    return c


def _play(card):
    return {"event_type": "GameAction", "action": {"type": "NetPlayCardAction", "card_id": card}}


def _turn_end():
    return [{"event_type": "GameAction", "action": {"type": "NetEndPlayerTurnAction"}},
            {"event_type": "GameAction", "action": {"type": "NetReadyToBeginEnemyTurnAction"}}]


def _played(card, last, cards):
    return _cs(f"finished action execution PlayCardAction card: CARD.{card} (1) index: 0", last, cards)


def test_a_reload_to_mid_turn_drops_what_came_after_its_checkpoint():
    # Reloaded to just after X: Y and the Power Z were abandoned, W and V kept.
    decoded = {
        "checksums": [_cs("After player turn start"),
                      _played("STRIKE_SILENT", 10, 20), _played("DEFEND_SILENT", 11, 20),
                      _played("ACCURACY", 12, 20),   # a played Power leaves every pile
                      _played("NEUTRALIZE", 11, 20), _played("STRIKE_SILENT", 12, 20)],
        "events": [_play("X"), _play("Y"), _play("Z"), _play("W"), _play("V")]}
    points = {}
    events, checksums, card_ids = RR.reloads(decoded, points)
    assert (events, checksums) == ({1, 2}, {2, 3})
    assert card_ids == {3: 1}          # one card made in the abandoned actions
    assert points == {3: 3}            # play resumes at W; Z's state was the last abandoned


def test_a_reload_from_the_enemy_turn_restarts_the_player_turn():
    decoded = {
        "checksums": [_cs("After player turn start"), _played("STRIKE_IRONCLAD", 5, 10),
                      _played("STRIKE_IRONCLAD", 6, 10), _cs("After player turn phase one end"),
                      _cs("After enemy turn start"), _cs("After enemy turn end"),
                      _cs("After player turn start"), _played("BASH", 5, 10)],
        "events": [_play("A"), _play("B"), *_turn_end(), _play("C")]}
    points = {}
    events, checksums, card_ids = RR.reloads(decoded, points)
    assert events == {0, 1, 2, 3}
    assert checksums == {1, 2, 3, 4, 5, 6}
    assert card_ids == {}
    assert points == {4: 6}


def test_a_capture_without_a_reload_drops_nothing():
    decoded = {"checksums": [_cs("After player turn start"), _played("BASH", 5, 10),
                             _played("BASH", 6, 10)],
               "events": [_play("A"), _play("B")]}
    assert RR.reloads(decoded) == (set(), set(), {})


def test_captures_belong_to_the_run_with_the_same_start_time(tmp_path):
    rec = _record(_floor("ancient", "event"), _floor("monster"))
    rec["map_point_history"][0][1]["rooms"][0]["model_id"] = "ENCOUNTER.X"
    rec["start_time"] = 100
    for h, start in (("aaa", 100), ("bbb", 200)):     # bbb: another run on this seed
        (tmp_path / f"SYNTHETIC1-001_upload_{h}.json").write_text('{"encounter": "ENCOUNTER.X"}')
        (tmp_path / f"SYNTHETIC1-001_mcr_{h}.mcr").write_bytes(b"")
        (tmp_path / f"SYNTHETIC1-001_save_{h}.save").write_text(f'{{"start_time": {start}}}')
    caps = RR.find_captures(rec, tmp_path)
    assert list(caps) == [1] and caps[1]["mcr"].endswith("_aaa.mcr")


def test_a_transformed_card_carries_its_upgrade_out_of_the_upgrade_check(monkeypatch):
    rec = _record(_floor("ancient", "event", cards_transformed=[
        {"original_card": {"id": "CARD.NEUTRALIZE", "current_upgrade_level": 1},
         "final_card": {"id": "CARD.SUPPRESS", "current_upgrade_level": 1}}]))

    class Env:
        def set_gold(self, g): pass
        def set_hp(self, h): pass
        def remove_potion(self, p): pass

    pol = RR.RunReplay(rec)
    pol.prev_deck = collections.Counter(["CARD.NEUTRALIZE"])
    pol.prev_plus = collections.Counter(["CARD.NEUTRALIZE"])
    pol.prev_relics = collections.Counter()
    monkeypatch.setattr(RR, "env_summary", lambda _env: {
        "floor": 1, "max_hp": 80, "gold": 99, "deck": ["CARD.SUPPRESS+"], "relics": [], "potions": []})
    pol.after_floor(Env())
    assert {c["kind"]: c["ok"] for c in pol.checks}["upgrades"]


def test_a_card_goes_before_war_paint_when_only_that_reproduces_its_upgrades():
    rec = _record(_floor("elite", upgraded_cards=["CARD.DEFEND_IRONCLAD", "CARD.FLAME_BARRIER"],
                         relic_choices=[{"choice": "RELIC.WAR_PAINT", "was_picked": True}],
                         card_choices=[{"card": {"id": "CARD.INFERNAL_BLADE"}, "was_picked": True}]))

    class Env:
        def predict_upgrades(self, relic_i, card_i=None, card_id=None):
            if card_id == "CARD.INFERNAL_BLADE":      # one more Skill shifts the shuffle
                return ["CARD.FLAME_BARRIER", "CARD.DEFEND_IRONCLAD"]
            return ["CARD.DEFEND_IRONCLAD", "CARD.RAGE"]

    pol = RR.RunReplay(rec)
    pol.env = Env()
    opts = [{"type": "GoldReward"}, {"type": "RelicReward", "relic": "RELIC.WAR_PAINT"},
            {"type": "CardReward", "cards": ["CARD.THRASH", "CARD.INFERNAL_BLADE"]}]
    assert pol(_decision("rewards", 1, opts)) == [0, 2, 1]


def test_war_paint_stays_first_when_that_already_reproduces_its_upgrades():
    rec = _record(_floor("elite", upgraded_cards=["CARD.DEFEND_IRONCLAD"],
                         relic_choices=[{"choice": "RELIC.WAR_PAINT", "was_picked": True}],
                         card_choices=[{"card": {"id": "CARD.INFERNAL_BLADE"}, "was_picked": True}]))

    class Env:
        def predict_upgrades(self, relic_i, card_i=None, card_id=None):
            return ["CARD.DEFEND_IRONCLAD"]

    pol = RR.RunReplay(rec)
    pol.env = Env()
    opts = [{"type": "RelicReward", "relic": "RELIC.WAR_PAINT"},
            {"type": "CardReward", "cards": ["CARD.INFERNAL_BLADE"]}]
    assert pol(_decision("rewards", 1, opts)) == [0, 1]


def test_a_rest_site_takes_each_recorded_choice_then_leaves():
    rec = _record(_floor("rest_site", rest_site_choices=["HEAL", "SMITH"]))
    pol = RR.RunReplay(rec)
    opts = [{"id": "HEAL", "enabled": True}, {"id": "SMITH", "enabled": True}]
    assert pol(_decision("rest", 1, opts)) == 0
    assert pol(_decision("rest", 1, opts[1:], again=True)) == 0
    assert pol(_decision("rest", 1, opts[1:], again=True)) is None



def _state(last, energy, hand, hp):
    return {"last_executed_action_id": last,
            "creatures": [{"current_hp": h} for h in hp],
            "players": [{"energy": energy, "piles": [
                {"cards": [{"card": {"id": c, "upgrade_level": 0}, "energy_cost": None} for c in hand]},
                {"cards": []}, {"cards": []}]}]}


def _cs_state(context, state):
    return {"checksum": {"id": 0, "value": 0}, "context": context, "full_state": state}


def test_a_reload_hidden_by_a_resume_id_shows_as_a_play_the_state_before_cannot_make():
    # 80DUXNMVL72T floor 2's shape: saved after the second Defend, played
    # Strike (action 5), reloaded, played Survivor (5 again, its resume 6)
    # for the last energy, which the state after Strike no longer had.
    decoded = {
        "checksums": [
            _cs_state(TURN, _state(None, 3, ["STRIKE_SILENT", "DEFEND_SILENT", "SURVIVOR"], [50, 29])),
            _cs_state(PLAYED + "DEFEND_SILENT (1) index: 0",
                      _state(4, 1, ["STRIKE_SILENT", "SURVIVOR"], [50, 29])),
            _cs_state(PLAYED + "STRIKE_SILENT (2) index: 1", _state(5, 0, ["SURVIVOR"], [50, 23])),
            _cs_state(PLAYED + "SURVIVOR (3) index: 2", _state(6, 0, [], [50, 29]))],
        "events": [_play("D"), _play("S"), _play("V")]}
    assert RR.reloads(decoded) == ({1}, {2}, {})


def test_a_free_card_the_state_before_could_not_pay_for_is_no_reload():
    # The state carries on from the checksum before (the enemy's HP), so a
    # play the energy cannot explain is a cost the state does not show.
    decoded = {
        "checksums": [
            _cs_state(PLAYED + "DEFEND_SILENT (1) index: 0",
                      _state(4, 1, ["STRIKE_SILENT", "DEFEND_SILENT"], [50, 29])),
            _cs_state(PLAYED + "STRIKE_SILENT (2) index: 1", _state(5, 0, ["DEFEND_SILENT"], [50, 23])),
            _cs_state(PLAYED + "DEFEND_SILENT (3) index: 2", _state(6, 0, [], [50, 23]))],
        "events": [_play("D"), _play("S"), _play("D2")]}
    assert RR.reloads(decoded) == (set(), set(), {})


TURN = "After player turn start"
PLAYED = "finished action execution PlayCardAction card: CARD."


class _Stale:
    """A RunEnv whose "?" odds and chest picker draw from a replaced set."""

    def __init__(self, counters):
        self.odds_stale = True
        self.counters = counters
        self.continued_at = None

    def rng_counter(self, name):
        return self.counters[name]

    def continue_run(self):
        self.odds_stale = False


def _capture_replay(rec, captures):
    pol = RR.CaptureReplay(rec, None)
    pol.captures = captures
    return pol


def test_a_continue_comes_before_the_last_stale_draws_the_next_capture_shows():
    rec = _record(_floor("unknown", "event"), _floor("unknown", "event"), _floor("monster"))
    pol = _capture_replay(rec, {2: {"counters": {"UnknownMapPoint": 1, "TreasureRoomRelics": 0}}})
    env = _Stale({"UnknownMapPoint": 0, "TreasureRoomRelics": 0})
    pol.place_continue(env, 1)
    assert env.odds_stale              # floor 1's roll stayed hidden
    pol.place_continue(env, 2)
    assert not env.odds_stale          # floor 2's roll is the one the capture shows


def test_a_chest_after_a_continue_moves_its_counter_too():
    rec = _record(_floor("unknown", "event"), _floor("treasure"), _floor("monster"))
    pol = _capture_replay(rec, {2: {"counters": {"UnknownMapPoint": 0, "TreasureRoomRelics": 1}}})
    env = _Stale({"UnknownMapPoint": 0, "TreasureRoomRelics": 0})
    pol.place_continue(env, 1)
    assert env.odds_stale
    pol.place_continue(env, 2)
    assert not env.odds_stale


def test_no_continue_while_the_next_capture_shows_the_counters_still():
    rec = _record(_floor("unknown", "event"), _floor("monster"))
    pol = _capture_replay(rec, {1: {"counters": {"UnknownMapPoint": 3, "TreasureRoomRelics": 0}}})
    env = _Stale({"UnknownMapPoint": 3, "TreasureRoomRelics": 0})
    pol.place_continue(env, 1)
    assert env.odds_stale


def test_dollys_mirror_copy_is_not_counted_as_bought():
    rec = _record(_floor("shop", cards_gained=[{"id": "CARD.B"}, {"id": "CARD.B"}],
                         bought_relics=["RELIC.DOLLYS_MIRROR"],
                         relic_choices=[{"choice": "RELIC.DOLLYS_MIRROR", "was_picked": True}]))
    pol = RR.RunReplay(rec)
    stock = [{"kind": "card", "item": "CARD.B", "cost": 75},
             {"kind": "relic", "item": "RELIC.DOLLYS_MIRROR", "cost": 200}]
    assert pol(_decision("shop", 1, stock, stock=stock)) == 0
    assert pol(_decision("shop", 1, stock[1:], stock=stock[1:])) == 0
    assert all(c["ok"] for c in pol.checks)
    copy = pol(_decision("select_cards", 1, [{"id": "CARD.A"}, {"id": "CARD.B"}], min=1, max=1))
    assert copy == [1]


def test_a_shop_selection_is_for_what_was_just_bought():
    rec = _record(_floor("shop", bought_relics=["RELIC.ROYAL_STAMP"],
                         cards_removed=[{"id": "CARD.STRIKE"}],
                         cards_enchanted=[{"card": {"id": "CARD.NEUTRALIZE"}}]))
    pol = RR.RunReplay(rec)
    stock = [{"kind": "relic", "item": "RELIC.ROYAL_STAMP", "cost": 150},
             {"kind": "card_removal", "item": None, "cost": 75}]
    deck = [{"id": "CARD.STRIKE", "upgrades": 0}, {"id": "CARD.NEUTRALIZE", "upgrades": 0}]
    assert pol(_decision("shop", 1, stock, stock=stock)) == 0
    assert pol(_decision("select_cards", 1, deck, min=1, max=1)) == [1]   # the stamp
    assert pol(_decision("shop", 1, stock[1:], stock=stock)) == 0
    assert pol(_decision("select_cards", 1, deck, min=1, max=1)) == [0]   # the removal


def test_a_modded_card_stops_the_replay_after_its_floor():
    rec = _record(_floor("monster", cards_gained=[{"id": "CARD.MODDED"}]), _floor("monster"))
    pol = RR.RunReplay(rec)
    assert pol.unreplayable == {1}
    pol.stats(1)
    with pytest.raises(RR.StopReplay, match="modded content on floor 1"):
        pol.stats(2)


def test_a_card_a_skipped_fight_took_leaves_the_deck(monkeypatch):
    rec = _record(_floor("monster", cards_removed=[{"id": "CARD.ESCAPE_PLAN"}]))

    class Env:
        removed = []

        def remove_card(self, c):
            self.removed.append(c)
            deck.remove(c)
            return True

        set_gold = set_hp = remove_potion = lambda self, *a: None

    deck = ["CARD.STRIKE", "CARD.ESCAPE_PLAN"]
    pol = RR.RunReplay(rec)
    pol.prev_deck = collections.Counter(deck)
    pol.prev_plus, pol.prev_relics = collections.Counter(), collections.Counter()
    monkeypatch.setattr(RR, "env_summary", lambda _env: {
        "floor": 1, "max_hp": 80, "gold": 99, "deck": list(deck), "relics": [], "potions": []})
    env = Env()
    pol.after_floor(env)
    assert env.removed == ["CARD.ESCAPE_PLAN"]
    assert {c["kind"]: c["ok"] for c in pol.checks}["deck"]


def test_a_lords_parasol_shop_compares_only_what_it_left():
    rec = _record(_floor("shop",
                         relic_choices=[{"choice": "RELIC.R", "was_picked": True}],
                         potion_choices=[{"choice": "POTION.P", "was_picked": True}],
                         bought_relics=["RELIC.R"], bought_potions=["POTION.P"]))
    pol = RR.RunReplay(rec)
    stock = [{"kind": "potion", "item": "POTION.P", "cost": 50}]     # the belt was full
    d = _decision("shop", 1, stock, stock=stock)
    d["state"]["relics"] = ["RELIC.LORDS_PARASOL"]
    assert pol(d) == 0
    assert all(c["ok"] for c in pol.checks)


def test_a_card_given_back_is_left_when_the_record_left_it():
    rec = _record(_floor("monster", card_choices=[
        {"card": {"id": "CARD.ESCAPE_PLAN", "floor_added_to_deck": 5}, "was_picked": False},
        {"card": {"id": "CARD.UP_MY_SLEEVE"}, "was_picked": False}]))
    pol = RR.RunReplay(rec)
    opts = [{"type": "GoldReward", "gold": 15},
            {"type": "SpecialCardReward", "card": "CARD.ESCAPE_PLAN"}]
    assert pol(_decision("rewards", 1, opts)) == [0]


class _Map:
    """A map where only a jump reaches the recorded rest site."""

    def __init__(self, free):
        self.free = free

    def map_graph(self):
        return {(3, 0): {"type": "Ancient", "children": [(1, 1)]},
                (1, 1): {"type": "Monster", "children": [(1, 2)]},
                (1, 2): {"type": "Shop", "children": []},
                (5, 2): {"type": "RestSite", "children": []}}

    def current_coord(self):
        return (3, 0)

    def free_travels(self):
        return self.free


def test_winged_boots_reach_a_room_the_paths_do_not():
    rec = _record(_floor("ancient", "event"), _floor("monster"), _floor("rest_site"))
    pol = RR.RunReplay(rec)
    pol.env = _Map(free=1)
    assert pol(_decision("map", 1, [{"type": "Monster", "col": 1, "row": 1}])) == 0
    assert (5, 2) in pol.path
    pol = RR.RunReplay(rec)
    pol.env = _Map(free=0)
    with pytest.raises(RR.StopReplay):
        pol(_decision("map", 1, [{"type": "Monster", "col": 1, "row": 1}]))


def test_the_route_is_where_a_later_capture_says_the_player_went():
    rec = _record(_floor("ancient", "event"), _floor("monster"), _floor("monster"))
    pol = _capture_replay(rec, {2: {"visited": [(3, 0), (5, 1), (5, 2)]}})
    opts = [{"type": "Monster", "col": 1, "row": 1}, {"type": "Monster", "col": 5, "row": 1}]
    assert pol(_decision("map", 1, opts)) == 1


def _full(hp=40, energy=3, block=0, hand=(), monsters=(), orbs=(), choice=5, last=10):
    card = lambda c: {"card": {"id": c, "upgrade_level": 0}}
    return {"last_executed_action_id": last, "next_choice_ids": [choice],
            "creatures": [{"current_hp": hp, "max_hp": 80, "block": block}]
            + [{"monster_id": m, "current_hp": h, "max_hp": mx, "block": 0} for m, h, mx in monsters],
            "players": [{"energy": energy, "gold": 99, "stars": 0, "orbs": list(orbs),
                         "piles": [{"cards": [card(c) for c in hand]}] + [{"cards": []} for _ in range(4)]}]}


def test_a_jump_the_recording_made_becomes_the_console_commands_that_make_it():
    before = _full(hp=4, energy=3)
    want = _full(hp=70, energy=12, hand=["LEADING_STRIKE"])
    got = _full(hp=4, energy=2)
    assert RR.console_cmds(want, got, before) == ["energy 10", "heal 66", "card LEADING_STRIKE Hand"]


def test_hp_our_engine_lost_and_the_player_did_not_is_no_console_heal():
    # The recording's HP went down (37 -> 30); ours went further: an engine
    # defect, never explained away as a heal.
    assert RR.console_cmds(_full(hp=30), _full(hp=20), _full(hp=37)) is None


def test_a_gap_outside_what_commands_make_is_no_console():
    # A card that moved from hand to discard is play, not a command.
    want, got = _full(energy=4), _full(energy=3, hand=["STRIKE"])
    want["players"][0]["piles"][2]["cards"] = [{"card": {"id": "STRIKE", "upgrade_level": 0}}]
    assert RR.console_cmds(want, got, _full(energy=2, hand=["STRIKE"])) is None
    want = _full(energy=4, last=11)
    assert RR.console_cmds(want, _full(energy=3, last=10), _full(energy=2)) is None


class _Act:
    def __init__(self, name):
        self.name = name

    def GetType(self):
        return type(self.name, (), {"Name": self.name})


class _Env:
    def __init__(self, n, next_id=0):
        self.checksums = [{"value": 0}] * n
        self.replay = {"checksum_start": 0}
        self._next = next_id
        self.picked = None

    def next_action_id(self):
        return self._next

    def select_globally(self, cards):
        self.picked = cards
        return "scope"


def _rec(context, fs):
    return {"context": context, "full_state": fs, "checksum": {"value": 1}}


def test_an_enemy_dead_at_turn_end_with_nothing_to_kill_it_is_a_console_kill():
    seg = lambda h: _full(monsters=[("SEG_FRONT", h, 46), ("SEG_BACK", 30, 43)])
    recorded = [_rec(RR.PLAY + "SHIV (1)", seg(46)), _rec(RR.TURN_END, seg(0))]
    fill = RR.ConsoleFill(recorded)
    fill.checked = 1
    assert fill.killed_at_turn_end(_Env(1), _Act("EndPlayerTurnAction")) == ["kill 0"]
    assert fill.killed_at_turn_end(_Env(1), _Act("PlayCardAction")) is None


def test_no_console_kill_for_an_enemy_already_hurt_or_a_player_with_orbs():
    hurt = [_rec(RR.PLAY + "SHIV (1)", _full(monsters=[("A", 20, 46)])),
            _rec(RR.TURN_END, _full(monsters=[("A", 0, 46)]))]
    fill = RR.ConsoleFill(hurt)
    fill.checked = 1
    assert fill.killed_at_turn_end(_Env(1), _Act("EndPlayerTurnAction")) is None
    orbs = [_rec(RR.PLAY + "SHIV (1)", _full(monsters=[("A", 46, 46)], orbs=["LIGHTNING"])),
            _rec(RR.TURN_END, _full(monsters=[("A", 0, 46)], orbs=["LIGHTNING"]))]
    fill = RR.ConsoleFill(orbs)
    fill.checked = 1
    assert fill.killed_at_turn_end(_Env(1), _Act("EndPlayerTurnAction")) is None


def test_a_choice_that_took_no_choice_id_is_answered_as_the_global_selector():
    recorded = [_rec(RR.PLAY + "ESCAPE_PLAN (1)", _full(hand=["BACKFLIP"], last=101)),
                _rec(RR.FINISHED + "UsePotionAction 1", _full(hand=["BACKFLIP", "ENVENOM"], last=102))]
    env = _Env(1, next_id=102)
    assert RR.ConsoleFill(recorded).global_selection(env, _Act("UsePotionAction")) == "scope"
    assert env.picked == {"ENVENOM"}
    # The ordinary case: the choice took id 5.
    recorded[1]["full_state"]["next_choice_ids"] = [6]
    assert RR.ConsoleFill(recorded).global_selection(_Env(1, 102), _Act("UsePotionAction")) is None


def test_a_reload_from_inside_an_action_undoes_it_and_skips_its_id():
    # Shiv 22 (action 135) is played, then a reload restores the state from
    # inside that action: Shiv 22 is back in hand, and the next action is 136.
    def fs(last, hand, exhaust):
        card = lambda c: {"card": {"id": c, "upgrade_level": 0}}
        return {"last_executed_action_id": last, "creatures": [],
                "players": [{"energy": 3, "piles": [{"cards": [card(c) for c in hand]}, {"cards": []},
                                                    {"cards": []}, {"cards": [card(c) for c in exhaust]},
                                                    {"cards": []}]}]}
    play = lambda c, i: {"event_type": "GameAction", "action": {"type": "NetPlayCardAction",
                                                                "card_id": c, "combat_card_index": i}}
    decoded = {
        "checksums": [
            {"context": RR.TURN_START, "full_state": None},
            {"context": RR.PLAY + "LEADING_STRIKE (1)", "full_state": fs(134, ["SHIV", "SHIV"], [])},
            {"context": RR.PLAY + "SHIV (1)", "full_state": fs(135, ["SHIV"], ["SHIV"])},
            {"context": RR.PLAY + "SHIV (1)", "full_state": fs(136, [], ["SHIV", "SHIV"])},
            {"context": RR.PLAY + "CLOAK_AND_DAGGER (1)", "full_state": fs(136, ["SHIV", "SHIV", "SHIV"], [])},
        ],
        "events": [play("LEADING_STRIKE", 13), play("SHIV", 22), play("SHIV", 23),
                   play("CLOAK_AND_DAGGER", 7)],
    }
    action_ids = {}
    assert RR.reloads(decoded, None, action_ids) == ({1, 2}, {2, 3}, {})
    assert action_ids == {3: 1}


def test_a_reload_into_an_earlier_turn_drops_that_turns_end_and_the_enemy_turn():
    # Turn 16 ends, the enemy acts, turn 17 plays a Shiv (action 688); the
    # player reloads into turn 16's play phase and drinks a potion (686).
    def fs(last, turn, phase):
        return {"last_executed_action_id": last, "creatures": [],
                "players": [{"energy": 0, "turn_number": turn, "phase": phase,
                             "piles": [{"cards": []}]}]}
    act = lambda t: {"event_type": "GameAction", "action": {"type": t}}
    decoded = {
        "checksums": [
            {"context": RR.PLAY + "SHIV (1)", "full_state": fs(685, 16, "Play")},
            {"context": RR.TURN_END, "full_state": fs(None, 16, "End")},
            {"context": "After enemy turn start", "full_state": fs(None, 16, None)},
            {"context": RR.TURN_START, "full_state": fs(None, 17, "Start")},
            {"context": RR.PLAY + "SHIV (2)", "full_state": fs(688, 17, "Play")},
            {"context": RR.FINISHED + "UsePotionAction 1", "full_state": fs(686, 16, "Play")},
        ],
        "events": [act("NetPlayCardAction"), act("NetEndPlayerTurnAction"),
                   act("NetReadyToBeginEnemyTurnAction"), act("NetPlayCardAction"),
                   act("NetUsePotionAction")],
    }
    drop_ev, drop_cs, _ = RR.reloads(decoded)
    assert drop_cs == {1, 2, 3, 4}
    assert drop_ev == {1, 2, 3}
