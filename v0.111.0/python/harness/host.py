"""STS2 headless host: loads sts2.dll in bare CoreCLR with a Godot shim.

Bootstrap order matters:
  1. start CoreCLR (game's target: net9.0)
  2. load sts2.dll + resolve deps from the game dir
  3. TestMode.TurnOnInternal()  -- MegaCrit's own headless switch
  4. Harmony-patch the GodotSharp natives that game code touches headlessly
  5. SaveManager(MockGodotFileIo) + MockInstanceForTesting
"""
import json
import os
from pathlib import Path

SPIKE = Path(__file__).parent
# STS2_GAME_DIR points at an alternate data_sts2_macos_arm64 dir (e.g. a
# sim/dll-archive/<version>/ snapshot) so probes can load archived builds;
# default is the live Steam install.
GAME = Path(os.environ["STS2_GAME_DIR"]) if os.environ.get("STS2_GAME_DIR") \
    else Path.home() / ("Library/Application Support/Steam/steamapps/common/"
                        "Slay the Spire 2/SlayTheSpire2.app/Contents/Resources/"
                        "data_sts2_macos_arm64")

# The runtimeconfig is static (game targets net9.0) but gitignored, so a fresh
# clone/worktree lacks it and CoreCLR fails with InvalidConfigFile (0x80008093).
# Write it on import if missing (#329).
_RUNTIMECONFIG = SPIKE / "spike.runtimeconfig.json"
if not _RUNTIMECONFIG.exists():
    _RUNTIMECONFIG.write_text(json.dumps({"runtimeOptions": {
        "tfm": "net9.0",
        "framework": {"name": "Microsoft.NETCore.App", "version": "9.0.0"},
        "rollForward": "LatestPatch",
    }}, indent=2) + "\n")

from pythonnet import set_runtime
from clr_loader import get_coreclr
set_runtime(get_coreclr(runtime_config=str(SPIKE / "spike.runtimeconfig.json"),
                        dotnet_root=str(SPIKE / "dotnet")))
import clr  # noqa: F401
from System.Reflection import Assembly, BindingFlags
from System.Runtime.Loader import AssemblyLoadContext
from System import Activator, Array, Object, Type, String, Boolean

def _resolving(ctx, name):
    p = GAME / (name.Name + ".dll")
    return ctx.LoadFromAssemblyPath(str(p)) if p.exists() else None

AssemblyLoadContext.Default.Resolving += _resolving
asm = Assembly.LoadFrom(str(GAME / "sts2.dll"))
godot_asm = Assembly.LoadFrom(str(GAME / "GodotSharp.dll"))
harmony_asm = Assembly.LoadFrom(str(GAME / "0Harmony.dll"))

ALL = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance


def unlock_state_ctor():
    """`UnlockState(IEnumerable<string> epochs, IEnumerable<ModelId> seen,
    int numberOfRuns[, int wongoPoints])` and the trailing args a caller
    appends after its own three.

    v0.115.0 adds the fourth parameter (`UnlockState::.ctor` RVA 0xda10,
    IL_0051-IL_0054): it only stores `WongoPoints`, which no card, potion,
    relic or map read consults, so a fresh profile's 0 keeps every probe's
    result what it was on v0.114.0 and earlier, where the 3-argument
    constructor (RVA 0xd548) had no such field.
    """
    from System import Int32
    us_t = T("UnlockState")
    for c in us_t.GetConstructors(ALL):
        ps = c.GetParameters()
        if ps.Length in (3, 4) and ps[0].ParameterType.IsGenericType:
            return c, [Int32(0)] * (ps.Length - 3)
    raise LookupError("no list constructor on UnlockState")


def T(name, from_asm=None):
    t = (from_asm or asm).GetType(name)
    if t is None:
        for a in (asm, godot_asm):
            for tt in a.GetTypes():
                if str(tt.FullName) == name or str(tt.Name) == name:
                    return tt
    assert t is not None, f"type not found: {name}"
    return t


def method(t, name, nargs=None):
    ms = [m for m in t.GetMethods(ALL) if str(m.Name) == name
          and (nargs is None or m.GetParameters().Length == nargs)]
    assert ms, f"no method {name} on {t}"
    return ms[0]


def call_static(t, name, *args):
    m = method(t, name, len(args))
    return m.Invoke(None, Array[Object](list(args)) if args else None)


def rng_counter(stream):
    """An `Rng`'s draw counter. v0.111.0 keeps it in the field `_counter`;
    v0.107.1 declares the auto-property `Counter` instead, so the storage is
    `<Counter>k__BackingField` (the two assemblies' Field tables, compared by
    `compare_managed_assemblies.py`)."""
    t = stream.GetType()
    fld = (t.GetField("_counter", ALL)
           or t.GetField("<Counter>k__BackingField", ALL))
    if fld is None:
        raise RuntimeError(f"{t}: no draw counter field on this build")
    return int(fld.GetValue(stream))


def call(obj, name, *args):
    m = method(obj.GetType(), name, len(args))
    return m.Invoke(obj, Array[Object](list(args)) if args else None)


def prop(obj, name):
    t = obj.GetType()
    while t is not None:
        p = t.GetProperty(name, ALL)
        if p is not None:
            return p.GetValue(obj)
        t = t.BaseType
    raise AttributeError(name)


def initialize_run_lobby(run_manager, service, run):
    """Invoke the single-player lobby seam across the v0.109/v0.110 ABI.

    v0.110.1 added an optional initial-player sequence used only by the
    multiplayer branch.  A headless single-player service takes the same
    path as before and must pass null for that third argument.

    Current-build cite: v0.110.1/db5d3552 InitializeRunLobby RVA 0x50464,
    parameters (INetGameService, RunState, IEnumerable<RunLobbyPlayer>).
    IL_000d-0017 tests service.Type.IsMultiplayer; the false branch jumps to
    IL_0045 without reading arg3. The only arg3 read is multiplayer-only at
    IL_0023, so null is exact on the headless single-player path.
    """
    candidate = method(run_manager.GetType(), "InitializeRunLobby")
    nargs = candidate.GetParameters().Length
    assert nargs in (2, 3), f"unknown InitializeRunLobby arity: {nargs}"
    args = [service, run]
    if nargs == 3:
        args.append(None)
    return candidate.Invoke(run_manager, Array[Object](args))


