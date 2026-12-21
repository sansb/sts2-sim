"""Ground-truth oracle for merchant stock and prices (src/shopprices.mjs).

Boots the real sts2.dll headlessly, builds a single-player run per
(character, seed) as probe_neow.py does, and calls the game's own
`MerchantInventory.CreateForNormalMerchant` for the player, which is what
`MerchantSynchronizer::OnMerchantEntered` (v0.113.0 RVA 0x7453c) calls on
entering a shop. Prints one JSON list of records: every slot's model id, its
listed cost, the sale flag, and the player's `shops` counter after the
inventory is built.

    STS2_GAME_DIR=sim/dll-archive/v0.113.0/data_sts2_macos_arm64 \
        venv/bin/python probe_merchant.py Ironclad,Fool AAAAAAAAAA ...

`--shops N` builds N inventories in a row, so the second and later ones start
mid-stream as a run's later shops do. `--ascension A` sets the ascension
(default 10). The unlock state is probe_neow.FULL_EPOCHS plus any
`--with-epoch NAME`.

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


def _player_and_run(seed, character, epochs, ascension):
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
    # A new run fills each player's relic grab bag before the first room:
    # RunManager::InitializeNewRun passes RunState.Rng.UpFront to
    # Player::PopulateRelicGrabBagIfNecessary (not `shops`). Without it every
    # relic slot falls back to Circlet.
    up_front = prop(prop(run, "Rng"), "UpFront")
    pn.meth(Player_t, "PopulateRelicGrabBagIfNecessary", 1).Invoke(
        player, Array[Object]([up_front]))
    return player


def _cost(entry):
    # The listed price before Hook.ModifyMerchantPrice: MerchantEntry::_cost.
    return int(pn.find("MerchantEntry").GetField("_cost", ALL).GetValue(entry))


def inventories(seed, character, epochs, ascension=10, shops=1):
    player = _player_and_run(seed, character, epochs, ascension)
    counter = pn.find("Rng").GetField("_counter", ALL)
    stream = prop(prop(player, "PlayerRng"), "Shops")
    create = [m for m in pn.find("MerchantInventory").GetMethods(ALL)
              if str(m.Name) == "CreateForNormalMerchant"][0]
    # MerchantPotionEntry::CalcCost (v0.113.0 0x133564) draws its price only
    # when TestMode is off, and the harness runs with it on. Turn it off just
    # for the inventory build, as in a real game.
    test_mode = pn.find("TestMode")
    set_on = pn.meth(test_mode, "set_IsOn", 1)
    out = []
    for _ in range(shops):
        before = int(counter.GetValue(stream))
        set_on.Invoke(None, Array[Object]([System.Boolean(False)]))
        try:
            inv = create.Invoke(None, Array[Object]([player]))
        finally:
            set_on.Invoke(None, Array[Object]([System.Boolean(True)]))
        cards = [{"id": str(prop(prop(prop(e, "CreationResult"), "Card"), "Id")),
                  "cost": _cost(e), "sale": bool(prop(e, "IsOnSale"))}
                 for e in prop(inv, "CharacterCardEntries")]
        colorless = [{"id": str(prop(prop(prop(e, "CreationResult"), "Card"), "Id")),
                      "cost": _cost(e)}
                     for e in prop(inv, "ColorlessCardEntries")]
        relics = [{"id": str(prop(prop(e, "Model"), "Id")), "cost": _cost(e)}
                  for e in prop(inv, "RelicEntries")]
        potions = [{"id": str(prop(prop(e, "Model"), "Id")), "cost": _cost(e)}
                   for e in prop(inv, "PotionEntries")]
        out.append({"counter_before": before,
                    "counter_after": int(counter.GetValue(stream)),
                    "cards": cards, "colorless": colorless,
                    "relics": relics, "potions": potions})
    return {"seed": seed, "character": character, "ascension": ascension,
            "shops": out}


def main():
    args = sys.argv[1:]
    extra, shops, ascension = [], 1, 10
    while "--with-epoch" in args:
        i = args.index("--with-epoch")
        extra.append(args[i + 1])
        del args[i:i + 2]
    if "--shops" in args:
        i = args.index("--shops")
        shops = int(args[i + 1])
        del args[i:i + 2]
    if "--ascension" in args:
        i = args.index("--ascension")
        ascension = int(args[i + 1])
        del args[i:i + 2]
    characters, seeds = args[0].split(","), args[1:]
    pn.boot()
    epochs = pn.FULL_EPOCHS + tuple(extra)
    print(json.dumps([inventories(s, c, epochs, ascension, shops)
                      for c in characters for s in seeds]))


if __name__ == "__main__":
    main()
