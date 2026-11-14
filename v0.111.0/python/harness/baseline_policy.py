"""A baseline run policy: choose what players chose, plus a few plain rules.

    import run_env
    from baseline_policy import BaselinePolicy
    from search_fight import SearchFighter
    policy = BaselinePolicy("stats.json", fighter=SearchFighter())
    run_env.RunEnv("Silent", 10, "SEED1").play(policy)

The tables come from `human_stats.py` (a fit over what A9/A10 players picked).
Where a `.run` records no alternatives (paths, shops) the rules are plain
and written here. Every number the policy uses is a keyword argument, so a
tuner can move it. Fights go to the `fighter` when there is one; the policy's
own combat choice (a random legal play) only finishes a fight the search
handed back.
"""
import json
import random
from pathlib import Path

BASIC = ("STRIKE_", "DEFEND_")


class BaselinePolicy:
    def __init__(self, stats, fighter=None, seed=0, *, basic_utility=-1.5, curse_utility=-10.0,
                 skip_margin=0.0, elite_hp=0.7, rest_hp=0.5, shop_gold=150,
                 removal_reserve=0, card_buy_margin=0.5, potion_buy_gold=250):
        self.stats = json.loads(Path(stats).read_text()) if isinstance(stats, (str, Path)) else stats
        self.fighter = fighter
        self.r = random.Random(seed)
        self.basic_utility, self.curse_utility = basic_utility, curse_utility
        self.skip_margin = skip_margin
        self.elite_hp, self.rest_hp, self.shop_gold = elite_hp, rest_hp, shop_gold
        self.removal_reserve, self.card_buy_margin = removal_reserve, card_buy_margin
        self.potion_buy_gold = potion_buy_gold

    # ------------------------------------------------------------------ tables
    def _char(self, state):
        return self.stats["characters"].get(state.get("character"), {})

    def card_utility(self, state, card_id):
        cards = self._char(state).get("cards", {})
        if card_id in cards:
            return cards[card_id]
        name = card_id.split(".", 1)[-1]
        if name.startswith(BASIC):
            return self.basic_utility
        if name in ("ASCENDERS_BANE",) or "CURSE" in name:
            return self.curse_utility
        return 0.0

    def _skip(self, state):
        return self._char(state).get("cards", {}).get("skip", 0.0) + self.skip_margin

    def _relic_utility(self, state, relic_id):
        return self._char(state).get("relics", {}).get(relic_id, 0.0)

    @staticmethod
    def _hp(state):
        return state["hp"] / max(state["max_hp"], 1)

    def _card_value(self, state, option):
        """A card option's utility, a little more when it comes upgraded."""
        return self.card_utility(state, option["id"]) + 0.2 * (option.get("upgrades") or 0)

    # --------------------------------------------------------------- decisions
    def __call__(self, d):
        kind, state, opts = d["kind"], d["state"], d["options"]
        handler = getattr(self, f"_{kind}", None)
        if handler is None:
            return self._fallback(d)
        return handler(d, state, opts)

    def _fallback(self, d):
        opts = d["options"]
        live = [i for i, o in enumerate(opts) if not o.get("locked") and o.get("enabled", True)]
        return self.r.choice(live) if live else None

    def _card_reward(self, d, state, opts):
        if not opts:
            return None
        best = max(range(len(opts)), key=lambda i: self._card_value(state, opts[i]))
        return best if self._card_value(state, opts[best]) > self._skip(state) else None

    def _rewards(self, d, state, opts):
        return [i for i, o in enumerate(opts)
                if o["type"] != "PotionReward" or state["potion_slots_open"]]

    def _select_cards(self, d, state, opts):
        lo, hi = d["min"], d["max"]
        purpose = d.get("purpose") or ""
        value = [self._card_value(state, o) for o in opts]
        if purpose in ("DeckForRemoval", "DeckForTransformation", "HandForDiscard") \
                or (purpose == "DeckGeneric" and lo == hi and lo > 0):
            order = sorted(range(len(opts)), key=lambda i: value[i])           # worst first
            return sorted(order[:lo if purpose != "HandForDiscard" else max(lo, 0)])
        if purpose in ("DeckForUpgrade", "HandForUpgrade"):
            rate = self._char(state).get("upgrade_rate", {})
            order = sorted(range(len(opts)), key=lambda i: -(rate.get(opts[i]["id"], 0.0)
                                                            + 0.1 * value[i]))
            return sorted(order[:max(lo, min(hi, 1))])
        order = sorted(range(len(opts)), key=lambda i: -value[i])              # best first
        n = lo
        while n < hi and value[order[n]] > self._skip(state):
            n += 1
        return sorted(order[:n])

    def _map(self, d, state, opts):
        hp, gold, floor = self._hp(state), state["gold"], state.get("act_floor", 0)

        def score(o):
            t = o["type"]
            if t == "Treasure":
                return 5
            if t == "RestSite":
                return 4 if hp < self.rest_hp else 1
            if t == "Elite":
                return 3.5 if hp >= self.elite_hp and floor > 4 else -2
            if t == "Shop":
                return 3 if gold >= self.shop_gold else 0
            if t == "Monster":
                return 2.5 if floor < 8 else 1.5
            if t == "Unknown":
                return 2
            return 1
        return max(range(len(opts)), key=lambda i: (score(opts[i]), -i)) if opts else None

    def _rest(self, d, state, opts):
        if d.get("again"):
            return None
        ids = [o["id"] for o in opts]
        heal_below = self._char(state).get("heal_below", 0.4)
        want = "HEAL" if self._hp(state) < heal_below else "SMITH"
        for name in (want, "SMITH", "HEAL"):
            if name in ids and opts[ids.index(name)].get("enabled", True):
                return ids.index(name)
        return self._fallback(d)

    def _treasure(self, d, state, opts):
        if not opts:
            return None
        return max(range(len(opts)), key=lambda i: self._relic_utility(state, opts[i].get("relic")))

    def _event(self, d, state, opts):
        live = [i for i, o in enumerate(opts) if not o.get("locked")]
        if not live:
            return None
        ev = (d.get("event") or "").split(".", 1)[-1]
        if ev == "NEOW" or any(o.get("relic") for o in opts):
            anc = self._char(state).get("ancients", {})
            relic = lambda o: (o.get("relic") or "").split(".", 1)[-1]
            if any(relic(opts[i]) in anc for i in live):
                return max(live, key=lambda i: anc.get(relic(opts[i]), -5.0))
        counts = self._char(state).get("events", {}).get(ev, {})
        key = lambda o: (o.get("key") or "").rsplit(".", 1)[0] if o.get("key", "").endswith(".title") \
            else (o.get("key") or "")
        if counts:
            return max(live, key=lambda i: (counts.get(key(opts[i]), 0.0), -i))
        return live[0]

    def _shop(self, d, state, opts):
        gold = state["gold"]
        deck = state.get("deck") or []
        removable = any(c.split(".", 1)[-1].startswith(BASIC) or "CURSE" in c for c in deck)
        best, best_score = None, 0.0
        for i, o in enumerate(opts):
            if o["cost"] > gold:
                continue
            kind = o["kind"]
            if kind == "card_removal" and removable and gold - o["cost"] >= self.removal_reserve:
                s = 3.0
            elif kind == "card":
                s = self.card_utility(state, o["item"]) - self._skip(state) - self.card_buy_margin
            elif kind == "relic":
                s = 1.0 + self._relic_utility(state, o["item"])
            elif kind == "potion":
                s = 0.5 if state["potion_slots_open"] and gold >= self.potion_buy_gold else -1
            else:
                s = -1
            if s > best_score:
                best, best_score = i, s
        return best

    def _combat(self, d, state, opts):
        # Only a fight the search handed back reaches here.
        return self.r.randrange(len(opts)) if opts and self.r.random() < 0.85 else None