def start_combat_internal(combat_manager):
    """Start combat across the one-shot v0.109 and turn-loop v0.110 ABIs.

    v0.109's task completes once the opening turn is ready, so this helper
    waits for it.  v0.110's task *is the combat-long turn loop* and remains
    pending while the player chooses actions; return that task to keep alive.

    Current-build cites (v0.110.1/db5d3552): SetUpCombat RVA 0x139268
    constructs CombatTurnState at IL_001f-0025 and stores `_turnState` at
    IL_0026-0028. StartCombatInternal RVA 0x139510 takes that exact
    CombatTurnState (wrapper capture IL_0020-0023). Its nested
    `<StartCombatInternal>d__96::MoveNext` RVA 0x3f4234 awaits turn ends and
    switches sides, then loops while turnState.IsLive at IL_05da-05e5; the
    task sets its result only after that loop at IL_060c-0621.
    """
    candidate = method(combat_manager.GetType(), "StartCombatInternal")
    nargs = candidate.GetParameters().Length
    assert nargs in (0, 1), f"unknown StartCombatInternal arity: {nargs}"
    if nargs == 0:
        task = candidate.Invoke(combat_manager, None)
        task.GetAwaiter().GetResult()
        return None
    owner = combat_manager.GetType()
    turn_state = None
    while owner is not None:
        field = owner.GetField("_turnState", ALL)
        if field is not None:
            turn_state = field.GetValue(combat_manager)
            break
        owner = owner.BaseType
    assert turn_state is not None, "SetUpCombat did not create _turnState"
    return candidate.Invoke(combat_manager, Array[Object]([turn_state]))


# ------------------------------------------- build-gated construction seams
# The test seams below changed shape between builds. Each helper picks the
# shape by the signature the loaded sts2.dll declares (which is the build:
# v0.111.0 has one shape, v0.113.0 onward the other) and refuses by name on
# a shape it does not know, rather than guessing an argument list (#4475).

def _by_param_name(member, given, what):
    names = [str(p.Name) for p in member.GetParameters()]
    unknown = [n for n in names if n not in given]
    if unknown:
        raise RuntimeError(f"{what}: unknown parameter(s) {unknown} on this build; "
                           "read the new signature before passing anything")
    return Array[Object]([given[n] for n in names])


def create_for_test(players, acts, modifiers, ascension, seed):
    """`RunState.CreateForTest` for a Standard run.

    v0.111.0: (players, acts, modifiers, gameMode, ascensionLevel, seed).
    v0.113.0 onward, v0.113.1 and v0.114.0 included: `isCustomGame` sits
    between gameMode and ascensionLevel. v0.114.0 `RunState::CreateForTest`
    RVA 0x52bb8 hands it (arg4) to CreateShared at IL_0076 beside gameMode
    (IL_0075); a Standard run is not a custom game, so it is false.
    """
    from System import Enum, Int32
    cft = method(T("RunState"), "CreateForTest")
    given = {"players": players, "acts": acts, "modifiers": modifiers,
             "gameMode": Enum.Parse(T("GameMode"), "Standard"),
             "isCustomGame": Boolean(False),
             "ascensionLevel": Int32(int(ascension)), "seed": seed}
    return cft.Invoke(None, _by_param_name(cft, given, "RunState.CreateForTest"))


def create_for_new_run(players, acts, modifiers, ascension, seed):
    """`RunState.CreateForNewRun` for a Standard run.

    v0.113.0 onward (v0.113.0, v0.113.1 and v0.114.0 read) `bool isCustom`
    sits between gameMode and ascensionLevel; v0.111.0 has none. The game's
    own caller, NGame/<StartNewSingleplayerRun>d__145::MoveNext RVA
    0x46fa98, passes its `isCustomGame` argument there (IL_0068); a Standard
    run started from character select is not a custom game, so it is false.
    """
    from System import Enum, Int32, String
    cfnr = method(T("RunState"), "CreateForNewRun")
    given = {"players": players, "acts": acts, "modifiers": modifiers,
             "gameMode": Enum.Parse(T("GameMode"), "Standard"),
             "isCustom": Boolean(False),
             "ascensionLevel": Int32(int(ascension)), "seed": String(seed)}
    return cfnr.Invoke(None, _by_param_name(cfnr, given, "RunState.CreateForNewRun"))


def ascension_manager(level):
    """`AscensionManager` for a Standard run at `level`: `(Int32 level)` up to
    v0.111.0, `(GameMode gameMode, Int32 level)` from v0.113.0."""
    from System import Enum, Int32
    ctors = [c for c in T("AscensionManager").GetConstructors(ALL) if not c.IsStatic
             and str(c.GetParameters()[c.GetParameters().Length - 1].ParameterType.Name) == "Int32"]
    assert len(ctors) == 1, f"AscensionManager: {len(ctors)} Int32-level constructors"
    given = {"gameMode": Enum.Parse(T("GameMode"), "Standard"),
             "level": Int32(int(level))}
    return ctors[0].Invoke(_by_param_name(ctors[0], given, "AscensionManager"))


def combat_state(encounter, run):
    """`new CombatState(...)` the way the game's own `CombatRoom` builds it.

    v0.111.0 `CombatRoom::.ctor` RVA 0x58960 passes the run's Modifiers,
    BadgeModels and MultiplayerScalingModel (IL_0046, IL_0052, IL_005e).
    v0.113.0 onward the constructor takes `runModels` and `dominion` in place
    of the scaling model; v0.114.0 `CombatRoom::.ctor` RVA 0x5d384 passes
    `IRunState::get_RunModels` (IL_005e) and `IRunState::get_Dominion`
    (IL_006a) into `newobj CombatState::.ctor` (IL_006f).
    """
    ctors = [c for c in T("CombatState").GetConstructors(ALL) if not c.IsStatic]
    assert len(ctors) == 1, f"CombatState: {len(ctors)} instance constructors"
    given = {"encounter": encounter, "runState": run}
    for name, run_prop in (("modifiers", "Modifiers"), ("badgeModels", "BadgeModels"),
                           ("multiplayerScalingModel", "MultiplayerScalingModel"),
                           ("runModels", "RunModels"), ("dominion", "Dominion")):
        if any(str(p.Name) == name for p in ctors[0].GetParameters()):
            given[name] = prop(run, run_prop)
    return ctors[0].Invoke(_by_param_name(ctors[0], given, "CombatState"))


