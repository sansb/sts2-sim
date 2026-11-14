"""Replay a recorded .run through `run_env` and diff what the game offers.

A .run records every choice outside combat (map room types, event options,
card/relic/potion rewards, rest sites, shop purchases, upgrades, removals,
transforms) and HP and gold after each floor, but no combat actions and no
map coordinates. So the replay:

  * infers the path: the first route through the act's map whose room types
    match the recorded ones;
  * ends every fight at once through the game's own CreatureCmd.Kill
    (`combat_mode = "kill"`), so combat RNG streams differ from the record;
  * pins HP and gold to the recorded values after each floor, so later
    HP- and gold-gated choices see what the player saw;
  * makes each recorded choice, and records a check wherever the game's
    own offer can be compared with the record.

Checks (`kind`): event (the recorded option is offered), card_reward
(offered cards), relic_reward / potion_reward (offered relics / potions),
treasure (chest relic), shop_stock (cards, relics, potions stocked), rest
(the recorded option is enabled), deck and relics (this floor's change),
max_hp, gold (before pinning). A run the player lost stops at the floor they
died on, which kill mode would otherwise win. A check that
fails is a divergence: harness, unlock state or combat-RNG coupling, to be
told apart by reading it.

    venv/bin/python replay_run.py RUN_FILE [--captures DIR] [--out results.jsonl]
"""
import argparse
import collections
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))


# Relics overriding RelicModel.ModifyMerchantPrice in v0.111.0 (a TypeDef scan).
PRICE_RELICS = {"RELIC.MEMBERSHIP_CARD", "RELIC.THE_COURIER"}


class StopReplay(Exception):
    """The record has no more floors (the player died or the run ended)."""


class Handoff(Exception):
    """`replay_to` reached its floor: the run waits on the map before it."""


def snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).lower()


def card_id(c):
    return c["id"] if isinstance(c, dict) else c


