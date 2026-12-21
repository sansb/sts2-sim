"""Ground-truth oracle for Neow's Scroll Boxes packs (src/scrollboxes.mjs).

Boots the real sts2.dll headlessly, builds a single-player run per
(character, seed) exactly as probe_neow.py does, and calls the game's own
`ScrollBoxes.GenerateRandomBundles` on the player's PlayerRng.Rewards. Prints
one JSON list of records: seed, character, both packs, and the Rewards
counter after the call.

    STS2_GAME_DIR=sim/dll-archive/v0.113.0/data_sts2_macos_arm64 \
        venv/bin/python probe_scroll_boxes.py Ironclad,Fool \
        --with-epoch FOOL2_EPOCH AAAAAAAAAA LPTMBBTY7FQY

Up to v0.111.0 GenerateRandomBundles takes (Player) and reads
PlayerRng.Rewards itself. On v0.113.0 it takes (Player, Rng), and its only
caller, ScrollBoxes/<AfterObtained>d__4::MoveNext (RVA 0x36f3dc,
IL_0033-IL_003d), passes PlayerRng.Rewards. The probe passes the same stream.

The unlock state is probe_neow.FULL_EPOCHS plus any `--with-epoch NAME`.
FULL_EPOCHS stops at DEFECT2_EPOCH and has no Fool epoch, so leaving the flags
out exercises the locked-card filter.

LOCAL-ONLY: needs the game DLL + harness venv/dotnet (see README).
"""
import json
import sys
from pathlib import Path

HARNESS = Path(__file__).parent
sys.path.insert(0, str(HARNESS))

import probe_neow as pn  # noqa: E402  (starts CoreCLR on import)
from host import ALL, call_static, prop  # noqa: E402

import System  # noqa: E402
from System import Array, Int32, Object, String, UInt64  # noqa: E402


def packs(seed, character, epochs, ascension=10):
    ModelDb = pn.asm.GetType("MegaCrit.Sts2.Core.Models.ModelDb")
    ctor, tail = pn.host.unlock_state_ctor()
    us = ctor.Invoke(Array[Object]([
        pn.glist(System.String, [String(e) for e in epochs]),
        pn.glist(pn.find("ModelId"), []), Int32(551), *tail]))
    Player_t = pn.find("Player")
    cfnr = [m for m in Player_t.GetMethods(ALL)
            if str(m.Name) == "CreateForNewRun"
            and m.GetParameters().Length == 3][0]
    player = cfnr.Invoke(None, Array[Object]([
        call_static(ModelDb, "Get", pn.find(character)), us, UInt64(0)]))
    cft = [m for m in pn.find("RunState").GetMethods(ALL)
           if str(m.Name) == "CreateForTest"][0]
    by_name = {
        "players": pn.glist(Player_t, [player]),
        "acts": pn.glist(pn.find("ActModel"), [call_static(
            ModelDb, "Get", pn.find("Underdocks"))]),
        "modifiers": pn.glist(pn.find("ModifierModel"), []),
        "gameMode": System.Enum.Parse(pn.find("GameMode"), "Standard"),
        "isCustomGame": System.Boolean(False),
        "ascensionLevel": Int32(ascension),
        "seed": String(seed),
    }
    run = cft.Invoke(None, Array[Object](
        [by_name[str(p.Name)] for p in cft.GetParameters()]))
    RM = pn.find("RunManager")
    rmi = call_static(RM, "get_Instance")
    pn.meth(RM, "set_State", 1).Invoke(rmi, Array[Object]([run]))
    pn.meth(RM, "set_AscensionManager", 1).Invoke(rmi, Array[Object]([
        pn._ascension_manager(ascension)]))

    rewards = prop(prop(player, "PlayerRng"), "Rewards")
    counter = pn.find("Rng").GetField("_counter", ALL)
    before = int(counter.GetValue(rewards))
    gen = [m for m in pn.find("ScrollBoxes").GetMethods(ALL)
           if str(m.Name) == "GenerateRandomBundles"][0]
    args = [player] if gen.GetParameters().Length == 1 else [player, rewards]
    out = gen.Invoke(None, Array[Object](args))
    return {
        "seed": seed,
        "character": character,
        "packs": [[str(prop(c, "Id")) for c in bundle] for bundle in out],
        "rewards_counter_before": before,
        "rewards_counter_after": int(counter.GetValue(rewards)),
    }


def main():
    args = sys.argv[1:]
    extra = []
    while "--with-epoch" in args:
        i = args.index("--with-epoch")
        extra.append(args[i + 1])
        del args[i:i + 2]
    characters, seeds = args[0].split(","), args[1:]
    pn.boot()
    epochs = pn.FULL_EPOCHS + tuple(extra)
    print(json.dumps([packs(s, c, epochs) for c in characters for s in seeds]))


if __name__ == "__main__":
    main()