def upgrade_internal(card):
    """`CardModel.UpgradeInternal` on a card outside combat (a deck card).

    v0.114.0 added `bool silent` (`CardModel::UpgradeInternal` RVA 0x845b0):
    it only skips invoking the `Upgraded` event (IL_0044-0045 branch over
    IL_0047-0052). v0.113.1 (RVA 0x83eec) always invokes it, so false keeps
    the earlier builds' behaviour.
    """
    m = method(card.GetType(), "UpgradeInternal")
    given = {"silent": Boolean(False)}
    args = _by_param_name(m, given, "CardModel.UpgradeInternal")
    return m.Invoke(card, args if args.Length else None)


def use_local_selector(selector):
    """Install `selector` as the local player's card selector; returns the
    scope (Dispose it to remove the selector).

    v0.111.0: `CardSelectCmd.PushSelector(selector, localOnly: true)`
    (RVA 0x131900) pushes on the static `_localSelectorStack`, which
    `CardSelectCmd.get_LocalSelector` peeks.
    v0.113.0 onward there is no `PushSelector` on CardSelectCmd: the local
    selector is the field `CardSelectorStack._localSelector` of
    `RunManager.Instance.CardSelectorStack`, which `RunManager::
    InitializeShared` (v0.114.0 RVA 0x4ff78) creates at IL_00d6-00db, so call
    this after InitializeShared. v0.114.0 `CardSelectorStack::
    UseLocalSelector` RVA 0x154d27 sets it (IL_0014-0016) unless one is
    already set (it throws, IL_0001-0013), and `CardSelectCmd/
    <FromCombatPile>d__6::MoveNext` RVA 0x444b30 reads it through
    `RunManager::get_CardSelectorStack` / `get_LocalSelector` at
    IL_02bb-02c5, after the choice pause, as v0.111.0 read its stack.
    """
    if has_static_selector_stacks():
        return method(T("CardSelectCmd"), "PushSelector", 2).Invoke(
            None, Array[Object]([selector, Boolean(True)]))
    rmi = call_static(T("RunManager"), "get_Instance")
    stack = prop(rmi, "CardSelectorStack")
    if stack is None:
        raise RuntimeError("RunManager.CardSelectorStack is unset: call "
                           "use_local_selector after InitializeShared")
    return call(stack, "UseLocalSelector", selector)


def has_static_selector_stacks():
    """True on v0.111.0, whose selectors live in `CardSelectCmd`'s static
    stacks; False from v0.113.0, where they live in the run's
    `RunManager.CardSelectorStack` (made per run by InitializeShared)."""
    return any(str(m.Name) == "PushSelector" for m in T("CardSelectCmd").GetMethods(ALL))


def push_selector(selector, player):
    """Push `selector` as the (non-local) selector that answers `player`'s
    selections on the test path; returns the scope to Dispose.

    v0.111.0: `CardSelectCmd.PushSelector(selector, localOnly: false)`
    (RVA 0x131900) pushes on the static `_selectorStack` that
    `CardSelectCmd.get_Selector` peeks (CardReward/<OnSelect>d__49 RVA
    0x3125b0 IL_0172).
    v0.113.0 onward the stack is per player: v0.114.0 `CardSelectorStack::
    PushSelector` RVA 0x154d04 pushes on `GetSelectorStackForPlayer(player)`
    (IL_000c-0016), which `CardSelectorStack::GetSelector` RVA 0x154c10
    peeks (IL_000c-0028), as CardReward/<OnSelect>d__50 RVA 0x354194 does at
    IL_017c and CardSelectCmd/<FromCombatPile>d__6 at IL_00a5.
    """
    if has_static_selector_stacks():
        return method(T("CardSelectCmd"), "PushSelector", 2).Invoke(
            None, Array[Object]([selector, Boolean(False)]))
    rmi = call_static(T("RunManager"), "get_Instance")
    stack = prop(rmi, "CardSelectorStack")
    if stack is None:
        raise RuntimeError("RunManager.CardSelectorStack is unset: call "
                           "push_selector after InitializeShared")
    return call(stack, "PushSelector", player, selector)


def merchant_synchronizer():
    """`RunManager.Instance.MerchantSynchronizer` from v0.113.0 on, or None on
    v0.111.0, whose merchant inventories live on the `MerchantRoom`.

    v0.114.0 `RunManager::InitializeShared` sets it; `MerchantRoom/
    <EnterInternal>d__7::MoveNext` RVA 0x35311c calls its `OnMerchantEntered
    (null)` at IL_003f-004a, which builds each player's inventory with
    `MerchantInventory.CreateForNormalMerchant` (`MerchantSynchronizer::
    OnMerchantEntered` RVA 0x74a30 IL_0030-006b). v0.113.1 is the same shape
    (`OnMerchantEntered` RVA 0x7458c, `<EnterInternal>d__7` RVA 0x34f2b8).
    """
    p = T("RunManager").GetProperty("MerchantSynchronizer", ALL)
    if p is None:
        return None
    sync = p.GetValue(call_static(T("RunManager"), "get_Instance"))
    if sync is None:
        raise RuntimeError("RunManager.MerchantSynchronizer is unset: call "
                           "merchant_inventory after InitializeShared")
    return sync


def merchant_inventory(room):
    """The local player's `MerchantInventory` in the merchant room `room`.

    v0.111.0: `MerchantRoom::GetLocalInventory` RVA 0x59134 indexes the
    room's own `Inventories` by the local player's slot (IL_000c-002f).
    v0.113.0 onward the room keeps none: v0.114.0 `MerchantSynchronizer::
    GetLocalInventory` RVA 0x74b16 is `GetInventoryFor(LocalContext.GetMe
    (_runState))` (IL_0001-000d), which `<EnterInternal>d__7` itself reads
    at IL_0096-00a0 and `NMerchantRoom::_Ready` reads for the view (v0.113.1:
    RVA 0x74672).
    """
    sync = merchant_synchronizer()
    if sync is None:
        return call(room, "GetLocalInventory")
    return call(sync, "GetLocalInventory")