class RunReplay:
    combat_mode = "kill"

    def __init__(self, record):
        self.record = record
        self.acts = record["map_point_history"]
        self.floors = [p for act in self.acts for p in act]
        self.checks = []
        self.path = None            # the inferred route for the current act
        self.cursor = {}            # per-floor consumption state
        self.unreplayable = set()   # floors whose outcome the record cannot drive
        self.sphere_floors = set()  # Crystal Sphere floors (clicks unrecorded)
        # A mod's card, relic or potion is recorded as *.MODDED: the run
        # stops being the game's from that floor on.
        self.modded_from = next((i + 1 for i, p in enumerate(self.floors)
                                 if '.MODDED"' in json.dumps(p)), None)
        if self.modded_from:
            self.unreplayable.add(self.modded_from)
        self.prev_deck = None
        self.prev_relics = None
        self.prev_plus = None

    def before_enter(self, env, floor):
        if getattr(self, "stop_before", None) == floor:
            raise Handoff(floor)

    # ------------------------------------------------------------ bookkeeping
    def rec(self, floor):
        if floor - 1 >= len(self.floors):
            raise StopReplay(floor)
        if self.modded_from and floor > self.modded_from:
            raise StopReplay(f"modded content on floor {self.modded_from}")
        return self.floors[floor - 1]

    def stats(self, floor):
        return self.rec(floor)["player_stats"][0]

    def check(self, floor, kind, ok, recorded=None, got=None):
        if floor in self.unreplayable and kind not in ("max_hp", "gold"):
            return
        if floor in self.sphere_floors and kind == "gold":
            return
        c = {"floor": floor, "kind": kind, "ok": bool(ok)}
        if not ok:
            c.update(recorded=recorded, got=got)
        self.checks.append(c)

    def take(self, floor, key):
        """A per-floor cursor over a recorded list (consumed in order)."""
        cur = self.cursor.setdefault(floor, {})
        if key not in cur:
            cur[key] = list(self.stats(floor).get(key) or [])
        return cur[key]

    # ---------------------------------------------------------------- policy
    def __call__(self, d):
        return getattr(self, "on_" + d["kind"])(d)

    def on_map(self, d):
        floor = d["state"]["floor"]
        opts = d["options"]
        if self.env.current_coord() is None or self.path is None or \
                not any((o["col"], o["row"]) in self.path for o in opts):
            self.path = self.infer_path(floor, opts)
        for i, o in enumerate(opts):
            if (o["col"], o["row"]) in self.path:
                return i
        raise StopReplay(f"no recorded route from floor {floor}")

    def infer_path(self, floor, opts):
        """The first route whose room types match the rest of this act's record."""
        graph = self.env.map_graph()
        # floors still to come in this act: the act holding the next floor
        nxt, n = floor + 1, 0
        for act in self.acts:
            if n + len(act) >= nxt:
                want = [p["map_point_type"] for p in act[nxt - 1 - n:]]
                break
            n += len(act)
        else:
            raise StopReplay(floor)

        # Winged Boots lets the player move to any point of the next row a
        # few times; a route uses those only where the paths do not fit.
        free = self.env.free_travels() if hasattr(self.env, "free_travels") else 0

        dead = set()

        def walk(coord, rest, free):
            if not rest:
                return [coord]
            if (coord, len(rest), free) in dead:
                return None
            kids = graph[coord]["children"]
            row = [k for k in graph if k[1] == coord[1] + 1 and k not in kids] if free else []
            for k, cost in [(k, 0) for k in kids] + [(k, 1) for k in row]:
                if snake(graph[k]["type"]) == rest[0]:
                    tail = walk(k, rest[1:], free - cost)
                    if tail is not None:
                        return [coord] + tail
            dead.add((coord, len(rest), free))
            return None

        for o in opts:
            c = (o["col"], o["row"])
            if snake(o["type"]) == want[0]:
                route = walk(c, want[1:], free)
                if route is not None:
                    return set(route)
        self.check(floor + 1, "map_path", False, want, [o["type"] for o in opts])
        raise StopReplay(f"no route matches the recorded room types after floor {floor}")

    def on_event(self, d):
        floor = d["state"]["floor"]
        opts = d["options"]
        live = [i for i, o in enumerate(opts) if not o["locked"]]
        pending = self.take(floor, "event_choices")
        cur = self.cursor[floor]
        if not pending and "_ancient" not in cur:
            # Some ancients record the pick only as ancient_choice.
            cur["_ancient"] = True
            pending += [{"title": c["title"]} for c in self.stats(floor).get("ancient_choice") or []
                        if c.get("was_chosen")]
        if pending:
            title = pending[0]["title"]
            key = title["key"].rsplit(".title", 1)[0]
            matches = [i for i in live
                       if opts[i]["key"] == key or opts[i]["key"].endswith("." + key)
                       or opts[i].get("relic") == "RELIC." + key
                       or opts[i].get("history") == title["key"]]
            # Options sharing a key differ by their text variables.
            want = {k: str(v.get("string_value") if v.get("type", "").endswith("String")
                           else v.get("decimal_value"))
                    for k, v in (pending[0].get("variables") or {}).items()}
            exact = [i for i in matches if want and all(
                str(opts[i].get("vars", {}).get(k)) in (w, w.rstrip("0").rstrip(".") if "." in w else w)
                for k, w in want.items())]
            pick = (exact or matches or [None])[0]
            if pick is not None:
                pending.pop(0)
                self.check(floor, "event", True)
                return pick
        # Options that do not save to choice history (dialogue, PROCEED).
        if len(live) == 1:
            return live[0]
        self.check(floor, "event", False, pending[:1], [o["key"] for o in opts])
        return live[0]

    def on_card_reward(self, d):
        floor = d["state"]["floor"]
        if self.died_here(floor):
            raise StopReplay(f"the player died on floor {floor}")
        got = [o["id"] for o in d["options"]]
        pending = self.take(floor, "card_choices")
        # Two rewards on one floor (The Hunt, Prayer Wheel) record their
        # cards in the order they were opened: find the offered set's chunk.
        at = next((k for k in range(0, max(len(pending) - len(got), 0) + 1)
                   if sorted(card_id(c["card"]) for c in pending[k:k + len(got)]) == sorted(got)), 0)
        chunk = pending[at:at + len(got)]
        del pending[at:at + len(got)]
        want = [card_id(c["card"]) for c in chunk]
        self.check(floor, "card_reward", sorted(want) == sorted(got), want, got)
        for c in chunk:
            if c["was_picked"] and card_id(c["card"]) in got:
                return got.index(card_id(c["card"]))
        return None

    def on_select_cards(self, d):
        """Upgrades, removals, transforms, enchants, and choose-a-card screens."""
        floor = d["state"]["floor"]
        st = self.stats(floor)
        targets = self.take(floor, "_select_targets")
        if not targets and "_select_built" not in self.cursor[floor]:
            self.cursor[floor]["_select_built"] = True
            def at(c):
                """The floor the card joined the deck and its upgrades, where recorded."""
                if not isinstance(c, dict):
                    return None, None
                return c.get("floor_added_to_deck"), c.get("current_upgrade_level", 0)
            targets += [("upgrade", card_id(c), None, None) for c in st.get("upgraded_cards") or []]
            targets += [("remove", card_id(c), *at(c)) for c in st.get("cards_removed") or []]
            targets += [("remove", card_id(c["original_card"]), *at(c["original_card"]))
                        for c in st.get("cards_transformed") or []]
            targets += [("enchant", card_id(c["card"]), at(c["card"])[0], None)
                        for c in st.get("cards_enchanted") or []]
            targets += [("pick", card_id(c["card"]), None, None) for c in st.get("card_choices") or []
                        if c.get("was_picked")]
            # Choose-a-card screens (Room Full of Cheese, Hefty Tablet, Lead
            # Paperweight) record the picks only as cards_gained; card_choices
            # then lists the cards not picked.
            targets += [("pick", card_id(c), None, None) for c in st.get("cards_gained") or []]
        opts = d["options"]
        picks = []
        # A shop selection is for what was just bought: a removal takes the
        # removed card, a relic's (Royal Stamp, Dolly's Mirror) any other.
        bought = self.cursor[floor].get("_select_for")
        if bought is not None:
            targets.sort(key=lambda t: (t[0] == "remove") != (bought == "card_removal"))
        # In the record's order: the selection is the order cards join the
        # deck (cards_gained lists them as the player picked them).
        for t in list(targets):
            if len(picks) >= d["max"]:
                break
            same = [i for i, o in enumerate(opts) if o["id"] == t[1] and i not in picks]
            if same:
                targets.remove(t)
                picks.append(self.which_copy(floor, t, same, opts))
        ok = len(picks) >= d["min"]
        self.check(floor, "select_cards", ok, [t[1] for t in targets], [o["id"] for o in opts])
        while len(picks) < d["min"]:
            picks.append(next(i for i in range(len(opts)) if i not in picks))
        return picks

    def which_copy(self, floor, target, same, opts):
        """Of several copies of one card, the one the player chose. The
        record names the copy for removals, transforms and enchants by the
        floor it joined the deck (and, for removals, its upgrades). Copies it
        cannot tell apart are found in a later deck: the copy changed, or the
        one gone, at the same place in deck order (the order a selection
        offers them in)."""
        action, cid, joined, upgrades = target
        cands = [i for i in same
                 if not (action == "enchant" and opts[i].get("enchantment"))
                 and not (action == "upgrade" and opts[i]["upgrades"])] or same
        if joined is not None:
            cands = [i for i in cands if opts[i].get("floor") == joined] or cands
        if upgrades is not None:
            cands = [i for i in cands if opts[i]["upgrades"] == upgrades] or cands
        deck = self.deck_hint(floor) if len(cands) > 1 else None
        if deck is None:
            return cands[0]
        later = [c for c in deck if c["id"] == cid]
        mine = [i for i, o in enumerate(opts) if o["id"] == cid]
        if action in ("upgrade", "enchant") and len(later) == len(mine):
            for i, c in zip(mine, later):
                if i in cands and (c["upgrades"] > opts[i]["upgrades"] if action == "upgrade"
                                   else c.get("enchantment") and not opts[i].get("enchantment")):
                    return i
        elif action == "remove" and len(later) < len(mine):
            # The first copy the later deck does not line up with.
            k = 0
            for i in mine:
                c = later[k] if k < len(later) else None
                if c is not None and c["floor"] == opts[i].get("floor") \
                        and c["upgrades"] >= opts[i]["upgrades"]:
                    k += 1
                elif i in cands:
                    return i
        return cands[0]

    def deck_hint(self, floor):
        """The deck, in order, as some later point of the run recorded it, if
        known: [{id, upgrades, floor, enchantment}]. A plain .run records
        none before the end."""
        return None

    def died_here(self, floor):
        return floor == len(self.floors) and not self.record.get("win")

    def on_rewards(self, d):
        floor = d["state"]["floor"]
        if self.died_here(floor):
            raise StopReplay(f"the player died on floor {floor}")
        st = self.stats(floor)
        relics = {c["choice"] for c in st.get("relic_choices") or []}
        picked_relics = {c["choice"] for c in st.get("relic_choices") or [] if c["was_picked"]}
        potions = {c["choice"] for c in st.get("potion_choices") or []}
        picked_potions = [c["choice"] for c in st.get("potion_choices") or [] if c["was_picked"]]
        take = []
        self.settle_fight_potions(floor, d["state"]["potions"])
        free = d["state"]["potion_slots"] - len(d["state"]["potions"])
        free += self.drop_potions(floor, "potion_used")     # drunk before the rewards
        for i, o in enumerate(d["options"]):
            t = o["type"]
            if t == "RelicReward":
                self.check(floor, "relic_reward", o.get("relic") in relics, sorted(relics), o.get("relic"))
                if o.get("relic") in picked_relics:
                    take.append(i)
            elif t == "PotionReward":
                self.check(floor, "potion_reward", o.get("potion") in potions, sorted(potions), o.get("potion"))
                if o.get("potion") in picked_potions:
                    picked_potions.remove(o["potion"])
                    # A full belt: the player threw one away to take this.
                    free += self.drop_potions(floor, "potion_discarded", 1 - free)
                    free -= 1
                    take.append(i)
            elif t == "CardRemovalReward":
                if st.get("cards_removed"):
                    take.append(i)
            elif t == "SpecialCardReward" and o.get("card"):
                # One card, offered alone (a Thieving Hopper's theft given
                # back): card_choices records whether it was taken.
                if any(card_id(c["card"]) == o["card"] and c.get("was_picked")
                       for c in st.get("card_choices") or []) \
                        or o["card"] not in [card_id(c["card"]) for c in st.get("card_choices") or []]:
                    take.append(i)
            else:   # gold, card rewards (the card pick decides), special cards
                take.append(i)
        # Relics are taken in the order the player took them (Neow's Bones
        # offers three): relic_choices lists them in that order.
        order = [c["choice"] for c in st.get("relic_choices") or []]
        slots = [k for k, i in enumerate(take) if d["options"][i]["type"] == "RelicReward"]
        ranked = sorted((take[k] for k in slots),
                        key=lambda i: order.index(d["options"][i].get("relic"))
                        if d["options"][i].get("relic") in order else len(order))
        for k, i in zip(slots, ranked):
            take[k] = i
        # Several card rewards: opened in the order card_choices records.
        rec_cards = [card_id(c["card"]) for c in st.get("card_choices") or []]

        def opened(i):
            got = sorted(d["options"][i].get("cards") or [])
            return next((k for k in range(len(rec_cards))
                         if sorted(rec_cards[k:k + len(got)]) == got), len(rec_cards))
        slots = [k for k, i in enumerate(take) if d["options"][i]["type"] == "CardReward"]
        for k, i in zip(slots, sorted((take[k] for k in slots), key=opened)):
            take[k] = i
        return self.order_for_upgrades(floor, d, take)

    def order_for_upgrades(self, floor, d, take):
        """A relic that upgrades random cards when obtained (War Paint,
        Whetstone) counts a card taken before it from the same screen. The
        record keeps the result (upgraded_cards), not the order: the card
        goes first when only that order reproduces it. Players order both
        ways (with an egg relic, the relic first)."""
        predict = getattr(getattr(self, "env", None), "predict_upgrades", None)
        st = self.stats(floor)
        want = sorted(card_id(c) for c in st.get("upgraded_cards") or [])
        if predict is None or not want:
            return take
        opts = d["options"]
        picked = [card_id(c["card"]) for c in st.get("card_choices") or [] if c["was_picked"]]
        for r in [i for i in take if opts[i]["type"] == "RelicReward"]:
            alone = predict(r)
            if alone is None or sorted(alone) == want:
                continue
            for c in [i for i in take if opts[i]["type"] == "CardReward"]:
                pick = next((p for p in picked if p in (opts[c].get("cards") or [])), None)
                if pick is not None and sorted(predict(r, c, pick)) == want:
                    take.remove(c)
                    take.insert(take.index(r), c)
                    break
        return take

    def spent_in_fight(self, floor, potions_now):
        """The potions this floor's fight used up itself: none when the fight
        is ended at once, so the record's must come off by hand."""
        return collections.Counter()

    def settle_fight_potions(self, floor, potions_now):
        """Strike what the fight itself spent from the floor's drunk and
        discarded potions (once per floor); the rest is drunk or thrown away
        outside the fight and is taken off by hand."""
        cur = self.cursor.setdefault(floor, {})
        if "_potions_settled" in cur:
            return
        cur["_potions_settled"] = True
        spent = self.spent_in_fight(floor, potions_now)
        for key in ("potion_used", "potion_discarded"):
            pending = self.take(floor, key)
            for p in list(pending):
                if spent[p] > 0:
                    spent[p] -= 1
                    pending.remove(p)

    def drop_potions(self, floor, key, n=None, env=None):
        """Take up to `n` (all if None) of this floor's recorded drunk or
        discarded potions off the belt; returns how many came off."""
        pending = self.take(floor, key)
        env = env or getattr(self, "env", None)
        # Drunk where there is no fight, a potion has its effect (Foul
        # Potion's gold pays for a shop's buys); one drunk in a fight played
        # in kill mode just leaves.
        drink = key == "potion_used" and hasattr(env, "use_potion") and not any(
            r["room_type"] in ("monster", "elite", "boss") for r in self.rec(floor)["rooms"])
        done = 0
        while pending and (n is None or done < n):
            p = pending.pop(0)
            if not (drink and env.use_potion(p)):
                env.remove_potion(p)
            done += 1
        return done

    def on_rest(self, d):
        """Each recorded rest site choice in turn (Miniature Tent allows
        several); leave when they run out."""
        floor = d["state"]["floor"]
        pending = self.take(floor, "rest_site_choices")
        if not pending:
            if d.get("again"):
                return None
            pending = [None]
        want = pending.pop(0)
        for i, o in enumerate(d["options"]):
            if o["id"] == want and o["enabled"]:
                self.check(floor, "rest", True)
                return i
        self.check(floor, "rest", False, want, [o["id"] for o in d["options"]])
        return None if d.get("again") else next(i for i, o in enumerate(d["options"]) if o["enabled"])

    def on_treasure(self, d):
        floor = d["state"]["floor"]
        offered = [o["relic"] for o in d["options"]]
        rec = self.stats(floor).get("relic_choices") or []
        want = [c["choice"] for c in rec]
        self.check(floor, "treasure", sorted(want) == sorted(offered), want, offered)
        for c in rec:
            if c["was_picked"] and c["choice"] in offered:
                return offered.index(c["choice"])
        return None

    def on_shop(self, d):
        floor = d["state"]["floor"]
        st = self.stats(floor)
        cur = self.cursor.setdefault(floor, {})
        if "_buys" not in cur:
            stock = d.get("stock") or d["options"]
            got_relics = sorted(o["item"] for o in stock if o["kind"] == "relic")
            got_potions = sorted(o["item"] for o in stock if o["kind"] == "potion")
            got_cards = sorted(o["item"].rstrip("+") for o in stock if o["kind"] == "card")
            want_relics = sorted(c["choice"] for c in st.get("relic_choices") or [])
            want_potions = sorted(c["choice"] for c in st.get("potion_choices") or [])
            bought_cards = [c["id"] for c in st.get("cards_gained") or []]
            if "RELIC.DOLLYS_MIRROR" in (st.get("bought_relics") or []):
                # Dolly's Mirror copies a deck card into cards_gained: a
                # card gained more often than the shop stocks it is the copy.
                stocked = collections.Counter(o["item"].rstrip("+") for o in stock
                                              if o["kind"] == "card")
                for c in list(bought_cards):
                    if bought_cards.count(c) > stocked[c]:
                        bought_cards.remove(c)
                        break
            want_cards = sorted([card_id(c["card"]) for c in st.get("card_choices") or []]
                                + bought_cards)
            parasol = "RELIC.LORDS_PARASOL" in (d["state"].get("relics") or [])
            if parasol:
                # Lord's Parasol buys the stock on entering (PurchaseEverything,
                # RVA 0x96678), before it is read; what it could not take (a
                # potion with the belt full) is left. Only what the player
                # left unbought is comparable, plus what the record bought.
                want_relics = sorted(c["choice"] for c in st.get("relic_choices") or []
                                     if not c.get("was_picked"))
                want_potions = sorted(c["choice"] for c in st.get("potion_choices") or []
                                      if not c.get("was_picked"))
                want_cards = sorted(card_id(c["card"]) for c in st.get("card_choices") or [])
                bought = set(st.get("bought_relics") or []) | set(st.get("bought_potions") or []) \
                    | set(bought_cards) | set(st.get("bought_colorless") or [])
                got_relics = [r for r in got_relics if r not in bought]
                got_potions = [p for p in got_potions if p not in bought]
                got_cards = [c for c in got_cards if c not in bought]
            self.check(floor, "shop_relics", got_relics == want_relics, want_relics, got_relics)
            self.check(floor, "shop_potions", got_potions == want_potions, want_potions, got_potions)
            self.check(floor, "shop_cards", got_cards == want_cards, want_cards, got_cards)
            # The .run does not record the order of purchases. The relics
            # that change prices (the two overriding ModifyMerchantPrice)
            # first, then cards: a relic that counts cards added (Book of Five
            # Rings) bought in the same visit has, in the captures, not
            # counted them.
            relics = st.get("bought_relics") or []
            buys = [("relic", r) for r in relics if r in PRICE_RELICS]
            buys += [("card", c) for c in bought_cards]
            buys += [("potion", p) for p in st.get("bought_potions") or []]
            buys += [("relic", r) for r in relics if r not in PRICE_RELICS]
            if st.get("cards_removed"):
                buys.append(("card_removal", None))
            if parasol:
                left = collections.Counter((o["kind"], (o["item"] or "").rstrip("+")) for o in stock)
                buys = [b for b in buys if b[0] == "card_removal" or left[b] > 0]
            cur["_buys"] = buys
            # A shop floor has no fight: what it records drunk was drunk here,
            # often to make room for a potion bought.
            self.drop_potions(floor, "potion_used")
        for kind, item in list(cur["_buys"]):
            for i, o in enumerate(d["options"]):
                if o["kind"] == kind and (item is None or (o["item"] or "").rstrip("+") == item):
                    cur["_buys"].remove((kind, item))
                    cur["_select_for"] = kind     # what a card selection now is for
                    if kind == "potion" and not d["state"]["potion_slots_open"]:
                        self.drop_potions(floor, "potion_discarded", 1)
                    return i
        if cur["_buys"]:
            self.check(floor, "shop_buy", False, cur["_buys"], [o["item"] for o in d["options"]])
            cur["_buys"] = []
        return None

    def on_crystal_sphere(self, d):
        """A .run does not record the clicks: the floor's sphere rewards cannot
        be replayed, so its offers are not compared."""
        floor = d["state"]["floor"]
        self.unreplayable.add(floor)
        self.sphere_floors.add(floor)       # its gold is the clicks' too
        return 0

    def on_combat(self, d):
        return None     # unreachable in kill mode, except a fight that will not die

    # ------------------------------------------------------ after each floor
    def after_floor(self, env):
        s = env_summary(env)
        floor = s["floor"]
        try:
            st = self.stats(floor)
        except StopReplay:
            return
        room = None
        if hasattr(env, "run"):
            from host import prop
            room = prop(env.run, "CurrentRoom")
        if room is not None and str(room.GetType().Name) == "CombatRoom":
            want = [r.get("model_id") for r in self.floors[floor - 1]["rooms"]] \
                if floor <= len(self.floors) else []
            got = str(prop(room, "ModelId"))
            self.check(floor, "encounter", got in want, want, got)
        if any(r["room_type"] in ("monster", "elite", "boss") for r in
               (self.floors[floor - 1]["rooms"] if floor <= len(self.floors) else [])) \
                and floor not in getattr(self, "replayed", ()):
            self.killed_since_capture = True
        # A fight played in kill mode takes nothing from the deck: take what
        # the record says left it there (a Thieving Hopper's theft not won
        # back, SWX7MBQJ1BPY floor 19).
        rooms = self.floors[floor - 1]["rooms"] if floor <= len(self.floors) else []
        if self.prev_deck is not None and rooms and rooms[0]["room_type"] in ("monster", "elite", "boss") \
                and floor not in getattr(self, "replayed", ()) and len(rooms) == 1:
            lost = self.prev_deck - collections.Counter(c.rstrip("+") for c in s["deck"])
            for c in st.get("cards_removed") or []:
                if lost[card_id(c)] > 0:
                    lost[card_id(c)] -= 1
                elif env.remove_card(card_id(c)):
                    s = env_summary(env)
        # The deck change this floor against the record (base ids, multiset).
        deck = collections.Counter(c.rstrip("+") for c in s["deck"])
        if self.prev_deck is not None:
            gained = sorted((deck - self.prev_deck).elements())
            lost = sorted((self.prev_deck - deck).elements())
            wg = collections.Counter([card_id(c) for c in st.get("cards_gained") or []]
                                     + [card_id(c["final_card"]) for c in st.get("cards_transformed") or []])
            wl = collections.Counter([card_id(c) for c in st.get("cards_removed") or []]
                                     + [card_id(c["original_card"]) for c in st.get("cards_transformed") or []])
            # Net change: a card transformed into itself changes nothing.
            want_gained, want_lost = sorted((wg - wl).elements()), sorted((wl - wg).elements())
            ok = gained == want_gained and lost == want_lost
            self.check(floor, "deck", ok, {"gained": want_gained, "lost": want_lost},
                       {"gained": gained, "lost": lost})
        self.prev_deck = deck
        # Upgrades this floor: net change in upgraded copies per card, against
        # upgraded_cards - downgraded_cards (new cards' own upgrades excluded).
        plus = collections.Counter(c.rstrip("+") for c in s["deck"] if c.endswith("+"))
        if self.prev_plus is not None:
            got = collections.Counter(plus)
            got.subtract(self.prev_plus)
            for c in st.get("cards_gained") or []:
                if isinstance(c, dict) and c.get("current_upgrade_level"):
                    got[card_id(c)] -= 1
            for c in st.get("cards_removed") or []:
                if isinstance(c, dict) and c.get("current_upgrade_level"):
                    got[card_id(c)] += 1
            for c in st.get("cards_transformed") or []:     # the upgrade moves with it
                if c["final_card"].get("current_upgrade_level"):
                    got[card_id(c["final_card"])] -= 1
                if c["original_card"].get("current_upgrade_level"):
                    got[card_id(c["original_card"])] += 1
            want = collections.Counter(card_id(c) for c in st.get("upgraded_cards") or [])
            want.subtract(collections.Counter(card_id(c) for c in st.get("downgraded_cards") or []))
            got = {k: v for k, v in got.items() if v}
            want = {k: v for k, v in want.items() if v}
            self.check(floor, "upgrades", got == want, want, got)
        self.prev_plus = plus
        # Relics gained this floor: those in the final inventory added here,
        # plus any a later floor removes (their add floor is not recorded).
        relics = collections.Counter(s["relics"])
        if self.prev_relics is not None:
            gained = set((relics - self.prev_relics).elements())
            lost = sorted((self.prev_relics - relics).elements())
            final_here = {r["id"] for r in self.record["players"][0]["relics"]
                          if r.get("floor_added_to_deck") == floor} - set(self.prev_relics)
            removed_later = {r for p in self.floors[floor:] for r in
                             (p["player_stats"][0].get("relics_removed") or [])}
            want_lost = sorted(st.get("relics_removed") or [])
            ok = final_here <= gained and not (gained - final_here - removed_later) \
                and lost == want_lost
            self.check(floor, "relics", ok, {"gained": sorted(final_here), "lost": want_lost},
                       {"gained": sorted(gained), "lost": lost})
        self.prev_relics = relics
        self.check(floor, "max_hp", s["max_hp"] == st["max_hp"], st["max_hp"], s["max_hp"])
        self.check(floor, "gold", s["gold"] == st["current_gold"], st["current_gold"], s["gold"])
        # Potions drunk or thrown away and not yet taken off.
        self.settle_fight_potions(floor, s["potions"])
        self.drop_potions(floor, "potion_used", env=env)
        self.drop_potions(floor, "potion_discarded", env=env)
        env.set_gold(st["current_gold"])
        env.set_hp(min(st["current_hp"], s["max_hp"]))


