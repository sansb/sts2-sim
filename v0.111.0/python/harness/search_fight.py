"""Play a fight in the headless game with the Rust engine's search, in lockstep.

The Autopilot mod's loop (mod/AutopilotMod/AutopilotDriver.cs), driven from
`run_env.RunEnv.combat_step` instead of a game frame timer:

- root the engine from the run as the game saved it on entering the node
  (`RunEnv.node_save`) with `sts-sim entry --opening`, and answer any choice
  that root opens on (a fight-opening relic's) as the game was answered;
- per player turn, search from the engine's state and take that turn's share
  of the best line (to and including its `end`, and the picks right after);
- advance the engine through the turn first, then play each action through
  the game's own action queue (PlayCardAction, UsePotionAction,
  EndPlayerTurnAction), answering its card choices with the engine's picks;
- after every action compare the settled game with the engine's state.

The first refusal, disagreement or unplanned choice stops the search for the
rest of the fight; `combat_step` then plays on with the policy's own combat
decisions, and the fight's result says why. Nothing is played from a state the
engine is known to have wrong.

Identities, as LiveState.cs reads them: an engine card `uid` is the live card at
the same position of the same pile, when the whole pile agrees card by card (id
and upgrade); a target byte indexes the document's `monsters`, whose `uid`
(absent means 0) is the creation ordinal, live `CombatId = uid + 1`.
"""
import json
import time

import run_env
from engine import BUILD, Engine
from host import ALL, call, prop

PILES = (("hand", "Hand"), ("draw", "DrawPile"), ("discard", "DiscardPile"),
         ("exhaust", "ExhaustPile"))


class Stop(Exception):
    pass


def _key(card_id, upgrade):
    return card_id if not upgrade else f"{card_id}+{upgrade}"


def _live_key(card):
    return _key(str(prop(prop(card, "Id"), "Entry")), int(prop(card, "CurrentUpgradeLevel")))


def _engine_cards(doc, pile):
    return [(_key(c.get("id", "?"), c.get("upgrade") or 0), c.get("uid", -1))
            for c in (doc.get("piles") or {}).get(pile) or []]


def _live_cards(player, pile_prop):
    return list(prop(prop(prop(player, "PlayerCombatState"), pile_prop), "Cards"))


def cards_by_uid(doc, player):
    """Every engine uid in a pile that agrees card by card with the live
    pile, mapped to its live card (the draw pile may agree read either way)."""
    out = {}
    for key, pile in PILES:
        engine = _engine_cards(doc, key)
        live = _live_cards(player, pile)
        if len(engine) != len(live):
            continue
        keys = [k for k, _ in engine]
        if keys == [_live_key(c) for c in live]:
            order = live
        elif key != "hand" and keys == [_live_key(c) for c in reversed(live)]:
            order = list(reversed(live))
        else:
            continue
        for (_, uid), card in zip(engine, order):
            if uid is not None and uid >= 0:
                out[uid] = card
    return out


def target_creature(doc, player, target):
    monsters = doc.get("monsters") or []
    if target is None or not 0 <= target < len(monsters):
        return None
    uid = monsters[target].get("uid") or 0
    return call(prop(prop(player, "Creature"), "CombatState"), "GetCreature", run_env.UInt32(uid + 1))