def purchase_merchant_entry(inventory, entry):
    """Buy `entry` from the local player's `inventory` the way the merchant
    slot's click does; returns the game's `Task<bool>` (await it).

    v0.111.0: `NMerchantSlot/<OnSelected>d__29::MoveNext` RVA 0x42af88 calls
    `NMerchantSlot::OnTryPurchase(inventory)` (IL_0023-0036), which reaches
    `MerchantEntry::OnTryPurchaseWrapper(inventory, ignoreCost: false, ...)`
    (RVA 0x11c038).
    v0.113.0 onward the slot goes through the synchronizer: v0.114.0
    `NMerchantSlot/<OnSelected>d__35::MoveNext` RVA 0x491a3c IL_0023-0033
    calls `RunManager.Instance.MerchantSynchronizer.PurchaseLocalEntry
    (Entry)` (v0.113.1: RVA 0x48c3bc). v0.114.0 `MerchantSynchronizer/
    <PurchaseLocalEntry>d__10::MoveNext` RVA 0x35a320 refuses an entry with
    no id (IL_0073-0093), takes the player's inventory's purchase lock
    (`TryBeginPurchase`, IL_0094-00c8; false if a purchase is in flight),
    sends `MerchantEntryPurchasedMessage` (IL_00d8-0112), runs
    `PurchaseEntry(GetMe, id)` (IL_0117-0137; `MerchantSynchronizer::
    PurchaseEntry` RVA 0x74c1c IL_000c-0028 calls the player's inventory's
    `TryPurchaseEntryWithIdUnsynchronized`, whose RVA 0x133f54 IL_008e-0091
    calls `MerchantEntry::OnTryPurchaseUnsynchronized(inventory, ignoreCost:
    false)`), and releases the lock
    in a finally (`EndPurchase`, IL_019c-01a2). v0.113.1: RVA 0x3563bc.
    """
    sync = merchant_synchronizer()
    if sync is None:
        wrapper = method(entry.GetType(), "OnTryPurchaseWrapper")
        args = [inventory, Boolean(False)] + [Boolean(True)] * (wrapper.GetParameters().Length - 2)
        return wrapper.Invoke(entry, Array[Object](args))
    # PurchaseLocalEntry buys from the synchronizer's inventory for the
    # entry's player, not from `inventory`: refuse if they differ.
    if not Object.ReferenceEquals(call(sync, "GetLocalInventory"), inventory):
        raise RuntimeError("purchase_merchant_entry: the inventory is not the "
                           "MerchantSynchronizer's local inventory")
    return call(sync, "PurchaseLocalEntry", entry)


def pick_treasure_relic(sync, index):
    """Pick relic `index` of the chest through `TreasureRoomRelicSynchronizer`
    `sync` (`PickRelicLocally`, as `NTreasureRoomRelicCollection::PickRelic`
    calls it) and return the `RelicPickingResult`s its `RelicsAwarded` event
    carries. The caller grants them, as the view does.

    v0.111.0: `RelicsAwarded` is `Action<List<RelicPickingResult>>`;
    `TreasureRoomRelicSynchronizer::AwardRelics` RVA 0x72c80 raises it with
    the results alone (IL_0282-0292).
    v0.113.0 onward it is `Action<List<RelicPickingResult>, bool>` and the
    bool says picking is over: v0.114.0 `AwardRelics` RVA 0x784d4 passes
    `_currentRound >= _rounds - 1` (IL_0311-0335), v0.113.1 `AwardRelics`
    RVA 0x77e24 `_roundsLeft == 1` (IL_030a-0324), and `CompleteWithNoRelics`
    passes true (v0.114.0 RVA 0x7887d IL_0012-0024; v0.113.1 RVA 0x781bd).
    `BeginRelicPicking` sets one round (v0.114.0 RVA 0x77cd4 IL_0147-0150)
    except in `GameMode` 4, Blitz, which gets two (IL_00d9-00e9; v0.113.1
    RVA 0x77824 IL_00ce-0100). The view only reads the bool after granting:
    v0.114.0 `NTreasureRoomRelicCollection/<AnimateRelicAwards>d__29::
    MoveNext` RVA 0x48b398 runs `RelicCmd.Obtain(result.relic.ToMutable(),
    result.player, -1)` for every result not `Skipped` (3) at IL_07b6-0807
    whatever the bool, then on true completes the picking task (IL_08df-
    08ed) and on false re-indexes the remaining holders for another round
    (IL_08f7-09a9). v0.113.1: RVA 0x485d3c, the same offsets.

    So the grant does not depend on the bool, but a false one leaves a
    round the harness does not drive: refuse it by name. Refuse too if the
    event never fired, which would drop the relic silently.
    """
    from System import Action, Int32, Nullable
    from System.Collections.Generic import List
    from MegaCrit.Sts2.Core.Entities.TreasureRelicPicking import RelicPickingResult
    ev = sync.GetType().GetEvent("RelicsAwarded", ALL)
    arity = ev.EventHandlerType.GetGenericArguments().Length
    raised, finished = [], []
    if arity == 1:
        handler = Action[List[RelicPickingResult]](lambda rs: raised.append(list(rs)))
    elif arity == 2:
        def got(rs, done):
            raised.append(list(rs))
            finished.append(bool(done))
        handler = Action[List[RelicPickingResult], Boolean](got)
    else:
        raise RuntimeError(f"pick_treasure_relic: RelicsAwarded is "
                           f"{ev.EventHandlerType}, not read")
    call(sync, "add_RelicsAwarded", handler)
    try:
        call(sync, "PickRelicLocally", Nullable[Int32](Int32(index)))
    finally:
        call(sync, "remove_RelicsAwarded", handler)
    if not raised:
        raise RuntimeError("pick_treasure_relic: PickRelicLocally did not raise "
                           "RelicsAwarded")
    if not all(finished):
        raise RuntimeError("pick_treasure_relic: RelicsAwarded reported picking "
                           "unfinished (a second relic round, Blitz); not driven")
    return [r for rs in raised for r in rs]


# ---------------------------------------------------------------- Godot shim
from System.Reflection.Emit import (AssemblyBuilder, AssemblyBuilderAccess,
                                    OpCodes)
from System.Reflection import (AssemblyName, MethodAttributes,
                               CallingConventions, ParameterAttributes)
PARAM_NONE = getattr(ParameterAttributes, "None")

_ab = AssemblyBuilder.DefineDynamicAssembly(AssemblyName("GodotShim"),
                                            AssemblyBuilderAccess.Run)
_mod = _ab.DefineDynamicModule("GodotShim")
_shim_n = 0


