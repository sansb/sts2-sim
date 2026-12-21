#!/usr/bin/env python3
"""The v0.113.0 character-card pool census, from the live engine (#4181).

The v0.111.0 census (`sim/v0.111.0/python/card_pool_census.json`, #667) came
from `sim/v0.111.0/python/harness/probe_card_pools.py`. That probe hard-codes
five characters and their epochs, and builds a Splash projection from the
frozen Python coverage matrix. v0.113.0 adds the Fool, and the Python
simulator that matrix described is deleted, so this probe reuses the original
probe's helpers and records only what the Rust codegen reads:
`character_pool_order`, `character_unlock_epochs` and the per-character
`pools` rows (index, id, class, first unlock epoch, type, rarity,
multiplayer constraint, can-be-generated-in-combat).

The epochs are not hand-listed: each character's epochs are every
`<CHARACTER><n>_EPOCH` id in `EpochModel` order that the assembly defines,
read from `data/mcr_tables.v0.115.0.json["epochs"]` (the same ModelDb walk the
`.mcr` net ids come from). The pool order is `UnlockState.CharacterCardPools`
with every epoch unlocked, asserted equal to `ModelDb.AllCharacters`.

Run it with the harness venv, from the harness directory (it boots the
DLL named by STS2_GAME_DIR):

    cd sim/v0.111.0/python/harness
    STS2_GAME_DIR=<archive>/v0.113.0/data_sts2_macos_arm64 venv/bin/python \\
        ../../../v0.113.0/engine/tools/probe_card_pools.py \\
        --output ../../../v0.113.0/engine/data/card_pool_census.v0.115.0.json
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve()
CRATE = HERE.parents[1]
#: The harness (its .NET runtime and venv live only in the main checkout;
#: STS_HARNESS_DIR names it from a worktree, as content_vars_census does).
HARNESS = Path(os.environ.get(
    "STS_HARNESS_DIR", HERE.parents[3] / "v0.111.0" / "python" / "harness"))
TABLES = CRATE / "data" / "mcr_tables.v0.115.0.json"
sys.path.insert(0, str(HARNESS))

import host  # noqa: E402
import probe_card_pools as base  # noqa: E402
from host import prop  # noqa: E402
from System import Enum  # noqa: E402

BUILD = "v0.115.0"


def character_epochs(order):
    epochs = json.loads(TABLES.read_text())["epochs"]
    out = {}
    for character in order:
        pattern = re.compile(rf"^{character}(\d+)_EPOCH$")
        mine = sorted((int(m.group(1)), e) for e in epochs
                      if (m := pattern.match(e)))
        if not mine:
            raise SystemExit(f"no epochs for {character} in {TABLES.name}")
        out[character] = tuple(e for _n, e in mine)
    return out


def build_census():
    model_db = base._boot()
    all_characters = list(base.call_static(model_db, "get_AllCharacters"))
    order_from_db = [str(prop(c, "Id")).split(".", 1)[1]
                     for c in all_characters]
    epochs_by_character = character_epochs(order_from_db)
    all_epochs = tuple(e for c in order_from_db
                       for e in epochs_by_character[c])
    full_unlock = base._unlock_state(all_epochs)
    character_pools = list(prop(full_unlock, "CharacterCardPools"))
    get_unlocked = next(
        m for m in character_pools[0].GetType().BaseType.GetMethods(base.ALL)
        if str(m.Name) == "GetUnlockedCards"
        and m.GetParameters().Length == 2)
    constraint_t = get_unlocked.GetParameters()[1].ParameterType
    no_constraint = Enum.Parse(constraint_t, "None")
    pool_by_character = {base._pool_character(p): p for p in character_pools}
    order = [base._pool_character(p) for p in character_pools]
    if order != order_from_db:
        raise SystemExit(f"CharacterCardPools order {order} is not "
                         f"ModelDb.AllCharacters {order_from_db}")

    pools = {}
    for character in order:
        pool = pool_by_character[character]
        all_cards = list(prop(pool, "AllCards"))
        first_epoch = {}
        current = []
        for epochs in [(), *[tuple(epochs_by_character[character][:i + 1])
                             for i in range(len(epochs_by_character[character]))]]:
            for card in base._get_unlocked(pool, base._unlock_state(epochs),
                                           no_constraint):
                first_epoch.setdefault(base._card_id(card),
                                       epochs[-1] if epochs else None)
        rows = []
        for index, card in enumerate(all_cards):
            card_id = base._card_id(card)
            if card_id not in first_epoch:
                raise SystemExit(f"{card_id} never unlocks in {character}")
            rows.append({
                "index": index,
                "id": card_id,
                "class": str(card.GetType().Name),
                "unlock_epoch": first_epoch[card_id],
                "type": base._enum_name(prop(card, "Type")),
                "rarity": base._enum_name(prop(card, "Rarity")),
                "multiplayer_constraint": base._enum_name(
                    prop(card, "MultiplayerConstraint")),
                "can_be_generated_in_combat": bool(
                    prop(card, "CanBeGeneratedInCombat")),
            })
        pools[character] = {"pool_type": str(pool.GetType().FullName),
                            "cards": rows}

    release = json.loads((host.GAME.parent / "release_info.json").read_text())
    if release["version"] != BUILD:
        raise SystemExit(f"booted {release['version']}, not {BUILD}")
    dll = host.GAME / "sts2.dll"
    return {
        "schema": 1,
        "game_build": {
            "version": release["version"],
            "commit": release["commit"],
            "sts2_dll_sha256": hashlib.sha256(dll.read_bytes()).hexdigest(),
        },
        "source": {
            "kind": "headless-engine-oracle",
            "probe": "sim/v0.115.0/engine/tools/probe_card_pools.py",
        },
        "character_pool_order": order,
        "character_unlock_epochs": {c: list(epochs_by_character[c])
                                    for c in order},
        "pools": pools,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    text = json.dumps(build_census(), indent=1) + "\n"
    if args.output:
        args.output.write_text(text)
    else:
        print(text, end="")


if __name__ == "__main__":
    main()
