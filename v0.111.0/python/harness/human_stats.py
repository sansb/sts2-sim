"""What players chose, as tables a baseline policy can read.

    python human_stats.py RUN_DIR [RUN_DIR ...] --out stats.json [--min-ascension 9]

reads every single-player `.run` under the directories (a profile's
`saves/history`, or a corpus of uploads) and writes, per character:

- `cards`: a utility per card from the card rewards players were offered,
  a Bradley-Terry / conditional-logit fit where each offer is a choice among
  its cards and skipping (`skip`); shop floors are left out, since their
  `card_choices` are the unsold stock, not a choice;
- `relics`: the same over relic choices of two or more (boss relics), and
  `ancients` over the Ancient's options (Neow's, by text key);
- `events`: per event, how often each option (title key) was taken;
- `heal_below`: the HP fraction under which players rested rather than
  smithed, the threshold that agrees with the most rest-site choices;
- `upgrade_rate`: the share of each card's copies upgraded in final decks.

Winning runs count `--win-weight` times (3 by default). The output is
derived from whatever runs it reads; keep a table built from other players'
runs out of the repository.
"""
import argparse
import collections
import json
import math
from pathlib import Path

SHOP = "shop"


def _runs(dirs, min_asc):
    for d in dirs:
        for f in sorted(Path(d).expanduser().rglob("*.run")):
            try:
                r = json.loads(f.read_text())
            except (OSError, ValueError):
                continue
            if len(r.get("players") or []) != 1 or (r.get("ascension") or 0) < min_asc:
                continue
            yield r


def fit_choices(offers, l2=0.5, steps=300, lr=0.5):
    """Utilities for a conditional logit: each offer is (weight, options,
    picked option or None for "skip"); `skip` is fitted as an option of
    every offer. L2 pulls rarely-seen items to 0."""
    items = sorted({o for _, opts, _ in offers for o in opts})
    u = {i: 0.0 for i in items}
    u["skip"] = 0.0
    total = sum(w for w, _, _ in offers) or 1.0
    for _ in range(steps):
        grad = {i: -l2 * u[i] * total / max(len(items), 1) / 10 for i in u}
        for w, opts, picked in offers:
            keys = list(opts) + ["skip"]
            m = max(u[k] for k in keys)
            exps = [math.exp(u[k] - m) for k in keys]
            z = sum(exps)
            for k, e in zip(keys, exps):
                grad[k] -= w * e / z
            grad[picked or "skip"] += w
        for i in u:
            u[i] += lr * grad[i] / total * 10
    return {k: round(v, 4) for k, v in u.items()}


def build(dirs, min_asc=9, win_weight=3.0):
    card_offers = collections.defaultdict(list)
    relic_offers = collections.defaultdict(list)
    ancient_offers = collections.defaultdict(list)
    events = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))
    rests = collections.defaultdict(list)
    copies = collections.defaultdict(collections.Counter)
    upgraded = collections.defaultdict(collections.Counter)
    runs = wins = 0
    for r in _runs(dirs, min_asc):
        char = r["players"][0]["character"]
        w = win_weight if r.get("win") else 1.0
        runs += 1
        wins += bool(r.get("win"))
        for c in r["players"][0].get("deck") or []:
            copies[char][c["id"]] += 1
            upgraded[char][c["id"]] += bool(c.get("current_upgrade_level") or c.get("upgrade_level"))
        for act in r.get("map_point_history") or []:
            for point in act:
                rooms = [x.get("room_type") for x in point.get("rooms") or []]
                for ps in point.get("player_stats") or []:
                    cards = ps.get("card_choices") or []
                    if cards and SHOP not in rooms:
                        opts = [c["card"]["id"] for c in cards]
                        picked = [c["card"]["id"] for c in cards if c.get("was_picked")]
                        card_offers[char].append((w, opts, picked[0] if picked else None))
                    relics = ps.get("relic_choices") or []
                    if len(relics) >= 2:
                        picked = [x["choice"] for x in relics if x.get("was_picked")]
                        relic_offers[char].append((w, [x["choice"] for x in relics],
                                                   picked[0] if picked else None))
                    anc = ps.get("ancient_choice") or []
                    if len(anc) >= 2:
                        picked = [a["TextKey"] for a in anc if a.get("was_chosen")]
                        ancient_offers[char].append((w, [a["TextKey"] for a in anc],
                                                     picked[0] if picked else None))
                    for e in ps.get("event_choices") or []:
                        key = (e.get("title") or {}).get("key") or ""
                        if ".pages." in key:
                            events[char][key.split(".")[0]][key.rsplit(".", 1)[0]] += w
                    for choice in ps.get("rest_site_choices") or []:
                        mx = ps.get("max_hp") or 1
                        before = (ps.get("current_hp") or 0) - (ps.get("hp_healed") or 0)
                        rests[char].append((before / mx, choice == "HEAL", w))
    out = {"runs": runs, "wins": wins, "min_ascension": min_asc, "characters": {}}
    for char in sorted(set(card_offers) | set(rests)):
        heal = rests[char]
        best_t, best = 0.5, -1.0
        for t in [x / 100 for x in range(5, 100, 5)]:
            agree = sum(w for f, h, w in heal if (f < t) == h)
            if agree > best:
                best_t, best = t, agree
        out["characters"][char] = {
            "cards": fit_choices(card_offers[char]),
            "relics": fit_choices(relic_offers[char]) if relic_offers[char] else {},
            "ancients": fit_choices(ancient_offers[char]) if ancient_offers[char] else {},
            "events": {ev: dict(c) for ev, c in events[char].items()},
            "heal_below": best_t,
            "upgrade_rate": {c: round(upgraded[char][c] / n, 3) for c, n in copies[char].items() if n >= 3},
            "offers": len(card_offers[char]),
        }
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dirs", nargs="+")
    ap.add_argument("--out", required=True)
    ap.add_argument("--min-ascension", type=int, default=9)
    ap.add_argument("--win-weight", type=float, default=3.0)
    args = ap.parse_args()
    stats = build(args.dirs, args.min_ascension, args.win_weight)
    Path(args.out).write_text(json.dumps(stats, indent=1, sort_keys=True))
    print(f"{stats['runs']} runs ({stats['wins']} won): "
          + ", ".join(f"{c.split('.')[-1]} {v['offers']} offers" for c, v in stats["characters"].items()))


if __name__ == "__main__":
    main()