def _emit_skip_prefix(result_type=None, fill=None, uninit_type=None):
    """Build `static bool Prefix([ref T __result])` returning false (skip original)."""
    global _shim_n
    _shim_n += 1
    tb = _mod.DefineType(f"Shim{_shim_n}")
    if result_type is None:
        ptypes = Array[Type]([])
    else:
        ptypes = Array[Type]([result_type.MakeByRefType()])
    mb = tb.DefineMethod("Prefix",
                         MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard,
                         Boolean, ptypes)
    if result_type is not None:
        mb.DefineParameter(1, PARAM_NONE, "__result")
    il = mb.GetILGenerator()
    if result_type is not None:
        il.Emit(OpCodes.Ldarg_0)
        if fill == "empty_string_array":
            il.Emit(OpCodes.Ldc_I4_0)
            il.Emit.Overloads[OpCodes.Newarr.GetType(), Type](OpCodes.Newarr, clr.GetClrType(String))
            il.Emit(OpCodes.Stind_Ref)
        elif fill == "empty_string":
            il.Emit(OpCodes.Ldstr, "")
            il.Emit(OpCodes.Stind_Ref)
        elif isinstance(fill, tuple) and fill[:1] == ("literal_string",):
            il.Emit(OpCodes.Ldstr, fill[1])
            il.Emit(OpCodes.Stind_Ref)
        elif fill == "false":
            il.Emit(OpCodes.Ldc_I4_0)
            il.Emit(OpCodes.Stind_I1)
        elif fill == "zero_i4":
            il.Emit(OpCodes.Ldc_I4_0)
            il.Emit(OpCodes.Stind_I4)
        elif fill == "zero_i8":
            il.Emit(OpCodes.Ldc_I4_0)
            il.Emit(OpCodes.Conv_I8)
            il.Emit(OpCodes.Stind_I8)
        elif fill == "completed_task":
            from System.Threading.Tasks import Task as _Task
            get_ct = clr.GetClrType(_Task).GetMethod("get_CompletedTask")
            il.EmitCall(OpCodes.Call, get_ct, None)
            il.Emit(OpCodes.Stind_Ref)
        elif fill == "uninit":
            # __result = RuntimeHelpers.GetUninitializedObject(typeof(T)) —
            # a managed shell with no native side; only safe when callers
            # never invoke natives on it (they get patched too).
            from System.Runtime.CompilerServices import RuntimeHelpers as _RH
            il.Emit.Overloads[OpCodes.Ldtoken.GetType(), Type](OpCodes.Ldtoken, uninit_type or result_type)
            gtfh = clr.GetClrType(Type).GetMethod("GetTypeFromHandle")
            il.EmitCall(OpCodes.Call, gtfh, None)
            guo = clr.GetClrType(_RH).GetMethod("GetUninitializedObject")
            il.EmitCall(OpCodes.Call, guo, None)
            il.Emit.Overloads[OpCodes.Castclass.GetType(), Type](OpCodes.Castclass, uninit_type or result_type)
            il.Emit(OpCodes.Stind_Ref)
        elif fill == "big_r8":
            il.Emit.Overloads[OpCodes.Ldc_R8.GetType(), System.Double](OpCodes.Ldc_R8, 1e9)
            il.Emit(OpCodes.Stind_R8)
        elif fill == "null":
            il.Emit(OpCodes.Ldnull)
            il.Emit(OpCodes.Stind_Ref)
        else:
            raise ValueError(fill)
    il.Emit(OpCodes.Ldc_I4_0)   # return false -> skip original
    il.Emit(OpCodes.Ret)
    t = tb.CreateType()
    return t.GetMethod("Prefix")


Harmony = harmony_asm.GetType("HarmonyLib.Harmony")
HarmonyMethod = harmony_asm.GetType("HarmonyLib.HarmonyMethod")
_h = Activator.CreateInstance(Harmony, Array[Object](["sts2-headless-shim"]))
_patch = [m for m in Harmony.GetMethods(ALL)
          if str(m.Name) == "Patch" and m.GetParameters().Length == 5][0]


def patch_skip(t, method_name, result_type=None, fill=None, nargs=None):
    orig = method(t, method_name, nargs)
    pre = _emit_skip_prefix(result_type, fill)
    hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
    _patch.Invoke(_h, Array[Object]([orig, hm, None, None, None]))


import System
_string_array_t = System.Type.GetType("System.String[]")


def install_shim():
    GD = godot_asm.GetType("Godot.GD")
    OS = godot_asm.GetType("Godot.OS")
    for name in ("Print", "PrintErr", "PrintRich", "PushError", "PushWarning", "PrintRaw"):
        for m in GD.GetMethods(ALL):
            if str(m.Name) == name and m.DeclaringType == GD:
                pre = _emit_skip_prefix()
                hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
                _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))
    fills = {
        "GetCmdlineArgs": (_string_array_t, "empty_string_array"),
        "HasFeature": (clr.GetClrType(Boolean), "false"),
        "GetUserDataDir": (clr.GetClrType(String), "empty_string"),
    }
    for m in OS.GetMethods(ALL):
        n = str(m.Name)
        if n in fills:
            rt, fill = fills[n]
            pre = _emit_skip_prefix(rt, fill)
            hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
            _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))
    # StringName/NodePath intern strings in the engine; headless -> null native call.
    for tn in ("Godot.StringName", "Godot.NodePath"):
        SN = godot_asm.GetType(tn)
        for m in SN.GetMethods(ALL):
            if str(m.Name) == "op_Implicit":
                rt = m.ReturnType
                fill = "empty_string" if str(rt.Name) == "String" else "null"
                pre = _emit_skip_prefix(rt, fill)
                hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
                _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))
        for c in SN.GetConstructors(ALL):
            if c.IsStatic:
                continue
            pre = _emit_skip_prefix()
            hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
            _patch.Invoke(_h, Array[Object]([c, hm, None, None, None]))


def _emit_console_print_prefix():
    """static bool Prefix(string text) { Console.WriteLine(text); return false; }"""
    global _shim_n
    _shim_n += 1
    tb = _mod.DefineType(f"Shim{_shim_n}")
    mb = tb.DefineMethod("Prefix",
                         MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard,
                         Boolean, Array[Type]([clr.GetClrType(String)]))
    mb.DefineParameter(1, PARAM_NONE, "text")
    il = mb.GetILGenerator()
    console_wl = clr.GetClrType(System.Console).GetMethod(
        "WriteLine", Array[Type]([clr.GetClrType(String)]))
    il.Emit(OpCodes.Ldstr, "[GAME] ")
    il.Emit(OpCodes.Ldarg_0)
    concat = clr.GetClrType(String).GetMethod(
        "Concat", Array[Type]([clr.GetClrType(String), clr.GetClrType(String)]))
    il.EmitCall(OpCodes.Call, concat, None)
    il.EmitCall(OpCodes.Call, console_wl, None)
    il.Emit(OpCodes.Ldc_I4_0)
    il.Emit(OpCodes.Ret)
    t = tb.CreateType()
    return t.GetMethod("Prefix")