_CARD_TYPES = None


def _played_power(context):
    """Whether a checksum's context is a Power card finishing being played."""
    global _CARD_TYPES
    if not context.startswith(FINISHED + "PlayCardAction card: "):
        return False
    if _CARD_TYPES is None:
        _CARD_TYPES = json.loads((HERE.parents[2] / "data" / "cards.json").read_text())
    card = context[len(FINISHED + "PlayCardAction card: "):].split(" ")[0]
    return (_CARD_TYPES.get(card) or {}).get("type") == "power"


_COSTS = None


def _card_cost(state, card):
    """What `card` costs to play from this state's hand: the card's own
    energy_cost where the state carries one, else the build's base or
    upgraded cost. None if it is not in hand or the cost is not a number."""
    global _COSTS
    if _COSTS is None:
        values = json.loads((HERE.parents[2] / "data" / "game_values.json").read_text())
        _COSTS = values["builds"][HERE.parents[1].name]["cards"]
    for c in state["players"][0]["piles"][0]["cards"]:
        if (c.get("card") or {}).get("id") == card:
            if c.get("energy_cost") is not None:
                return c["energy_cost"]
            cost = (_COSTS.get("CARD." + card) or {}).get("cost") or [None, None]
            cost = cost[1 if c["card"].get("upgrade_level") else 0]
            return cost if isinstance(cost, int) else None
    return None