def compare(doc, player):
    """None when the live game agrees with the engine document on what this
    check reads (LiveState.Compare); otherwise what disagrees."""
    diffs = []

    def diff(what, engine, live):
        if str(engine) != str(live):
            diffs.append(f"{what}: engine={engine} live={live}")

    p, cr = doc.get("player") or {}, prop(player, "Creature")
    diff("player.hp", p.get("hp", 0), int(prop(cr, "CurrentHp")))
    diff("player.block", p.get("block", 0), int(prop(cr, "Block")))
    for key, pile in PILES:
        engine, live = _engine_cards(doc, key), _live_cards(player, pile)
        if key == "hand":
            diff("hand", ",".join(k for k, _ in engine), ",".join(_live_key(c) for c in live))
        else:
            diff(f"{key}.count", len(engine), len(live))
    cs = prop(cr, "CombatState")
    live_alive = [e for e in prop(cs, "Enemies") if bool(prop(e, "IsAlive"))]
    alive = 0
    for i, m in enumerate(doc.get("monsters") or []):
        if (m.get("hp") or 0) <= 0:
            continue
        alive += 1
        live = target_creature(doc, player, i)
        name = m.get("kind", "?")
        if live is None or not bool(prop(live, "IsAlive")):
            diffs.append(f"monster[{i}] {name}: no live creature at CombatId {(m.get('uid') or 0) + 1}")
            continue
        diff(f"monster[{i}] {name}.hp", m.get("hp", 0), int(prop(live, "CurrentHp")))
        diff(f"monster[{i}] {name}.block", m.get("block", 0), int(prop(live, "Block")))
    diff("monsters.alive", alive, len(live_alive))
    return "; ".join(diffs) or None


class Pick:
    """One engine pick: a live card, an engine uid resolved against the
    document of the moment the engine asked, or an option index."""

    def __init__(self, card=None, uid=None, doc=None, index=None):
        self.card, self.uid, self.doc, self.index = card, uid, doc, index

    def skips(self, options):
        """Whether this is the engine's skip: a skippable generated-card
        choice (Discovery, Splash, Quasar, the card potions) offers its
        candidates plus one, and the index one past them takes no card
        (engine/selection.rs, the `PendingSelectionKind` option counts and
        `index == candidates.len()`). The game asks such a choice for 0-1 of
        the candidates alone (CardSelectCmd/<FromChooseACardScreen>d__16
        RVA 0x3e58c0 IL_0085-0087), so skipping is answering none (#4127)."""
        return self.index is not None and self.index == len(options)

    def resolve(self, options, player):
        if self.card is not None:
            return next((o for o in options if run_env.System.Object.ReferenceEquals(o, self.card)), None)
        if self.uid is not None:
            card = cards_by_uid(self.doc, player).get(self.uid)
            return None if card is None else Pick(card).resolve(options, player)
        return options[self.index] if self.index is not None and 0 <= self.index < len(options) else None