def _auto_fill(rt):
    n = str(rt.Name)
    if n == "Void":
        return None, None
    if n == "Task":
        return rt, "completed_task"
    if n == "String":
        return rt, "empty_string"
    if n == "Boolean":
        return rt, "false"
    if n == "Int32":
        return rt, "zero_i4"
    if n in ("UInt64", "Int64"):
        return rt, "zero_i8"
    return rt, "null"  # reference types


def _patch_skip_named(type_simple_name, method_name, rt=None, fill=None):
    T2 = None
    for t in asm.GetTypes():
        if str(t.Name) == type_simple_name:
            T2 = t
    for m in T2.GetMethods(ALL):
        if m.DeclaringType == T2 and str(m.Name) == method_name:
            mrt, mfill = (rt, fill) if rt is not None else _auto_fill(m.ReturnType)
            pre = _emit_skip_prefix(mrt, mfill)
            hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
            _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))


def _patch_skip_constructor(type_simple_name, nargs=0):
    """Skip a headless-unsafe instance constructor with an exact arity."""
    t = T(type_simple_name)
    ctors = [c for c in t.GetConstructors(ALL)
             if not c.IsStatic and c.GetParameters().Length == nargs]
    assert len(ctors) == 1, \
        f"expected one {type_simple_name} constructor/{nargs}, got {len(ctors)}"
    pre = _emit_skip_prefix()
    hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
    _patch.Invoke(_h, Array[Object]([ctors[0], hm, None, None, None]))


def install_game_shims():
    """Game-level methods whose bodies need engine state (timing/vfx juice)."""
    from System.Threading.Tasks import Task as _Task
    from System import UInt64 as _U64
    _patch_skip_named("NHitStop", "HitStopTask", clr.GetClrType(_Task), "completed_task")
    _patch_skip_named("PeerInputSynchronizer", "GetTicksMsec", clr.GetClrType(_U64), "zero_i8")
    _patch_skip_named("TalkCmd", "Play")
    _patch_skip_named("ThinkCmd", "Play")
    # v0.111.0: NetSingleplayerGameService constructs PeerVersionInfo.LocalDefault,
    # which initializes PlatformUtil before asking for the release version.
    # Both platform-strategy constructors enter native Godot/Steam state that
    # does not exist in bare CoreCLR.  LocalDefault only needs the null
    # strategy's constant PlatformBranch.None; skip both native constructors
    # so PlatformUtil's managed cctor can install harmless strategy shells.
    _patch_skip_constructor("NullPlatformUtilStrategy")
    _patch_skip_constructor("SteamPlatformUtilStrategy")
    # NGame.GetGameVersion otherwise enters ReleaseInfoManager/Godot.OS to
    # locate release_info.json and dereferences ClassDB.  The harness already
    # loads that exact release file for every report, so return its version
    # through this otherwise engine-only path.
    release = json.loads((GAME.parent / "release_info.json").read_text())
    _patch_skip_named(
        "NGame", "GetGameVersion", clr.GetClrType(String),
        ("literal_string", release["version"]))
    # v0.109: OnPlayWrapper queries the table for the visual card (multi-play
    # anim); scene lookups have no headless guard
    _patch_skip_named("NCard", "FindOnTable")
    GTime = godot_asm.GetType("Godot.Time")
    for m in GTime.GetMethods(ALL):
        if str(m.Name) == "GetTicksMsec":
            pre = _emit_skip_prefix(clr.GetClrType(_U64), "zero_i8")
            hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
            _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))
    # Frame-wait pacing paths (CardPileCmd.Shuffle) do
    # Engine.GetMainLoop().Root.GetProcessDeltaTime() with no headless guard.
    # Serve an uninitialized SceneTree/Window shell and a huge delta so the
    # "wait this frame?" comparison always says no.
    def _patch_one(t, name, rt, fill, uninit_type=None):
        for m in t.GetMethods(ALL):
            if str(m.Name) == name and m.DeclaringType == t:
                pre = _emit_skip_prefix(rt, fill, uninit_type)
                hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
                _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))

    GEngine = godot_asm.GetType("Godot.Engine")
    STree = godot_asm.GetType("Godot.SceneTree")
    GWindow = godot_asm.GetType("Godot.Window")
    GNode = godot_asm.GetType("Godot.Node")
    _patch_one(GEngine, "GetMainLoop", godot_asm.GetType("Godot.MainLoop"), "uninit", STree)
    _patch_one(STree, "get_Root", GWindow, "uninit")
    _patch_one(GNode, "GetProcessDeltaTime", clr.GetClrType(System.Double), "big_r8")


def install_loc_shim():
    """LocString text lookups need loc tables (not loaded headless) -> placeholder."""
    LS = None
    for t in asm.GetTypes():
        if str(t.Name) == "LocString":
            LS = t
    for m in LS.GetMethods(ALL):
        if m.DeclaringType == LS and str(m.ReturnType.Name) == "String" \
                and not m.IsStatic and str(m.Name) in ("GetFormattedText", "get_Text", "ToString"):
            pre = _emit_skip_prefix(clr.GetClrType(String), "empty_string")
            hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
            _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))


def install_log_tap():
    """Route the game's ConsoleLogPrinter.Print to stdout."""
    CLP = asm.GetType("MegaCrit.Sts2.Core.Logging.ConsoleLogPrinter")
    if CLP is None:
        for t in asm.GetTypes():
            if str(t.Name) == "ConsoleLogPrinter":
                CLP = t
    m = [m for m in CLP.GetMethods(ALL) if str(m.Name) == "Print"][0]
    pre = _emit_console_print_prefix()
    hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([pre]))
    _patch.Invoke(_h, Array[Object]([m, hm, None, None, None]))


_TRANSPILE_KEEPALIVE = []