TURN_START = "After player turn start"
TURN_END = "After player turn phase one end"
FINISHED = "finished action execution "
PLAY = FINISHED + "PlayCardAction card: CARD."


def reloads(decoded, points=None, action_ids=None):
    """The parts of a capture the player abandoned by reloading mid-fight.

    The capture keeps everything across a save-and-reload: the abandoned
    actions, then play from the checkpoint the reload restored. The game's
    action ids go back with it, which is what shows a reload: a checksum
    whose state's `last_executed_action_id` is not above every one already
    seen (two actions never share an id; SWX7MBQJ1BPY floor 8 reloads to
    just before an action and gives the next the abandoned one's id). Its
    checkpoint is the latest checksum by which every action id seen was
    below the replayed one: a turn start (X8VS0E8GE1ZW floor 7) or the end
    of an action mid-turn (floor 9: the state after the reload's first
    Strike is the state after Neutralize plus that Strike). Every checksum
    between the checkpoint and the replayed one was abandoned, with the turn
    start a reload into the enemy turn emits again.

    The events are placed by count. Before the checkpoint come as many
    action events as the kept checksums before it finished actions of those
    types, and as many EndPlayerTurn/ReadyToBeginEnemyTurn pairs as they
    ended turns, each with the choice, resume and hook events after it. The
    abandoned events are counted the same way from the abandoned checksums.

    Cards the abandoned actions created keep their combat ids: after the
    reload the next card gets the id after them (a Skill Potion's card is
    id 20, not 19, in a fight whose abandoned turn made one card; the next
    Infinite Blades Shiv after an abandoned Cloak and Dagger is 21). So
    each reload also says how far the id counter moves at the first event
    kept after it: by how many cards the last abandoned state holds beyond
    the checkpoint's, counting the Powers the abandoned actions played (a
    played Power leaves every pile).

    A reload does not always show as an id going down: in 80DUXNMVL72T
    floor 2 the abandoned Strike was action 5, the reload's Survivor took 5
    again and its choice's resume 6, so its checksum reads 6. Such a reload
    shows as a card play the state before it cannot make: the card is not
    in that hand, or the energy is short. Its checkpoint is the latest
    earlier state that can: the card in hand, the energy for it, the hand
    after it a part of that hand without it, the energy after it that energy
    less the cost, and the creatures' HP nearer that state's than the state
    just before. Or as the player's turn number going down (SWX7MBQJ1BPY
    floor 8 reloads from turn 6 into turn 5 and uses a potion, a fresh id):
    its checkpoint is the latest kept state in that turn's play phase.

    A reload can also restore a state from inside an action: after its id
    was taken, before it did anything. In JQR2B6CRWUY2 floor 7 the state
    after Shiv 22 (action 135) is restored with Shiv 22 back in hand, and the
    reload's first action is 136. The id rule above keeps that Shiv, so the
    checkpoint is checked against the state the reload's first action left:
    an exhausted card does not come back, so the checkpoint's exhaust pile
    must be part of that one. Each later kept state that breaks this is
    abandoned too, and its action's id is skipped.

    Returns (event indexes to leave out, checksum indexes to leave out,
    {first kept event index: card ids to skip}). A `points` dict is filled
    with {first kept event index: the last abandoned checksum's index}, one
    per reload: where play resumes, and the state it left; an `action_ids`
    dict with {first kept event index: action ids to skip}."""
    cs, evs = decoded["checksums"], decoded["events"]
    kinds = {e["action"]["type"] for e in evs if e["event_type"] == "GameAction"}
    ends = {"NetEndPlayerTurnAction", "NetReadyToBeginEnemyTurnAction"}
    drop_cs, drop_ev, card_ids = set(), set(), {}

    def last_id(c):
        return (c.get("full_state") or {}).get("last_executed_action_id")

    def hand(fs):
        return collections.Counter((c.get("card") or {}).get("id")
                                   for c in fs["players"][0]["piles"][0]["cards"])

    def energy(fs):
        return fs["players"][0].get("energy")

    def hp_gap(a, b):
        ha = [c["current_hp"] for c in a["creatures"]]
        hb = [c["current_hp"] for c in b["creatures"]]
        return sum(abs(x - y) for x, y in zip(ha, hb)) if len(ha) == len(hb) else float("inf")

    def plays(fs, card, after=None):
        """Whether `card` can be played from state fs (and, given the state
        after it, whether that play is all that happened to hand and energy)."""
        if hand(fs)[card] < 1:
            return False
        cost = _card_cost(fs, card)
        if cost is None:            # X costs and the like: never a reload's sign
            return after is None
        if energy(fs) is None or energy(fs) < cost:
            return False
        if after is None:
            return True
        rest = hand(fs)
        rest[card] -= 1
        return not (hand(after) - rest) and energy(after) == energy(fs) - cost

    def turn_back(j, kept):
        """The checkpoint of a reload into an earlier turn: the player's turn
        number goes down. The latest kept state in that turn's play phase."""
        fs = cs[j].get("full_state")
        known = [k for k in kept if cs[k].get("full_state")]
        if not fs or not known:
            return None
        turn = fs["players"][0].get("turn_number")
        if turn is None or turn >= (cs[known[-1]]["full_state"]["players"][0].get("turn_number") or 0):
            return None
        return next((k for k in reversed(known)
                     if cs[k]["full_state"]["players"][0].get("turn_number") == turn
                     and cs[k]["full_state"]["players"][0].get("phase") == "Play"), None)

    def silent(j, kept):
        """The checkpoint of a reload that kept the action ids, if checksum
        j's card play needs one."""
        c = cs[j]
        if not c["context"].startswith(PLAY) or not c.get("full_state"):
            return None
        card = c["context"][len(PLAY):].split(" ")[0].removeprefix("CARD.")
        known = [k for k in kept if cs[k].get("full_state")]
        if not known or plays(cs[known[-1]]["full_state"], card):
            return None
        prev = cs[known[-1]]["full_state"]
        for k in reversed(known[:-1]):
            fs = cs[k]["full_state"]
            if plays(fs, card, c["full_state"]) and hp_gap(c["full_state"], fs) < hp_gap(c["full_state"], prev):
                return k
        return None

    def when(k):
        fs = cs[k].get("full_state")
        p = fs and fs["players"][0]
        if not p or p.get("turn_number") is None:
            return None
        return p["turn_number"], {"Start": 0, "Play": 1, "End": 2}.get(p.get("phase"), 3)

    def exhaust(k):
        fs = cs[k].get("full_state")
        return None if not fs or len(fs["players"][0]["piles"]) < 4 else collections.Counter(
            (c.get("card") or {}).get("id") for c in fs["players"][0]["piles"][3]["cards"])

    def cards(c):
        fs = c.get("full_state")
        return None if not fs else sum(len(pile["cards"]) for p in fs["players"] for pile in p["piles"])

    def counts(ks):
        acts = sum(1 for k in ks if cs[k]["context"].startswith(FINISHED)
                   and "Net" + cs[k]["context"][len(FINISHED):].split(" ")[0] in kinds)
        return acts, sum(1 for k in ks if cs[k]["context"].startswith(TURN_END))

    def walk(i, n_act, n_end, mark):
        """From event i, pass n_act action events and n_end turn ends, with
        the non-action events among and after them; return the next index."""
        while i < len(evs):
            e = evs[i]
            if i in drop_ev:
                i += 1
                continue
            if e["event_type"] == "GameAction":
                kind = e["action"]["type"]
                if kind in ends:
                    if n_end == 0:
                        break
                    if kind == "NetReadyToBeginEnemyTurnAction":
                        n_end -= 1
                elif n_act == 0:
                    break
                else:
                    n_act -= 1
            if mark:
                drop_ev.add(i)
            i += 1
        return i

    for j, c in enumerate(cs):
        a = last_id(c)
        kept = [k for k in range(j) if k not in drop_cs]
        seen = [last_id(cs[k]) for k in kept if last_id(cs[k]) is not None]
        if a is not None and seen and a <= max(seen):
            t = -1
            for pos in range(len(kept) - 1, -1, -1):
                ids = [last_id(cs[k]) for k in kept[:pos + 1] if last_id(cs[k]) is not None]
                if all(x < a for x in ids):
                    t = kept[pos]
                    break
        else:
            t = silent(j, kept)
            if t is None:
                t = turn_back(j, kept)
            if t is None:
                continue
        # Nor can it be later in the game than the state play resumes in:
        # QKMGZHZL55GC floor 48 reloads from turn 17 into turn 16's play
        # phase, and the id rule alone keeps turn 16's end and the enemy
        # turn (they carry no action id).
        while t >= 0 and t in kept and when(t) is not None and when(j) is not None \
                and when(t) > when(j):
            earlier = [k for k in kept if k < t]
            t = earlier[-1] if earlier else -1
        undone = 0
        after_ex = exhaust(j)
        while after_ex is not None and t in kept and t >= 0 and exhaust(t) is not None \
                and exhaust(t) - after_ex and cs[t]["context"].startswith(FINISHED):
            undone += 1
            earlier = [k for k in kept if k < t]
            t = earlier[-1] if earlier else -1
        gone = [k for k in kept if k > t]
        before = next((cards(cs[k]) for k in reversed(kept) if k <= t and cards(cs[k]) is not None),
                      None)
        last = next((k for k in reversed(gone) if cards(cs[k]) is not None), None)
        after = None if last is None else cards(cs[last]) + sum(
            1 for k in gone if k <= last and _played_power(cs[k]["context"]))
        drop_cs.update(gone)
        start = walk(0, *counts([k for k in kept if k <= t]), mark=False)
        resume = walk(start, *counts(gone), mark=True)
        if before is not None and after is not None and after > before:
            card_ids[resume] = card_ids.get(resume, 0) + after - before
        if points is not None and gone:
            points[resume] = gone[-1]
        if undone and action_ids is not None:
            action_ids[resume] = action_ids.get(resume, 0) + undone
    return drop_ev, drop_cs, card_ids