class SearchFighter:
    """The combat half of a policy: `policy.fighter = SearchFighter()` makes
    `run_env` play every fight with the engine's search. `seconds` is the
    search budget per player turn (`elite_boss_seconds` in elites and bosses);
    `hallway_potions` / `elite_boss_potions` cap the potions one search may
    drink (-1: no cap; the search prices a potion at nothing, so uncapped it
    drinks the belt to save a few HP). Each fight's outcome is appended to
    `results`. With `dump_dir`, a fight the game and the engine disagree on
    is written there (its root save, the actions played, the disagreement),
    enough to reproduce it against the engine alone."""

    def __init__(self, engine=None, seconds=1.0, elite_boss_seconds=3.0, max_turns=20,
                 hallway_potions=0, elite_boss_potions=-1, seed=1, dump_dir=None):
        self.engine = engine or Engine()
        self.seconds, self.elite_boss_seconds = seconds, elite_boss_seconds
        self.max_turns, self.seed = max_turns, seed
        self.hallway_potions, self.elite_boss_potions = hallway_potions, elite_boss_potions
        self.results = []
        self.dump_dir = dump_dir
        self._picks = []
        self.unexpected = None

    # ---------------------------------------------------------------- choices
    def choose(self, env, options, lo, hi):
        """Answer a card choice the game asks during an action with the
        primed engine picks (PlannedSelector.Choose)."""
        picked = []
        while len(picked) < hi and self._picks:
            if lo == 0 and self._picks[0].skips(options):
                self._picks.pop(0)
                break
            card = self._picks[0].resolve(options, env.player)
            if card is None:
                break
            self._picks.pop(0)
            picked.append(card)
        if len(picked) < lo:
            shown = ",".join(_live_key(c) for c in options)
            self.unexpected = self.unexpected or (
                f"the game asked for {lo}-{hi} of [{shown}] and the plan had no pick that fits")
            for o in options:
                if len(picked) >= lo:
                    break
                if all(not run_env.System.Object.ReferenceEquals(o, c) for c in picked):
                    picked.append(o)
        return [next(i for i, o in enumerate(options) if run_env.System.Object.ReferenceEquals(o, c))
                for c in picked]

    # ----------------------------------------------------------------- engine
    def _apply(self, sid, action):
        out = self.engine.apply(sid, action)
        if not (out or {}).get("ok"):
            raise Stop(f"the engine refused its own plan at {json.dumps(action)} ({(out or {}).get('refusal')})")
        return out["ok"]["state"]

    def _doc(self, sid):
        out = self.engine.project(sid)
        if not (out or {}).get("ok"):
            raise Stop(f"the engine could not project its state ({(out or {}).get('refusal')})")
        return out["ok"]["document"]

    def _plan(self, sid, turn, node_type):
        boss = node_type in ("elite", "boss")
        cap = self.elite_boss_potions if boss else self.hallway_potions
        request = {"entry": json.loads(self.engine.project_text(sid)), "mode": "uct",
                   "seed": self.seed + turn, "max_turns": self.max_turns,
                   "seconds": self.elite_boss_seconds if boss else self.seconds}
        if cap >= 0:
            request["max_potions"] = cap
        report = self.engine.search(request) or {}
        best = (report.get("ok") or {}).get("best") or {}
        actions = best.get("actions") or []
        if not actions:
            raise Stop(f"the search found no line ({report.get('refusal')})")
        line, ended = [], False
        for a in actions:
            if ended and a.get("kind") != "select":
                break
            line.append(a)
            ended = ended or a.get("kind") == "end"
        return line, best

    def _pending(self, sid):
        """Whether the engine waits on a choice: every legal action a select."""
        actions = ((self.engine.legal(sid) or {}).get("ok") or {}).get("actions") or []
        return bool(actions) and all(a.get("kind") == "select" for a in actions)

    def _select(self, sid, pick):
        """Apply one planned select: its picks, against the document asking."""
        asking = self._doc(sid)
        uids = ((self.engine.selected_uids(sid, pick) or {}).get("ok") or {}).get("uids")
        if uids is not None:
            picks = [Pick(uid=u, doc=asking) for u in uids]
        elif pick["answer"].get("kind") == "card_uid":
            picks = [Pick(uid=pick["answer"]["uid"], doc=asking)]
        else:
            picks = [Pick(index=pick["answer"]["index"])]
        return picks, self._apply(sid, pick)

    def _prepare(self, sid, line, turn, node_type):
        """Advance the engine through the turn's line ahead of the game:
        each step with its state before, its picks, its state after and the
        engine selects that answered them (kept in a dump's `played`).

        A choice the next turn opens at its start (Toasty Mittens' exhaust,
        #4128) is asked by the game during `end`, but lies past the draw the
        turn's line stops at: once `end` is applied the engine's state is
        concrete, so the choice is planned from there and its picks go with
        the `end`."""
        steps, i = [], 0
        while i < len(line):
            action = line[i]
            before = self._doc(sid)
            if action["kind"] == "select":
                raise Stop("the plan answers a choice no action opened (a fight-opening choice)")
            sid = self._apply(sid, action)
            picks, selects = [], []
            while i + 1 < len(line) and line[i + 1].get("kind") == "select":
                i += 1
                more, sid = self._select(sid, line[i])
                picks += more
                selects.append(line[i])
            while action["kind"] == "end" and self._pending(sid):
                more_line, _ = self._plan(sid, turn + 1, node_type)
                for pick in more_line:
                    if pick.get("kind") != "select":
                        break
                    more, sid = self._select(sid, pick)
                    picks += more
                    selects.append(pick)
                else:
                    continue
                if self._pending(sid):
                    raise Stop("the search's line does not answer the choice the next turn opens")
            steps.append((action, before, picks, self._doc(sid), selects))
            i += 1
        return steps, sid

    def _opening_choices(self, env, sid):
        """Answer the engine root's pending choices as the game was answered.

        A fight-opening relic (Gambling Chip's discard, Toasty Mittens'
        exhaust) asks during the game's opening pump, before the engine root
        exists, so the run's policy answers it (RunEnv._note_combat_pick). The
        root built with `opening` stops at the same choice; each recorded
        answer is replayed into it by hand position, in the order the game
        took the cards (Gambling Chip's options are ordered subsets)."""
        combat = prop(prop(env.player, "Creature"), "CombatState")
        asked = [c for c in env.combat_picks if run_env.System.Object.ReferenceEquals(c["combat"], combat)]
        env.combat_picks = []
        for choice in asked:
            actions = ((self.engine.legal(sid) or {}).get("ok") or {}).get("actions") or []
            if not actions or any(a.get("kind") != "select" for a in actions):
                raise Stop(f"the game asked a fight-opening choice of [{','.join(choice['options'])}] "
                           f"that the engine root does not have")
            hand = [c.get("uid") for c in (self._doc(sid).get("piles") or {}).get("hand") or []]
            if None in choice["positions"] or len(hand) != len(choice["hand"]):
                raise Stop(f"a fight-opening choice outside the hand: live hand [{','.join(choice['hand'])}], "
                           f"engine hand of {len(hand)}")
            want = [hand[p] for p in choice["positions"]]
            match = next((a for a in actions
                          if ((self.engine.selected_uids(sid, a) or {}).get("ok") or {}).get("uids") == want), None)
            if match is None:
                raise Stop(f"the engine root offers no answer taking hand uids {want}")
            sid = self._apply(sid, match)
            self._opening.append(match)
        if self._pending(sid):
            raise Stop("the engine root has a choice the game never asked")
        return sid

    # ------------------------------------------------------------------- game
    def _perform(self, env, action, before, picks):
        player = env.player
        target = None
        if action.get("target") is not None:
            target = target_creature(before, player, action["target"])
            if target is None:
                raise Stop(f"no live creature for target {action['target']}")
        if action.get("selection") is not None:
            card = cards_by_uid(before, player).get(action["selection"])
            if card is None:
                raise Stop(f"no live card for selection uid {action['selection']}")
            self._picks.append(Pick(card))
        self._picks += picks
        pcs = prop(player, "PlayerCombatState")
        kind = action["kind"]
        if kind == "play":
            card = cards_by_uid(before, player).get(action["uid"])
            if card is None:
                raise Stop(f"no live card for uid {action['uid']}")
            state = run_env.run_action(env.play_ctor.Invoke(run_env.Array[run_env.Object]([card, target])),
                                       f"play {_live_key(card)}")
            if state != "Finished":
                raise Stop(f"the game would not play {_live_key(card)} ({state})")
        elif kind == "potion":
            slot = action["slot"]
            slots = list(prop(player, "PotionSlots"))
            potion = slots[slot] if slot < len(slots) else None
            if potion is None:
                raise Stop(f"no potion in slot {slot}")
            # The belt's own entry point (the Autopilot mod's): it fills the
            # UsePotionAction's target and player ids as a click does.
            call(potion, "EnqueueManualUse", target)
        elif kind == "end":
            turn = int(prop(pcs, "TurnNumber"))
            run_env.run_action(env.end_ctor.Invoke(run_env.Array[run_env.Object]([player, run_env.Int32(turn)])),
                               "end turn")
            run_env.pump_until(lambda: not run_env.combat_live() or (
                str(prop(pcs, "Phase")) == "Play" and int(prop(pcs, "TurnNumber")) > turn), "next turn")
        else:
            raise Stop(f"unknown action kind {kind}")
        env.settle()

    def play(self, env):
        """Play the current fight with the search until it ends or stops.
        Returns the fight's result dict (also appended to `results`)."""
        run = env.run
        room = prop(run, "CurrentRoom")
        encounter = str(prop(prop(room, "Encounter"), "Id"))
        point = str(prop(prop(run, "CurrentMapPoint"), "PointType"))
        node_type = {"Monster": "monster", "Elite": "elite", "Boss": "boss",
                     "Unknown": "event"}.get(point)
        result = {"floor": int(prop(run, "TotalFloor")), "encounter": encounter,
                  "node_type": node_type, "turns": 0, "actions": 0, "outcome": "stopped",
                  "search_seconds": 0.0}
        self._picks, self.unexpected = [], None
        self._opening = []  # the root's fight-opening answers, applied before `played`
        env.pick_hook = self.choose
        t0 = time.time()
        played = []
        request = {}
        try:
            request = {"build": BUILD, "save": env.node_save(), "opening": True,
                       "encounter": encounter}
            if node_type:
                request["node_type"] = node_type
            document = self.engine.entry(request)
            head = json.loads(document)
            if head.get("schema") != "sts-sim-canonical-v2":
                why = head.get("refusal_class") or (head.get("opening") or {}).get("refusal_class") \
                    or (head.get("refusal") or {}).get("code")
                raise Stop(f"the engine does not model this fight ({why})")
            loaded = self.engine.load(document) or {}
            if not loaded.get("ok"):
                raise Stop(f"the engine refused its own root ({loaded.get('refusal')})")
            sid = self._opening_choices(env, loaded["ok"]["state"])
            d = compare(self._doc(sid), env.player)
            if d:
                raise Stop(f"the game and the engine disagree at the root: {d}")
            while run_env.combat_live():
                doc = self._doc(sid)
                if (doc.get("player") or {}).get("over"):
                    break
                turn = int(prop(prop(env.player, "PlayerCombatState"), "TurnNumber"))
                result["turns"] = turn
                s0 = time.time()
                line, best = self._plan(sid, turn, node_type)
                result["search_seconds"] += time.time() - s0
                result["planned"] = {"won": best.get("won"), "hp": best.get("combat_hp"),
                                     "turn": best.get("turn")}
                steps, end = self._prepare(sid, line, turn, node_type)
                for action, before, picks, after, selects in steps:
                    played += [action] + selects
                    self._perform(env, action, before, picks)
                    result["actions"] += 1
                    if self.unexpected:
                        raise Stop(self.unexpected)
                    if self._picks:
                        raise Stop(f"{len(self._picks)} planned pick(s) were never asked for")
                    if run_env.combat_live():
                        d = compare(after, env.player)
                        if d:
                            raise Stop(f"the game and the engine disagree after "
                                       f"{action['kind']} {json.dumps(action)}: {d}")
                sid = end
            run_env.pump_until(lambda: not run_env.combat_live(), "the fight to end")
            dead = bool(prop(prop(env.player, "Creature"), "IsDead"))
            result["outcome"] = "lost" if dead else "won"
        except Stop as e:
            result["detail"] = str(e)
            if self.dump_dir and "disagree" in str(e):
                import pathlib
                out = pathlib.Path(self.dump_dir)
                out.mkdir(parents=True, exist_ok=True)
                name = f"{env.seed}-floor{result['floor']}-{encounter.split('.')[-1]}.json"
                dump = {"entry_request": request, "opening": self._opening, "played": played,
                        "detail": str(e)}
                (out / name).write_text(json.dumps(dump))
                result["dump"] = str(out / name)
        finally:
            env.pick_hook = None
            self._picks = []
        result["hp"] = int(prop(prop(env.player, "Creature"), "CurrentHp"))
        result["seconds"] = round(time.time() - t0, 2)
        result["search_seconds"] = round(result["search_seconds"], 2)
        self.results.append(result)
        return result