def transpile(methods, rewrite):
    """Harmony-transpile each method with `rewrite(instructions) -> instructions`."""
    from System.Reflection import FieldAttributes, TypeAttributes
    from System import Type, Func
    from System.Collections.Generic import IEnumerable
    global _shim_n
    CI = harmony_asm.GetType("HarmonyLib.CodeInstruction")
    seq = System.Type.GetType("System.Collections.Generic.IEnumerable`1").MakeGenericType(
        Array[Type]([CI]))
    fn_t = System.Type.GetType("System.Func`2").MakeGenericType(Array[Type]([seq, seq]))
    _shim_n += 1
    tb = _mod.DefineType(f"Transpiler{_shim_n}", TypeAttributes.Public)
    fld = tb.DefineField("fn", fn_t, FieldAttributes.Public | FieldAttributes.Static)
    mb = tb.DefineMethod("Transpiler", MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard, seq, Array[Type]([seq]))
    mb.DefineParameter(1, PARAM_NONE, "instructions")
    il = mb.GetILGenerator()
    il.Emit(OpCodes.Ldsfld, fld)
    il.Emit(OpCodes.Ldarg_0)
    il.EmitCall(OpCodes.Callvirt, fn_t.GetMethod("Invoke"), None)
    il.Emit(OpCodes.Ret)
    holder = tb.CreateType()
    delegate = Func[IEnumerable[CI], IEnumerable[CI]](rewrite)
    _TRANSPILE_KEEPALIVE.append(delegate)
    holder.GetField("fn").SetValue(None, delegate)
    hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([holder.GetMethod("Transpiler")]))
    for m in methods:
        _patch.Invoke(_h, Array[Object]([m, None, None, hm, None]))


# ------------------------------------------------------- cancelled actions
# A played game cancels a GameAction now and then: a potion use whose target
# is not valid for the potion, or a use on an empty slot. Headless, the first
# cancel segfaulted the CLR (#4510). The three patches below are the ones
# `run_env.boot()` always installed; `install_headless_cancel` puts them in
# any harness process. The IL they replace is the same on v0.111.0, v0.113.1
# and v0.114.0 (re-read from sim/dll-archive with dump_il.py): each RVA is
# cited per build, and each patch refuses by name if its target moved.
_CANCEL_KEEP = []
_CANCEL_INSTALLED = False


def _potion_cancel_as_in_test_mode():
    """`UsePotionAction::CancelAction` (v0.111.0 RVA 0x10e0bc, v0.113.1
    0x123538, v0.114.0 0x124094) and `DiscardPotionGameAction::CancelAction`
    (0x10bb84, 0x121000, 0x121af0) look the potion up, skip the potion bar's
    view call when TestMode is on (IL_001e-0051), and call
    `PotionModel::AfterUsageCanceled` (IL_005a), which only clears `IsQueued`
    (v0.114.0 RVA 0x89de3). Under test mode that is all they do, but
    JIT-compiling them pulls in the view types they name and segfaulted
    headless. Replace each with exactly that body."""
    from System.Reflection import MethodAttributes as MA
    from System import Type, Boolean
    global _shim_n
    player_t = T("Player")
    get_potion = method(player_t, "GetPotionAtSlotIndex")
    after = method(T("PotionModel"), "AfterUsageCanceled")
    for owner, player_src, slot_src in (
            ("UsePotionAction", "get_Player", "get_PotionIndex"),
            ("DiscardPotionGameAction", "_player", "_potionSlotIndex")):
        t = T(owner)
        if player_src.startswith("get_"):
            params = [t]
            names = ["__instance"]
        else:
            fields = [t.GetField(n, ALL) for n in (player_src, slot_src)]
            if None in fields:
                raise RuntimeError(f"install_headless_cancel: {owner} has no "
                                   f"{player_src}/{slot_src} on this build")
            params = [f.FieldType for f in fields]
            names = ["___" + player_src, "___" + slot_src]
        _shim_n += 1
        tb = _mod.DefineType(f"PotionCancel{_shim_n}")
        mb = tb.DefineMethod("Prefix", MA.Public | MA.Static, CallingConventions.Standard,
                             clr.GetClrType(Boolean), Array[Type](params))
        for i, n in enumerate(names, 1):
            mb.DefineParameter(i, PARAM_NONE, n)
        il = mb.GetILGenerator()
        done = il.DefineLabel()
        if player_src.startswith("get_"):
            il.Emit(OpCodes.Ldarg_0)
            il.EmitCall(OpCodes.Call, method(t, player_src), None)
            il.Emit(OpCodes.Ldarg_0)
            il.EmitCall(OpCodes.Call, method(t, slot_src), None)
        else:
            il.Emit(OpCodes.Ldarg_0)
            il.Emit(OpCodes.Ldarg_1)
        il.EmitCall(OpCodes.Callvirt, get_potion, None)
        il.Emit(OpCodes.Dup)
        il.Emit(OpCodes.Brfalse_S, done)
        il.EmitCall(OpCodes.Call, after, None)
        il.Emit(OpCodes.Ldc_I4_0)
        il.Emit(OpCodes.Ret)
        il.MarkLabel(done)
        il.Emit(OpCodes.Pop)
        il.Emit(OpCodes.Ldc_I4_0)
        il.Emit(OpCodes.Ret)
        hm = Activator.CreateInstance(HarmonyMethod,
                                      Array[Object]([tb.CreateType().GetMethod("Prefix")]))
        _patch.Invoke(_h, Array[Object]([method(t, "CancelAction"), hm, None, None, None]))


def _cancel_without_godot():
    """`GameAction::Cancel` (v0.111.0 RVA 0x10c528, v0.113.1 0x1219a4,
    v0.114.0 0x122494) sets `State` to Canceled (IL_000d-000e), raises
    `BeforeCancelled` (IL_0014-0020), calls the virtual `CancelAction`
    (IL_0026), and defers `_completionSource.TrySetCanceled()` to the next
    frame through `Godot.Callable::CallDeferred` (IL_002c-0044). That is a
    native Godot call: with no engine, it is the segfault (exit -11) of
    #4510. Replace it with the same steps, deferring through the game
    thread's `SynchronizationContext` (the `one_thread.PumpContext` that
    `run_env.boot()` and the native probes install), which runs the posted
    call on the next pump."""
    from System.Reflection import MethodAttributes as MA, FieldAttributes, TypeAttributes
    from System import Type, Boolean, Func
    from System.Threading import SendOrPostCallback, SynchronizationContext
    global _shim_n
    ga_t = T("GameAction")
    canceled = System.Enum.Parse(T("GameActionState"), "Canceled")
    set_state = method(ga_t, "set_State")
    cancel_action = method(ga_t, "CancelAction")
    before = ga_t.GetField("BeforeCancelled", ALL)
    tcs_f = ga_t.GetField("_completionSource", ALL)
    if before is None or tcs_f is None:
        raise RuntimeError("install_headless_cancel: GameAction has no BeforeCancelled/"
                           "_completionSource on this build")

    def cancel(action):
        set_state.Invoke(action, Array[Object]([canceled]))
        handler = before.GetValue(action)
        if handler is not None:
            handler.DynamicInvoke(Array[Object]([action]))
        cancel_action.Invoke(action, None)        # virtual: the override runs
        tcs = tcs_f.GetValue(action)
        cb = SendOrPostCallback(lambda _state: tcs.TrySetCanceled())
        _CANCEL_KEEP.append(cb)
        ctx = SynchronizationContext.Current
        if ctx is None:
            raise RuntimeError("GameAction.Cancel headless needs the game thread's "
                               "SynchronizationContext (one_thread.PumpContext)")
        ctx.Post(cb, None)
        return False

    fn = Func[Object, Boolean](cancel)
    _CANCEL_KEEP.append(fn)
    fn_t = clr.GetClrType(Func[Object, Boolean])
    _shim_n += 1
    tb = _mod.DefineType(f"CancelShim{_shim_n}", TypeAttributes.Public)
    fld = tb.DefineField("fn", fn_t, FieldAttributes.Public | FieldAttributes.Static)
    mb = tb.DefineMethod("Prefix", MA.Public | MA.Static, CallingConventions.Standard,
                         clr.GetClrType(Boolean), Array[Type]([ga_t]))
    mb.DefineParameter(1, PARAM_NONE, "__instance")
    il = mb.GetILGenerator()
    il.Emit(OpCodes.Ldsfld, fld)
    il.Emit(OpCodes.Ldarg_0)
    il.EmitCall(OpCodes.Callvirt, fn_t.GetMethod("Invoke"), None)
    il.Emit(OpCodes.Ret)
    shim = tb.CreateType()
    shim.GetField("fn").SetValue(None, fn)
    hm = Activator.CreateInstance(HarmonyMethod, Array[Object]([shim.GetMethod("Prefix")]))
    _patch.Invoke(_h, Array[Object]([method(ga_t, "Cancel"), hm, None, None, None]))