def _piles(fs):
    return [collections.Counter((c["card"]["id"], c["card"].get("upgrade_level") or 0)
                                for c in pile["cards"]) for pile in fs["players"][0]["piles"]]


# CardConsoleCmd's pile names (PileType), in the order a full state lists the
# piles: hand first (NetFullCombatState players[].piles).
PILE_NAMES = ["Hand", "Draw", "Discard", "Exhaust", "Play"]


def console_cmds(want, got, before):
    """The dev console commands that would take the state `got` to `want`,
    or None when the gap is not one a command makes. `before` is the
    recording's state one checksum earlier: each command must show there
    as a gain the recording itself made (its HP, energy, gold, block or
    stars went up, the card is new to every pile), so that a fight where our
    engine merely loses less HP or energy than the player's is never
    explained away. The commands are checked afterwards by the checksum."""
    cmds = []
    p_w, p_g, p_b = (s["players"][0] for s in (want, got, before))
    c_w, c_g, c_b = (s["creatures"][0] for s in (want, got, before))
    for key, cmd, w, g, b in (("energy", "energy", p_w, p_g, p_b), ("gold", "gold", p_w, p_g, p_b),
                              ("stars", "stars", p_w, p_g, p_b), ("current_hp", "heal", c_w, c_g, c_b),
                              ("block", "block", c_w, c_g, c_b)):
        d = (w.get(key) or 0) - (g.get(key) or 0)
        if d == 0:
            continue
        if d < 0 or (w.get(key) or 0) <= (b.get(key) or 0):
            return None
        cmds.append(f"{cmd} {d}" + (" 0" if cmd == "block" else ""))
    seen = sum(_piles(before), collections.Counter())
    for name, pw, pg in zip(PILE_NAMES, _piles(want), _piles(got)):
        if pg - pw:
            return None
        for (card, up), n in (pw - pg).items():
            if up or seen[(card, up)]:
                return None
            cmds += [f"card {card} {name}"] * n
    rest = [d for d in diff(want, got, limit=2000)
            if not d[0].startswith(".players[0].piles")
            and d[0] not in (".players[0].energy", ".players[0].gold", ".players[0].stars",
                             ".creatures[0].current_hp", ".creatures[0].block")]
    return None if rest or not cmds else cmds