def _log_a_cancelled_finish():
    """`GameAction/<Execute>d__45::MoveNext` (v0.111.0 RVA 0x3d4c28, v0.113.1
    0x42a670, v0.114.0 0x42e558), once an action's task completes: set
    Finished (IL_0224-0226), raise `JustBeforeFinished` (the post-action
    checksum) and `AfterFinished`, and if the action was not Executing
    (a cancelled one is Canceled) build an InvalidOperationException, which
    it throws under `NonInteractiveMode.IsActive` (IL_02bc-02c5) and only
    logs otherwise (`Log::Error` IL_02c9). Thrown headless, it ends the
    executor loop. Take the played path: the one `NonInteractiveMode.IsActive`
    read in the method reads false. Refuses if there is not exactly one."""
    from System.Collections.Generic import List
    CI = harmony_asm.GetType("HarmonyLib.CodeInstruction")
    seen = []

    def rewrite(instructions):
        out = List[CI]()
        for x in instructions:
            if str(x.opcode) == "call" and x.operand is not None \
                    and str(x.operand.DeclaringType.Name) == "NonInteractiveMode" \
                    and str(x.operand.Name) == "get_IsActive":
                x.opcode = OpCodes.Ldc_I4_0
                x.operand = None
                seen.append(x)
            out.Add(x)
        return out

    nested = T("GameAction").GetNestedType("<Execute>d__45", ALL)
    if nested is None:
        raise RuntimeError("install_headless_cancel: no GameAction/<Execute>d__45 on this build")
    transpile([nested.GetMethod("MoveNext", ALL)], rewrite)
    if len(seen) != 1:
        raise RuntimeError(f"install_headless_cancel: <Execute>d__45 reads "
                           f"NonInteractiveMode.IsActive {len(seen)} times, not once")


def install_headless_cancel():
    """Let a GameAction cancel headless as it does in a played game (#4510).

    Without it the first cancel segfaults the process: `GameAction::Cancel`
    defers through Godot (see `_cancel_without_godot`). The native probes
    reach it whenever a `use` step's potion cancels: `UsePotionAction/
    <ExecuteAction>d__25::MoveNext` (v0.114.0 RVA 0x42f2bc; v0.113.1
    0x42b3d4, v0.111.0 0x3d58ec, same offsets) cancels on an empty slot
    (IL_00a7-00ad) and when `PotionModel::IsValidTarget(target)` is false
    (IL_01e9-01f1), as it is for any creature given to a potion that is not
    single-target (v0.114.0 `PotionModel::IsValidTarget` RVA 0x89cd8 falls
    to `ldc.i4.0` at IL_00b5; Shackling Potion's `TargetType` is 3,
    AllEnemies, `ShacklingPotion::get_TargetType` RVA 0xb8b1d). Every patch
    here only runs on a cancel, so a process that never cancels behaves as
    before. Installs once; needs the game thread's SynchronizationContext
    (`one_thread.PumpContext`) by the time anything cancels."""
    global _CANCEL_INSTALLED
    if _CANCEL_INSTALLED:
        return
    _potion_cancel_as_in_test_mode()
    _cancel_without_godot()
    _log_a_cancelled_finish()
    _CANCEL_INSTALLED = True


# ---------------------------------------------------------------- bootstrap
def boot():
    TestMode = T("MegaCrit.Sts2.Core.TestSupport.TestMode")
    call_static(TestMode, "TurnOnInternal")
    install_shim()
    install_loc_shim()
    install_game_shims()
    install_log_tap()
    SaveManager = T("MegaCrit.Sts2.Core.Saves.SaveManager")
    MockIo = T("MegaCrit.Sts2.Core.Saves.Test.MockGodotFileIo")
    save_dir = SPIKE / "mock_saves"
    save_dir.mkdir(exist_ok=True)
    mock_io = Activator.CreateInstance(MockIo, Array[Object]([str(save_dir)]))
    ctor2 = [c for c in SaveManager.GetConstructors(ALL)
             if c.GetParameters().Length == 2][0]
    sm = ctor2.Invoke(Array[Object]([mock_io, True]))
    call_static(SaveManager, "MockInstanceForTesting", sm)
    # SaveManager.Instance.PrefsSave is null until prefs are loaded; card
    # bodies read it MID-PLAY (e.g. Whirlwind's PrefsSave.FastMode VFX-delay
    # branch, IL_003f-0044) and NRE headlessly -- the async pipeline then
    # LOGS the exception and reports the play Finished with zero effect
    # (#339). MegaCrit's own test seam installs a default in-memory
    # PrefsSave with no file IO (InitPrefsDataForTest, 0x3f592).
    call(sm, "InitPrefsDataForTest")
    return sm


if __name__ == "__main__":
    sm = boot()
    print("boot OK; SaveManager.Instance =",
          call_static(T("MegaCrit.Sts2.Core.Saves.SaveManager"), "get_Instance"))