class ConsoleFill:
    """Fill in the dev console commands a player ran mid-fight.

    A single-player game runs them with no trace in its recording
    (RunEnv.console), so the recording shows only their effect: a card
    played at 0 energy that leaves 3 behind and a new Leading Strike in
    hand (J6878SWH4YTR floor 8), HP 4 to 70 and energy up 10 around one
    card play (NQ4P6M87LZJH floor 9). Two places to fill them in:

    - before a card play the player could not pay for, give the energy the
      recording shows after it plus what the card spends;
    - when a checksum disagrees right after one that agreed, and the gap
      is only what console commands make (console_cmds), run them and take
      the checksum again (RunEnv.checksum_now).

    A fill counts only when that new checksum equals the recorded one; the
    commands are kept in `applied` and reported with the fight. Anything
    else stops filling for the fight, and the disagreement stands."""

    def __init__(self, recorded):
        self.recorded = recorded
        self.checked = 0
        self.applied = []          # (checksum index, [commands])
        self.stopped = False

    def _ours(self, env):
        return env.checksums[env.replay["checksum_start"]:]

    def before_action(self, env, action):
        if self.stopped:
            return
        self.after_event(env)
        if self.stopped:
            return
        kill = self.killed_at_turn_end(env, action)
        if kill:
            j = len(self._ours(env))
            if all(env.console(c)[0] for c in kill):
                self.applied.append((j, kill))
            return
        self.scope = self.global_selection(env, action)
        self.drawn_first(env, action)
        short = env.energy_short(action)
        if short is None or self.stopped:
            return
        card, cost, energy = short
        j = len(self._ours(env))
        want = next((r for r in self.recorded[j:] if r["context"].startswith(f"{PLAY}{card} (")), None)
        prev = next((r["full_state"] for r in reversed(self.recorded[:j]) if r.get("full_state")), None)
        if want is None or not want.get("full_state") or prev is None:
            return
        # Only a play that happened: the card left the hand. A click on a
        # card the player could not pay for also finishes a PlayCardAction,
        # with nothing played (Y5VB6MAAF4DM floor 14's Strike stays in hand).
        if _piles(want["full_state"])[0][(card, 0)] + _piles(want["full_state"])[0][(card, 1)] \
                >= _piles(prev)[0][(card, 0)] + _piles(prev)[0][(card, 1)]:
            return
        need = want["full_state"]["players"][0]["energy"] + cost - energy
        if need > 0 and env.console(f"energy {need}")[0]:
            self.applied.append((j, [f"energy {need}"]))

    def drawn_first(self, env, action):
        """`draw` for a card the player played from the draw pile: the
        recording's hand before has no such card, and the play takes as many
        cards off the draw pile as `draw` did (QKMGZHZL55GC floor 38: hand
        Defend, The Hunt; the draw pile 16 -> 8 around a Neutralize).
        DrawConsoleCmd::Process (RVA 0x122e80 IL_005e) draws through the
        game's own draw (DrawTask)."""
        if env.card_pile(action) != "Draw":
            return
        j = len(self._ours(env))
        if j == 0 or j >= len(self.recorded):
            return
        a, b = self.recorded[j - 1].get("full_state"), self.recorded[j].get("full_state")
        if not a or not b:
            return
        n = len(a["players"][0]["piles"][1]["cards"]) - len(b["players"][0]["piles"][1]["cards"])
        if n > 0 and env.console(f"draw {n}")[0]:
            self.applied.append((j, [f"draw {n}"]))

    def global_selection(self, env, action):
        """A selection the recording shows answered by the global selector:
        the action's checksum is next, its card choice took no choice id and
        no resume, yet a card came of it (P3M4Q1S4E154 floor 49: a Power
        Potion drunk again after a reload, Envenom chosen with the next
        choice id still 5 and the action id still the potion's). Our game
        would ask the local selector, reserve the id and pause, so answer it
        as the player's game did (RunEnv.select_globally), taking the card
        the recording gained. Returns the selector scope to dispose after
        the action, or None."""
        name = str(action.GetType().Name)
        j = len(self._ours(env))
        if name not in ("UsePotionAction", "PlayCardAction") or j == 0 or j >= len(self.recorded) \
                or not self.recorded[j]["context"].startswith(FINISHED + name):
            return None
        a, b = self.recorded[j - 1].get("full_state"), self.recorded[j].get("full_state")
        if not a or not b or a.get("next_choice_ids") != b.get("next_choice_ids") \
                or b.get("last_executed_action_id") != env.next_action_id():
            return None
        new = sum(_piles(b), collections.Counter()) - sum(_piles(a), collections.Counter())
        if not new:
            return None
        return env.select_globally({card for card, _ in new})

    def after_action(self, env):
        scope, self.scope = getattr(self, "scope", None), None
        if scope is not None:
            env.global_pick = None
            env.dispose(scope)

    def killed_at_turn_end(self, env, action):
        """`kill` commands for enemies the recording has die as the turn
        ends with nothing to kill them: at full HP before, 0 at the turn-end
        checksum, and no other creature's HP or block moving (DENN1LA7PRHS
        floor 27: a 46/46 Decimillipede segment). Run before the end-turn
        action, since the enemy turn has played by the time that checksum
        could be compared. A Defect's orbs strike at turn end, so a player
        with orbs is never given one."""
        if str(action.GetType().Name) != "EndPlayerTurnAction":
            return None
        j = len(self._ours(env))
        if j == 0 or j >= len(self.recorded) or self.checked != j \
                or not self.recorded[j]["context"].startswith(TURN_END):
            return None
        a, b = self.recorded[j - 1].get("full_state"), self.recorded[j].get("full_state")
        if not a or not b or a["players"][0].get("orbs") \
                or len(a["creatures"]) != len(b["creatures"]):
            return None
        enemies = [i for i, c in enumerate(a["creatures"]) if c.get("monster_id")]
        dead = []
        for i, (x, y) in enumerate(zip(a["creatures"], b["creatures"])):
            if (x["current_hp"], x.get("block")) == (y["current_hp"], y.get("block")):
                continue
            if i not in enemies or y["current_hp"] != 0 or x["current_hp"] != x["max_hp"]:
                return None
            dead.append(f"kill {enemies.index(i)}")
        return dead or None

    def after_event(self, env):
        ours = self._ours(env)
        while not self.stopped and self.checked < min(len(ours), len(self.recorded)):
            i = self.checked
            got, want = ours[i], self.recorded[i]
            if got["value"] == want["checksum"]["value"]:
                self.checked += 1
                continue
            before = next((r["full_state"] for r in reversed(self.recorded[:i]) if r.get("full_state")),
                          None)
            cmds = None
            if want.get("full_state") and before is not None:
                try:
                    cmds = console_cmds(want["full_state"], state_dict(got["state"]), before)
                except Exception:  # noqa: BLE001 - an undecodable state is no console's
                    cmds = None
            if not cmds or i != len(ours) - 1 or not all(env.console(c)[0] for c in cmds):
                self.stopped = True
                break
            value, state = env.checksum_now(got)
            if value != want["checksum"]["value"]:
                self.stopped = True
                break
            got.update(value=value, state=state, console=cmds)
            self.applied.append((i, cmds))
            self.checked += 1


class CaptureReplay(RunReplay):
    """RunReplay with the fights played from the run's .mcr captures.

    A capture is `<SEED>-<NNN>_mcr_<hash>.mcr` beside `_save_` (the state at
    the fight's start) and `_upload_` (its encounter), NNN being the floor's
    index in the record. Seeds are not unique across players, so a capture
    counts only if its encounter is that floor's fight. Each captured fight
    is fed through the game's own replay path (`RunEnv.arm_replay`) and the
    checksums the game generates are compared, in order, with the ones the
    player's game recorded. Fights without a capture fall back to kill mode,
    as do fights inside events (the replay would answer the event's own card
    choices)."""

    def __init__(self, record, captures_dir):
        super().__init__(record)
        self.captures = find_captures(record, captures_dir)
        self.fight_results = []
        self.belt_before = {}       # floor -> the potions held entering its played fight
        self.reordered = []         # captured floors whose deck order the save set
        self.resynced = {}          # captured floor -> the Rng streams the save set
        self.killed_since_capture = False

    def profile(self):
        """The player's unlock state, from the earliest capture's entry save."""
        if not self.captures:
            return None
        first = self.captures[min(self.captures)]
        return json.loads(Path(first["save"]).read_text())["players"][0].get("unlock_state")

    def on_map(self, d):
        """Go where the player went: a later capture's entry save in this
        act lists the coordinates visited (`visited_map_coords`), which the
        .run does not; with Winged Boots more than one route fits the room
        types. Past the last capture, the first route that fits."""
        floor = d["state"]["floor"]
        start = 1
        for act in self.acts:
            if start + len(act) > floor + 1:
                break
            start += len(act)
        later = [i for i in self.captures if i + 1 > floor and i + 1 < start + len(act)]
        if later:
            if "visited" not in self.captures[min(later)]:
                save = json.loads(Path(self.captures[min(later)]["save"]).read_text())
                self.captures[min(later)]["visited"] = [tuple(c) for c in save.get("visited_map_coords") or []]
            visited = self.captures[min(later)]["visited"]
            k = floor + 1 - start
            if k < len(visited):
                for i, o in enumerate(d["options"]):
                    if (o["col"], o["row"]) == visited[k]:
                        return i
        return super().on_map(d)

    def act_rooms(self):
        """The acts' event and encounter lists from the earliest capture's
        entry save (RunEnv.load_act_rooms)."""
        if not self.captures:
            return None
        return json.loads(Path(self.captures[min(self.captures)]["save"]).read_text()).get("acts")

    def before_enter(self, env, floor):
        super().before_enter(env, floor)
        self.place_continue(env, floor)
        cap = self.captures.get(floor - 1)
        rooms = self.floors[floor - 1]["rooms"] if floor - 1 < len(self.floors) else []
        if cap is None or not rooms or rooms[0]["room_type"] not in ("monster", "elite", "boss"):
            return
        # A .run does not record everything a fight starts from: the deck's
        # order (the shuffles), what a fight played in kill mode would have
        # drawn from the Rngs or counted on relics, what a Crystal Sphere or
        # a continue did. The capture's entry save does, so the fight starts
        # from it (RunEnv.load_*_like), and what had to move is reported:
        # deck_vs_save for the deck's contents, and, when every fight since
        # the last capture was played from its capture, state_vs_save for
        # everything else (then a move is a divergence of our own).
        save = json.loads(Path(cap["save"]).read_text())
        sp = save["players"][0]
        moved, ours, theirs = env.order_deck_like(sp["deck"])
        self.check(floor, "deck_vs_save", not (ours or theirs), theirs, ours)
        streams = env.load_inventory_like(sp)
        if streams:
            moved = env.order_deck_like(sp["deck"])[0]
        if moved:
            self.reordered.append(floor)
        streams += env.load_rng_like(save.get("rng"), sp.get("player_rng")) \
            + env.load_relic_props_like(sp.get("relics")) \
            + env.load_potions_like(sp.get("potions")) \
            + env.load_grab_bags_like(sp.get("relic_grab_bag"), save.get("shared_relic_grab_bag"))
        s = env_summary(env)            # what the floor checks now compare against
        self.prev_deck = collections.Counter(c.rstrip("+") for c in s["deck"])
        self.prev_plus = collections.Counter(c.rstrip("+") for c in s["deck"] if c.endswith("+"))
        self.prev_relics = collections.Counter(s["relics"])
        if streams:
            self.resynced[floor] = streams
        if not self.killed_since_capture:
            self.check(floor, "state_vs_save", not streams, [], streams)
        self.killed_since_capture = False
        import mcr_parser
        decoded = mcr_parser.decode(cap["mcr"])
        points = {}
        action_ids = {}
        skip_events, skip_checksums, card_ids = reloads(decoded, points, action_ids)
        cap["reloaded"] = bool(skip_checksums)
        cap["recorded"] = [c for k, c in enumerate(decoded["checksums"]) if k not in skip_checksums]
        cap["console"] = ConsoleFill(cap["recorded"])
        cap["before"] = env.arm_replay(cap["mcr"], skip_events=skip_events,
                                       skip_card_ids=card_ids, reload_at=set(points),
                                       skip_action_ids=action_ids,
                                       console=cap["console"])
        self.armed = (floor, cap)
        self.replayed = getattr(self, "replayed", set()) | {floor}
        self.belt_before[floor] = collections.Counter(env_summary(env)["potions"])

    # What draws from an Rng a reload leaves stale (RunEnv.continue_run):
    # one draw per "?" roll (UnknownMapPointOdds::Roll RVA 0x61e90
    # IL_00b5-00bf, past the first-run branches) and one per chest
    # (RelicFactory::RollRarity RVA 0x11313c IL_002b, single player).
    STALE_DRAWS = {
        "UnknownMapPoint": lambda p: p["map_point_type"] == "unknown",
        "TreasureRoomRelics": lambda p: any(r["room_type"] == "treasure" for r in p["rooms"]),
    }

    def place_continue(self, env, floor):
        """Continue the saved run before this floor if the next captured
        fight shows the stale draws moving the run's own counters again.

        After a reload the "?" odds and the chest picker draw from a set no
        checksum reads until the player saves, quits and continues
        (RunEnv.continue_run). That is not recorded, but the counters at the
        next capture say how many draws came after it: the last d of them.
        80DUXNMVL72T reloads on floor 2 and its "?" counter stays at 0
        across floor 3's "?" and every capture to floor 21, then is 1 at
        floor 24 after the "?" rooms on floors 22 and 23; across the corpus
        all 21 such moves fit in the rooms before their capture."""
        if not env.odds_stale or floor > len(self.floors):
            return
        later = [i for i in self.captures if i >= floor - 1]
        if not later:
            return
        nxt = min(later)
        cap = self.captures[nxt]
        if "counters" not in cap:
            import mcr_parser
            sums = mcr_parser.decode(cap["mcr"])["checksums"]
            cap["counters"] = sums[0]["full_state"]["rng"]["counters"] if sums else None
        if not cap["counters"]:
            return
        for name, draws in self.STALE_DRAWS.items():
            left = sum(draws(self.floors[k]) for k in range(floor - 1, nxt + 1))
            if draws(self.floors[floor - 1]) \
                    and left <= cap["counters"][name] - env.rng_counter(name):
                env.continue_run()
                return

    def spent_in_fight(self, floor, potions_now):
        if floor not in self.belt_before:
            return collections.Counter()
        return self.belt_before[floor] - collections.Counter(potions_now)

    def deck_hint(self, floor):
        """The deck at the start of the next captured fight after `floor`."""
        later = [i for i in self.captures if i >= floor]
        if not later:
            return None
        save = json.loads(Path(self.captures[min(later)]["save"]).read_text())
        return [{"id": "CARD." + c["id"], "upgrades": c.get("upgrade_level") or 0,
                 "floor": c.get("floor_added_to_deck"),
                 "enchantment": (c.get("enchantment") or {}).get("id")}
                for c in save["players"][0]["deck"]]

    def after_floor(self, env):
        s = env_summary(env)
        floor = s["floor"]
        armed = getattr(self, "armed", None)
        if armed and armed[0] == floor:
            self.armed = None
            self.compare_fight(floor, armed[1], env.last_replay)
            env.last_replay = None
            try:
                st = self.stats(floor)
                self.check(floor, "hp", s["hp"] == st["current_hp"], st["current_hp"], s["hp"])
            except StopReplay:
                pass
        super().after_floor(env)

    def compare_fight(self, floor, cap, rp):
        recorded = cap["recorded"]
        ours = (rp or {}).get("checksums") or []
        first_bad = None
        for j, want in enumerate(recorded):
            got = ours[j] if j < len(ours) else None
            if got is None or got["value"] != want["checksum"]["value"] \
                    or (got["id"] != want["checksum"]["id"] and not cap.get("reloaded")):
                first_bad = {"index": j, "context": want["context"],
                             "recorded": want["checksum"],
                             "got": None if got is None else {k: got[k] for k in ("id", "value", "context")},
                             "recorded_around": [(w["checksum"]["id"], w["context"][:70])
                                                 for w in recorded[max(0, j - 3):j + 3]],
                             "got_around": [(g["id"], g["context"][:70])
                                            for g in ours[max(0, j - 3):j + 3]]}
                if got is not None:
                    try:
                        # Card piles follow from the rest: what differs
                        # elsewhere (rng, creatures) leads.
                        ds = diff(want["full_state"], state_dict(got["state"]), limit=2000)
                        ds.sort(key=lambda d: ".piles[" in d[0])
                        first_bad["diff"] = [list(d) for d in ds[:40]]
                    except Exception as e:  # noqa: BLE001 - a diff is a diagnostic only
                        first_bad["diff"] = f"undecodable: {type(e).__name__}: {e}"
                break
        problems = (rp or {}).get("problems") or []
        # A recording that stops with the fight still on (the player quit)
        # agrees if every checksum it has does; the fight is then killed.
        ok = first_bad is None and len(ours) >= len(recorded) and not problems
        self.fight_results.append({"floor": floor, "checksums": len(recorded),
                                   "reloaded": bool(cap.get("reloaded")),
                                   "truncated": bool((rp or {}).get("truncated")),
                                   "matched": len(recorded) if first_bad is None else first_bad["index"],
                                   "ok": ok,
                                   **({"console": cap["console"].applied}
                                      if cap.get("console") and cap["console"].applied else {})})
        self.check(floor, "checksums", ok, {"count": len(recorded)},
                   {"count": len(ours), "first_mismatch": first_bad, "problems": problems,
                    **({} if ok else {"actions": (rp or {}).get("log", [])[:8]})})


def state_dict(state, version="v0.111.0"):
    """Our NetFullCombatState as the dict mcr_parser decodes a recorded one to:
    serialized with the game's PacketWriter, read back with McrDecoder."""
    import mcr_parser
    import run_env
    w = run_env.System.Activator.CreateInstance(run_env.find("PacketWriter"))
    run_env.call(state, "Serialize", w)
    data = bytes(run_env.prop(w, "Buffer"))[:int(run_env.prop(w, "BytePosition")) + 1]
    dec = mcr_parser.McrDecoder.__new__(mcr_parser.McrDecoder)
    tables = mcr_parser.tables_for_version(version)
    dec.r, dec.version, dec.t = mcr_parser.BitReader(data), version, tables
    dec.v = mcr_parser.parse_version(version)
    dec.entry_bits, dec.category_bits = tables["entry_bits"], tables["category_bits"]
    dec.epoch_bits, dec.property_bits = tables["epoch_bits"], tables["property_bits"]
    dec._enum_names = {n: {int(k): v for k, v in sp["values"].items()}
                       for n, sp in tables["enums"].items()}
    dec._enum_bits = {n: sp["bits"] for n, sp in tables["enums"].items()}
    return dec.net_full_combat_state()


def diff(a, b, path="", out=None, limit=40):
    """Paths where two decoded states differ (player ids are anonymized in a
    written .mcr, so they are not compared)."""
    out = [] if out is None else out
    if len(out) >= limit:
        return out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k == "player_id":
                continue
            diff(a.get(k), b.get(k), f"{path}.{k}", out, limit)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append((path + ".len", len(a), len(b)))
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{path}[{i}]", out, limit)
    elif a != b:
        out.append((path, a, b))
    return out


def find_captures(record, captures_dir):
    """{floor index: {mcr, save, encounter}} for this record's captured fights:
    those whose encounter is that floor's and whose entry save is from this
    run (the same start time)."""
    import re
    out = {}
    if not captures_dir:
        return out
    floors = [p for act in record["map_point_history"] for p in act]
    seed = record["seed"]
    d = Path(captures_dir)
    for up in d.glob(f"{seed}-*_upload_*.json"):
        m = re.match(rf"{re.escape(seed)}-(\d+)_upload_(\w+)\.json", up.name)
        if not m:
            continue
        idx, h = int(m.group(1)), m.group(2)
        enc = json.loads(up.read_text()).get("encounter")
        if idx >= len(floors) or enc not in [r.get("model_id") for r in floors[idx]["rooms"]]:
            continue      # not this floor's fight
        mcr = d / f"{seed}-{m.group(1)}_mcr_{h}.mcr"
        save = d / f"{seed}-{m.group(1)}_save_{h}.save"
        if not (mcr.exists() and save.exists()):
            continue
        # Seeds repeat (custom and shared seeds): the entry save's start
        # time names the run it belongs to.
        start = json.loads(save.read_text()).get("start_time")
        if record.get("start_time") is not None and start != record["start_time"]:
            continue
        out[idx] = {"mcr": str(mcr), "save": str(save), "encounter": enc}
    return out


def env_summary(env):
    import run_env
    return run_env.summary()


def replay_to(path, floor, captures=None):
    """Replay a recorded run up to `floor` and return its RunEnv waiting on
    the map before it, for another policy to play on (`env.resume(policy)`).
    The fights before it are played from their captures when `captures` is
    given (and are killed otherwise). The replay's checks so far are in
    `env.replay_checks`; a replay that stops sooner raises RuntimeError."""
    out = replay(path, captures, stop_before=floor)
    env = out.pop("env")
    if out["end"] != f"handed off before floor {floor}":
        raise RuntimeError(f"the replay stopped before floor {floor}: {out['end']}")
    env.replay_checks = out
    return env


def replay(path, captures=None, stop_before=None):
    import run_env
    record = json.load(open(path))
    player = record["players"][0]
    char = player["character"].split(".", 1)[1].title().replace("_", "")
    run_env.VERBOSE = False
    # The record names its acts. The game picks them from the seed and the
    # unlocks at the run's start (run_env.pick_acts), which a capture's
    # later profile does not always reproduce (QY09W8XRP433: Underdocks for
    # the recorded Overgrowth).
    acts = [a.split(".", 1)[1].title().replace("_", "") for a in record.get("acts") or []] or None
    if captures:
        pol = CaptureReplay(record, captures)
        env = run_env.RunEnv(char, int(record["ascension"]), record["seed"],
                             profile=pol.profile(), acts=acts)
        saved = pol.act_rooms()
        if saved:
            pol.act_rooms_changed = env.load_act_rooms(saved)
    else:
        pol = RunReplay(record)
        env = run_env.RunEnv(char, int(record["ascension"]), record["seed"], acts=acts)
    pol.env = env
    pol.stop_before = stop_before
    start = run_env.summary()
    pol.prev_deck = collections.Counter(c.rstrip("+") for c in start["deck"])
    pol.prev_relics = collections.Counter(start["relics"])
    pol.prev_plus = collections.Counter(c.rstrip("+") for c in start["deck"] if c.endswith("+"))
    end, where = None, None
    try:
        env.play(pol, max_floors=len(pol.floors) + 5)
        end = "played out"
    except StopReplay as e:
        end = f"record ended ({e})"
    except Handoff:
        end = f"handed off before floor {stop_before}"
    except Exception as e:  # noqa: BLE001 - report the failure, keep the checks
        import traceback
        end = f"{type(e).__name__}: {str(e)[:300]}"
        where = traceback.format_exc().splitlines()[-12:]
        armed = getattr(pol, "armed", None)
        if armed and env.replay is not None:
            rp = env.disarm_replay()
            rp["problems"].append(f"stopped: {end[:200]}")
            pol.compare_fight(armed[0], armed[1], rp)
    # The fight that ends the run (the player dies, or beats the last boss)
    # has no floor after it, so after_floor never compared it.
    armed = getattr(pol, "armed", None)
    if armed and env.last_replay is not None:
        pol.armed = None
        pol.compare_fight(armed[0], armed[1], env.last_replay)
        env.last_replay = None
    by_kind = collections.Counter((c["kind"], c["ok"]) for c in pol.checks)
    first_bad = next((c for c in pol.checks if not c["ok"]), None)
    return {
        "seed": record["seed"], "character": char, "floors_recorded": len(pol.floors),
        "floor_reached": run_env.summary()["floor"], "end": end, "where": where,
        "unreplayable_floors": sorted(pol.unreplayable),
        "checks": len(pol.checks), "failed": sum(not c["ok"] for c in pol.checks),
        "by_kind": {f"{k}:{'ok' if ok else 'BAD'}": n for (k, ok), n in sorted(by_kind.items())},
        "first_failure": first_bad,
        "failures": [c for c in pol.checks if not c["ok"]][:20],
        "fights": getattr(pol, "fight_results", None),
        "captured_floors": sorted(i + 1 for i in getattr(pol, "captures", {})),
        "act_rooms_from_save": getattr(pol, "act_rooms_changed", None),
        **({"env": env} if stop_before is not None else {}),
        "deck_reordered": getattr(pol, "reordered", None),
        "resynced_from_save": getattr(pol, "resynced", None),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--out", help="write the result JSON here (one line, appended)")
    ap.add_argument("--captures", help="a directory of <SEED>-<NNN>_{mcr,save,upload} captures: "
                                       "play the fights from them and compare checksums")
    args = ap.parse_args()
    out = replay(args.run, args.captures)
    out["file"] = Path(args.run).name
    if args.out:
        with open(args.out, "a") as f:
            f.write(json.dumps(out) + "\n")
    print("REPLAY " + json.dumps(out), flush=True)


if __name__ == "__main__":
    main()
