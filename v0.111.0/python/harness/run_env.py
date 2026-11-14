"""Play a whole STS2 run through the game's own code, one decision at a time.

`RunEnv` starts a run the way the game does (`NGame.StartNewSingleplayerRun`
-> `NGame.StartRun`, v0.111.0 `<StartNewSingleplayerRun>d__145::MoveNext`
RVA 0x40a390 and `<StartRun>d__148::MoveNext`), skipping only `NRun.Create`
(the scene), and then asks a policy for every decision:

    env = RunEnv("Ironclad", ascension=10, seed="SPIKE00001")
    result = env.play(RandomPolicy(seed=1))
    env.trace          # every decision: kind, options, choice

A policy is any callable `decide(decision) -> choice`. A decision is plain
data (JSON-able):

    {"kind": ..., "state": {run summary}, "options": [...], ...}

| kind          | options                       | choice                      |
|---------------|-------------------------------|-----------------------------|
| map           | next map points               | index                       |
| event         | event options (`locked` set)  | index of an unlocked option |
| combat        | legal card plays + targets    | index, or None to end turn  |
| card_reward   | offered cards                 | index, or None to skip      |
| select_cards  | cards; `min`, `max`           | list of indices             |
| rewards       | the reward set                | list of indices to take     |
| rest          | rest site options             | index of an enabled option  |
| treasure      | relics in the chest           | index, or None to skip      |
| crystal_sphere| hidden cells x {Small, Big}   | index                       |
| shop          | affordable stocked entries    | index, or None to leave     |
|               | (`stock`: everything stocked) |                             |

Choices go in through the same seams the game's view uses: PlayCardAction on
the real input queue, EventSynchronizer / RestSiteSynchronizer /
TreasureRoomRelicSynchronizer, MerchantEntry.OnTryPurchaseWrapper, a Python
ICardSelector pushed on CardSelectCmd, and RewardsSet.testSelector. Any
exception the game logs and swallows fails the run (`GameException`).

`TracePolicy(trace)` replays a recorded trace and checks every decision's
options against it, so a second process reproducing a run is a determinism
check (`--replay-trace`).

Local-only, like every harness probe (needs the game install + harness
venv/dotnet). One run per process: `RunManager` is a singleton.

    venv/bin/python run_env.py --seed SPIKE00001 [--character Silent] [--heal]
                               [--trace-out t.json] [--replay-trace t.json]

--heal tops HP up each turn so a random policy reaches later floors. It is
coverage only and says nothing about winning.

Headless fidelity work lives in `boot()`: view calls shimmed out, the
Crystal Sphere minigame driven without its screen, NGame shelled only inside
the event bodies that dereference it unguarded, and gameplay methods that
branch on TestMode run with it off.
"""
import argparse
import json
import sys
import time
from pathlib import Path

HARNESS = Path(__file__).resolve().parent
sys.path.insert(0, str(HARNESS))

import experiment as E  # noqa: E402  (boots CoreCLR via host)
from experiment import find, generic_list, _method  # noqa: E402
import host  # noqa: E402
from host import ALL, call, call_static, prop  # noqa: E402
from probe_neow import FULL_EPOCHS  # noqa: E402

import System  # noqa: E402
from System import Array, Enum, Int32, Object, String, UInt32, UInt64  # noqa: E402

asm = host.asm
ModelDb = asm.GetType("MegaCrit.Sts2.Core.Models.ModelDb")


def _patch_return_true(t, name):
    """Harmony prefix `static bool Prefix(ref bool __result) { __result = true; return false; }`."""
    from System.Reflection.Emit import OpCodes
    from System.Reflection import MethodAttributes, CallingConventions
    from System import Boolean, Type
    import clr
    for m in t.GetMethods(ALL):
        if str(m.Name) != name or m.DeclaringType != t:
            continue
        host._shim_n += 1
        tb = host._mod.DefineType(f"ShimTrue{host._shim_n}")
        mb = tb.DefineMethod("Prefix", MethodAttributes.Public | MethodAttributes.Static,
                             CallingConventions.Standard, clr.GetClrType(Boolean),
                             Array[Type]([clr.GetClrType(Boolean).MakeByRefType()]))
        mb.DefineParameter(1, host.PARAM_NONE, "__result")
        il = mb.GetILGenerator()
        il.Emit(OpCodes.Ldarg_0)
        il.Emit(OpCodes.Ldc_I4_1)
        il.Emit(OpCodes.Stind_I1)
        il.Emit(OpCodes.Ldc_I4_0)
        il.Emit(OpCodes.Ret)
        pre = tb.CreateType().GetMethod("Prefix")
        hm = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([pre]))
        host._patch.Invoke(host._h, Array[Object]([m, hm, None, None, None]))


def _real_play_during(type_name, method_name):
    """Run one synchronous method with TestMode off, as in real play.

    The harness runs the game in MegaCrit's test mode (`TestMode.IsOn`), and a
    few gameplay methods branch on it. A prefix sets `TestMode.IsOn = false`
    for the call and a postfix (also run as a finalizer) sets it back. Only for
    methods whose body has no await: the flag must not leak to other code."""
    from System.Reflection import MethodAttributes, CallingConventions
    from System.Reflection.Emit import OpCodes
    from System import Type, Boolean, Void
    import clr
    set_on = _method(find("TestMode"), "set_IsOn")
    target = _method(find(type_name), method_name)

    def emit(name, value, returns_bool):
        host._shim_n += 1
        tb = host._mod.DefineType(f"RealPlay{host._shim_n}")
        mb = tb.DefineMethod(name, MethodAttributes.Public | MethodAttributes.Static,
                             CallingConventions.Standard,
                             clr.GetClrType(Boolean) if returns_bool else clr.GetClrType(Void),
                             Array[Type]([]))
        il = mb.GetILGenerator()
        il.Emit(OpCodes.Ldc_I4_1 if value else OpCodes.Ldc_I4_0)
        il.EmitCall(OpCodes.Call, set_on, None)
        if returns_bool:
            il.Emit(OpCodes.Ldc_I4_1)          # run the original
        il.Emit(OpCodes.Ret)
        return tb.CreateType().GetMethod(name)

    pre = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([emit("Prefix", False, True)]))
    post = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([emit("Postfix", True, False)]))
    host._patch.Invoke(host._h, Array[Object]([target, pre, post, None, None]))


def _scoped_ngame_shell(owner_types, effect_methods):
    """`NGame.Instance` is null headless, and most callers null-check it. A few
    event bodies do not (census 2026-10-29: ScreenShakeTrauma in Amalgamator
    and PunchOff, ScreenRumble in DenseVegetation). A global shell broke the
    callers that do check (they ran view code), so: while a MoveNext of one of
    these events' async bodies runs, NGame's instance field holds an inert
    shell whose effect methods are no-ops; elsewhere it stays null.

    The field itself is set (not the getter patched): `get_Instance` is a bare
    `ldsfld; ret` the JIT inlines, which a getter patch does not reach."""
    from System.Reflection import (FieldAttributes, MethodAttributes,
                                   CallingConventions, TypeAttributes, FieldInfo)
    from System.Reflection.Emit import OpCodes
    from System.Runtime.CompilerServices import RuntimeHelpers
    from System import Type, Boolean, Void, Int32 as I32
    import clr
    ngame = find("NGame")
    obj_t = clr.GetClrType(Object)
    set_value = clr.GetClrType(FieldInfo).GetMethod(
        "SetValue", Array[Type]([obj_t, obj_t]))
    host._shim_n += 1
    tb = host._mod.DefineType(f"NGameScope{host._shim_n}", TypeAttributes.Public)
    depth = tb.DefineField("depth", clr.GetClrType(I32), FieldAttributes.Public | FieldAttributes.Static)
    shell = tb.DefineField("shell", obj_t, FieldAttributes.Public | FieldAttributes.Static)
    fld = tb.DefineField("fld", clr.GetClrType(FieldInfo), FieldAttributes.Public | FieldAttributes.Static)

    def emit(name, entering):
        mb = tb.DefineMethod(name, MethodAttributes.Public | MethodAttributes.Static,
                             CallingConventions.Standard,
                             clr.GetClrType(Boolean) if entering else clr.GetClrType(Void),
                             Array[Type]([]))
        il = mb.GetILGenerator()
        done = il.DefineLabel()
        if entering:      # if (depth++ == 0) fld.SetValue(null, shell)
            il.Emit(OpCodes.Ldsfld, depth); il.Emit(OpCodes.Ldc_I4_1); il.Emit(OpCodes.Add)
            il.Emit(OpCodes.Dup); il.Emit(OpCodes.Stsfld, depth)
            il.Emit(OpCodes.Ldc_I4_1); il.Emit(OpCodes.Bne_Un_S, done)
            il.Emit(OpCodes.Ldsfld, fld); il.Emit(OpCodes.Ldnull); il.Emit(OpCodes.Ldsfld, shell)
            il.EmitCall(OpCodes.Callvirt, set_value, None)
            il.MarkLabel(done)
            il.Emit(OpCodes.Ldc_I4_1)
        else:             # if (--depth == 0) fld.SetValue(null, null)
            il.Emit(OpCodes.Ldsfld, depth); il.Emit(OpCodes.Ldc_I4_1); il.Emit(OpCodes.Sub)
            il.Emit(OpCodes.Dup); il.Emit(OpCodes.Stsfld, depth)
            il.Emit(OpCodes.Brtrue_S, done)
            il.Emit(OpCodes.Ldsfld, fld); il.Emit(OpCodes.Ldnull); il.Emit(OpCodes.Ldnull)
            il.EmitCall(OpCodes.Callvirt, set_value, None)
            il.MarkLabel(done)
        il.Emit(OpCodes.Ret)

    emit("Enter", True)
    emit("Leave", False)
    scope = tb.CreateType()
    shell_obj = RuntimeHelpers.GetUninitializedObject(ngame)
    # The shell's own members are tiny forwarders the JIT inlines past any
    # patch: ScreenRumble is `ldfld _screenShake; callvirt NScreenShake::Rumble`
    # (RVA 0x144e9c), and NDebugAudioManager.Instance is NGame.Instance?
    # .DebugAudio (RVA 0x13d98f). So the shell's screen-shake and audio
    # fields hold shells too, whose methods are no-ops.
    t = ngame
    while t is not None:
        for f in t.GetFields(ALL):
            if not f.IsStatic and str(f.FieldType.Name) in (
                    "NDebugAudioManager", "NAudioManager", "NScreenShake"):
                f.SetValue(shell_obj, RuntimeHelpers.GetUninitializedObject(f.FieldType))
        t = t.BaseType
    for name in ("AddTrauma", "Rumble", "Shake", "StopRumble", "SetMultiplier",
                 "ClearTarget", "SetTarget"):
        host._patch_skip_named("NScreenShake", name)
    scope.GetField("shell").SetValue(None, shell_obj)
    scope.GetField("fld").SetValue(None, ngame.GetField("<Instance>k__BackingField", ALL))

    def hm(name):
        return System.Activator.CreateInstance(host.HarmonyMethod,
                                               Array[Object]([scope.GetMethod(name)]))
    for owner in owner_types:
        for nested in find(owner).GetNestedTypes(ALL):
            mn = nested.GetMethod("MoveNext", ALL)
            if mn is not None:
                host._patch.Invoke(host._h, Array[Object]([mn, hm("Enter"), None, None,
                                                           hm("Leave")]))
    for name in effect_methods:
        host._patch_skip_named("NGame", name)


_TRANSPILE_KEEPALIVE = []


def _is_view_type(t):
    return t is not None and ".Nodes" in str(t.Namespace or "")


_STACK = {"Pop0": 0, "Pop1": 1, "Popi": 1, "Popref": 1, "Pop1_pop1": 2, "Popi_pop1": 2,
          "Popi_popi": 2, "Popi_popi8": 2, "Popi_popr4": 2, "Popi_popr8": 2,
          "Popref_pop1": 2, "Popref_popi": 2, "Push0": 0, "Push1": 1, "Pushi": 1,
          "Pushi8": 1, "Pushr4": 1, "Pushr8": 1, "Pushref": 1, "Push1_push1": 2}


def _harmless_call(m):
    """Calls an argument to a view statement may make and still be dropped:
    view and Godot code, the asset cache, and property getters."""
    t = m.DeclaringType
    ns = str(t.Namespace or "") if t is not None else ""
    return (_is_view_type(t) or ns.startswith("Godot") or ns.endswith(".Assets")
            or str(m.Name).startswith("get_"))


def _drop_view_statements(instructions):
    """Turn whole statements that only feed a view method into nops.

    A statement starts at a view singleton's get_Instance and ends where the
    evaluation stack is empty again, at a void method declared on a view type.
    In between only loads, view/Godot/asset calls and property getters are
    allowed; a branch, a store or any other call leaves the statement alone.
    Labels and exception blocks stay on their instructions, so branch targets
    are unchanged; nothing that returns a value model code keeps is touched."""
    from System.Collections.Generic import List
    from System.Reflection.Emit import OpCodes
    CI = host.harmony_asm.GetType("HarmonyLib.CodeInstruction")
    ins = list(instructions)
    i = 0
    while i < len(ins):
        m = ins[i].operand
        if str(ins[i].opcode.Name) == "call" and m is not None \
                and str(getattr(m, "Name", "")) == "get_Instance" and _is_view_type(m.DeclaringType):
            depth, j, end = 1, i + 1, None
            while j < len(ins) and end is None:
                op = ins[j].opcode
                name = str(op.Name)
                mj = ins[j].operand
                if name in ("call", "callvirt", "newobj"):
                    if mj is None or (name != "newobj" and not _harmless_call(mj)) \
                            or (name == "newobj" and not _is_view_type(mj.DeclaringType)
                                and not str(mj.DeclaringType.Namespace or "").startswith("Godot")):
                        break
                    params = mj.GetParameters().Length
                    if name == "newobj":
                        depth += 1 - params
                    else:
                        depth -= params + (0 if mj.IsStatic else 1)
                        returns = str(mj.ReturnType.Name) != "Void"
                        depth += 1 if returns else 0
                        if depth == 0 and not returns and _is_view_type(mj.DeclaringType):
                            end = j
                            break
                elif name.startswith(("ld", "conv", "box", "isinst", "castclass", "dup")) \
                        and not name.startswith(("ldelema", "ldflda", "ldsflda")):
                    depth += _STACK.get(str(op.StackBehaviourPush), 0) \
                        - _STACK.get(str(op.StackBehaviourPop), 0)
                else:
                    break   # a branch, a store, arithmetic on model state: not ours
                if depth <= 0:
                    break
                j += 1
            if end is not None:
                for k in range(i, end + 1):
                    ins[k].opcode = OpCodes.Nop
                    ins[k].operand = None
                i = end + 1
                continue
        i += 1
    out = List[CI]()
    for x in ins:
        out.Add(x)
    return out


def _transpile(methods, rewrite):
    """Harmony-transpile each method with `rewrite(instructions) -> instructions`."""
    from System.Reflection import MethodAttributes, CallingConventions, FieldAttributes, TypeAttributes
    from System.Reflection.Emit import OpCodes
    from System import Type, Func
    from System.Collections.Generic import IEnumerable
    CI = host.harmony_asm.GetType("HarmonyLib.CodeInstruction")
    seq = System.Type.GetType("System.Collections.Generic.IEnumerable`1").MakeGenericType(
        Array[Type]([CI]))
    fn_t = System.Type.GetType("System.Func`2").MakeGenericType(Array[Type]([seq, seq]))
    host._shim_n += 1
    tb = host._mod.DefineType(f"Transpiler{host._shim_n}", TypeAttributes.Public)
    fld = tb.DefineField("fn", fn_t, FieldAttributes.Public | FieldAttributes.Static)
    mb = tb.DefineMethod("Transpiler", MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard, seq, Array[Type]([seq]))
    mb.DefineParameter(1, host.PARAM_NONE, "instructions")
    il = mb.GetILGenerator()
    il.Emit(OpCodes.Ldsfld, fld)
    il.Emit(OpCodes.Ldarg_0)
    il.EmitCall(OpCodes.Callvirt, fn_t.GetMethod("Invoke"), None)
    il.Emit(OpCodes.Ret)
    holder = tb.CreateType()
    delegate = Func[IEnumerable[CI], IEnumerable[CI]](rewrite)
    _TRANSPILE_KEEPALIVE.append(delegate)
    holder.GetField("fn").SetValue(None, delegate)
    hm = System.Activator.CreateInstance(host.HarmonyMethod,
                                         Array[Object]([holder.GetMethod("Transpiler")]))
    for m in methods:
        host._patch.Invoke(host._h, Array[Object]([m, None, None, hm, None]))


def _transpile_view_statements(type_name):
    """Apply `_drop_view_statements` to every method of a type and its async bodies."""
    owner = find(type_name)
    targets = [m for m in owner.GetMethods(ALL) if m.DeclaringType == owner
               and not m.IsAbstract and m.GetMethodBody() is not None]
    for nested in owner.GetNestedTypes(ALL):
        mn = nested.GetMethod("MoveNext", ALL)
        if mn is not None:
            targets.append(mn)
    _transpile(targets, _drop_view_statements)


def _log_a_cancelled_finish():
    """GameAction/<Execute>d__45::MoveNext (RVA 0x3d4c28), once an action's
    task completes: set Finished, raise JustBeforeFinished (the post-action
    checksum) and AfterFinished, and if the action had been Canceled meanwhile,
    build an InvalidOperationException, which it throws under
    NonInteractiveMode and only logs otherwise (IL_025b-02c9). A played game
    gets there whenever a potion use is cancelled (UsePotionAction on an empty
    slot cancels itself, then returns), so it logs and the executor goes on;
    thrown headless, it ends the executor loop instead. Take the played path:
    the one NonInteractiveMode.IsActive read in the method reads false."""
    from System.Reflection.Emit import OpCodes
    from System.Collections.Generic import List
    CI = host.harmony_asm.GetType("HarmonyLib.CodeInstruction")

    def rewrite(instructions):
        out = List[CI]()
        for x in instructions:
            if str(x.opcode) == "call" and x.operand is not None \
                    and str(x.operand.DeclaringType.Name) == "NonInteractiveMode" \
                    and str(x.operand.Name) == "get_IsActive":
                x.opcode = OpCodes.Ldc_I4_0
                x.operand = None
            out.Add(x)
        return out

    nested = find("GameAction").GetNestedType("<Execute>d__45", ALL)
    _transpile([nested.GetMethod("MoveNext", ALL)], rewrite)


def _potion_cancel_as_in_test_mode():
    """UsePotionAction / DiscardPotionGameAction.CancelAction (RVAs 0x10e0bc,
    0x10bb84) look the potion up, skip the potion bar's view call when
    TestMode is on (IL_001e-0051), and call AfterUsageCanceled. Under test mode
    that is all they do, but JIT-compiling them pulls in the view types they
    name and segfaulted headless (a played game cancels a potion use on an
    empty slot: a recorded .mcr does). Replace each with exactly that body."""
    from System.Reflection import MethodAttributes, CallingConventions
    from System.Reflection.Emit import OpCodes
    from System import Type, Boolean
    import clr
    player_t = find("Player")
    get_potion = _method(player_t, "GetPotionAtSlotIndex")
    after = _method(find("PotionModel"), "AfterUsageCanceled")
    slot_t = get_potion.GetParameters()[0].ParameterType
    for owner, player_src, slot_src in (
            ("UsePotionAction", "get_Player", "get_PotionIndex"),
            ("DiscardPotionGameAction", "_player", "_potionSlotIndex")):
        t = find(owner)
        if player_src.startswith("get_"):
            params = [t]
            names = ["__instance"]
        else:
            params = [t.GetField(player_src, ALL).FieldType, t.GetField(slot_src, ALL).FieldType]
            names = ["___" + player_src, "___" + slot_src]
        host._shim_n += 1
        tb = host._mod.DefineType(f"PotionCancel{host._shim_n}")
        mb = tb.DefineMethod("Prefix", MethodAttributes.Public | MethodAttributes.Static,
                             CallingConventions.Standard, clr.GetClrType(Boolean),
                             Array[Type](params))
        for i, n in enumerate(names, 1):
            mb.DefineParameter(i, host.PARAM_NONE, n)
        il = mb.GetILGenerator()
        done = il.DefineLabel()
        if player_src.startswith("get_"):
            il.Emit(OpCodes.Ldarg_0); il.EmitCall(OpCodes.Call, _method(t, player_src), None)
            il.Emit(OpCodes.Ldarg_0); il.EmitCall(OpCodes.Call, _method(t, slot_src), None)
        else:
            il.Emit(OpCodes.Ldarg_0); il.Emit(OpCodes.Ldarg_1)
        il.EmitCall(OpCodes.Callvirt, get_potion, None)
        il.Emit(OpCodes.Dup)
        il.Emit(OpCodes.Brfalse_S, done)
        il.EmitCall(OpCodes.Call, after, None)
        il.Emit(OpCodes.Ldc_I4_0); il.Emit(OpCodes.Ret)
        il.MarkLabel(done)
        il.Emit(OpCodes.Pop)
        il.Emit(OpCodes.Ldc_I4_0); il.Emit(OpCodes.Ret)
        hm = System.Activator.CreateInstance(host.HarmonyMethod,
                                             Array[Object]([tb.CreateType().GetMethod("Prefix")]))
        host._patch.Invoke(host._h, Array[Object]([_method(t, "CancelAction"), hm, None, None, None]))


_KEEP = []


def _cancel_without_godot():
    """GameAction.Cancel (RVA 0x10c528) sets Canceled, raises BeforeCancelled,
    calls CancelAction, and defers `_completionSource.TrySetCanceled()` to the
    next frame through Godot.Callable.CallDeferred (IL_002b-0044): a native
    call, a segfault headless the first time anything cancels (a played game
    cancels a potion use on an empty slot). Replace it with the same steps,
    deferring through the game thread's SynchronizationContext (the pump
    context `boot` installs), which runs the posted call on the next pump."""
    from System.Reflection import MethodAttributes, CallingConventions, FieldAttributes, TypeAttributes
    from System.Reflection.Emit import OpCodes
    from System import Type, Boolean, Func
    from System.Threading import SendOrPostCallback, SynchronizationContext
    import clr
    ga_t = find("GameAction")
    state_t = find("GameActionState")
    canceled = System.Enum.Parse(state_t, "Canceled")
    set_state = _method(ga_t, "set_State")
    cancel_action = _method(ga_t, "CancelAction")
    before = ga_t.GetField("BeforeCancelled", ALL)
    tcs_f = ga_t.GetField("_completionSource", ALL)

    def cancel(action):
        set_state.Invoke(action, Array[Object]([canceled]))
        handler = before.GetValue(action)
        if handler is not None:
            handler.DynamicInvoke(Array[Object]([action]))
        cancel_action.Invoke(action, None)        # virtual: the override runs
        tcs = tcs_f.GetValue(action)
        cb = SendOrPostCallback(lambda _state: tcs.TrySetCanceled())
        _KEEP.append(cb)
        SynchronizationContext.Current.Post(cb, None)
        return False

    fn = Func[Object, Boolean](cancel)
    _KEEP.append(fn)
    fn_t = clr.GetClrType(Func[Object, Boolean])
    host._shim_n += 1
    tb = host._mod.DefineType(f"CancelShim{host._shim_n}", TypeAttributes.Public)
    fld = tb.DefineField("fn", fn_t, FieldAttributes.Public | FieldAttributes.Static)
    mb = tb.DefineMethod("Prefix", MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard, clr.GetClrType(Boolean), Array[Type]([ga_t]))
    mb.DefineParameter(1, host.PARAM_NONE, "__instance")
    il = mb.GetILGenerator()
    il.Emit(OpCodes.Ldsfld, fld)
    il.Emit(OpCodes.Ldarg_0)
    il.EmitCall(OpCodes.Callvirt, fn_t.GetMethod("Invoke"), None)
    il.Emit(OpCodes.Ret)
    shim = tb.CreateType()
    shim.GetField("fn").SetValue(None, fn)
    hm = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([shim.GetMethod("Prefix")]))
    host._patch.Invoke(host._h, Array[Object]([_method(ga_t, "Cancel"), hm, None, None, None]))


_SPHERE_HOLDER = None


def _capture_crystal_sphere():
    """NCrystalSphereScreen.ShowScreen(grid) is how the Crystal Sphere event's
    minigame reaches the player (<PlayMinigame>d__46 RVA 0x3d7a48 IL_0037),
    which then awaits `_completionSource` until the screen's clicks spend every
    divination (<CellClicked>d__52 IL_0190-019d). Skip the screen and keep the
    grid, so the driver can click for the policy."""
    global _SPHERE_HOLDER
    from System.Reflection import FieldAttributes, MethodAttributes, CallingConventions
    from System.Reflection.Emit import OpCodes
    from System import Type, Boolean
    import clr
    screen_t = find("NCrystalSphereScreen")
    show = [m for m in screen_t.GetMethods(ALL) if str(m.Name) == "ShowScreen"][0]
    grid_t = show.GetParameters()[0].ParameterType
    host._shim_n += 1
    tb = host._mod.DefineType(f"SphereHolder{host._shim_n}",
                              System.Reflection.TypeAttributes.Public)
    fld = tb.DefineField("grid", grid_t, FieldAttributes.Public | FieldAttributes.Static)
    mb = tb.DefineMethod("Prefix", MethodAttributes.Public | MethodAttributes.Static,
                         CallingConventions.Standard, clr.GetClrType(Boolean),
                         Array[Type]([grid_t, screen_t.MakeByRefType()]))
    mb.DefineParameter(1, host.PARAM_NONE, "grid")
    mb.DefineParameter(2, host.PARAM_NONE, "__result")
    il = mb.GetILGenerator()
    il.Emit(OpCodes.Ldarg_0)
    il.Emit(OpCodes.Stsfld, fld)
    il.Emit(OpCodes.Ldarg_1)
    il.Emit(OpCodes.Ldnull)
    il.Emit(OpCodes.Stind_Ref)
    il.Emit(OpCodes.Ldc_I4_0)
    il.Emit(OpCodes.Ret)
    holder = tb.CreateType()
    hm = System.Activator.CreateInstance(host.HarmonyMethod,
                                         Array[Object]([holder.GetMethod("Prefix")]))
    host._patch.Invoke(host._h, Array[Object]([show, hm, None, None, None]))
    _SPHERE_HOLDER = holder.GetField("grid")


def take_crystal_sphere():
    """The minigame the event just opened, once (None if none is pending)."""
    if _SPHERE_HOLDER is None:
        return None
    grid = _SPHERE_HOLDER.GetValue(None)
    if grid is not None:
        _SPHERE_HOLDER.SetValue(None, None)
    return grid


def _shell_singleton(type_name, effect_methods):
    t = find(type_name)
    for m in t.GetMethods(ALL):
        if m.DeclaringType != t:
            continue
        n = str(m.Name)
        if n == "get_Instance" and m.IsStatic:
            pre = host._emit_skip_prefix(m.ReturnType, "uninit")
            hm = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([pre]))
            host._patch.Invoke(host._h, Array[Object]([m, hm, None, None, None]))
        elif n in effect_methods and not m.IsGenericMethodDefinition:
            rt, fill = host._auto_fill(m.ReturnType)
            pre = host._emit_skip_prefix(rt, fill)
            hm = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([pre]))
            host._patch.Invoke(host._h, Array[Object]([m, hm, None, None, None]))


_CONSOLE = None


def capture_console():
    """Tee the game's console (the [GAME] log tap) through a buffer we can read."""
    global _CONSOLE
    from System.IO import StringWriter
    from System import Console
    _CONSOLE = StringWriter()
    Console.SetOut(_CONSOLE)


class GameException(RuntimeError):
    """The game logged an exception and swallowed it (TaskHelper.LogTaskExceptions)."""


def check_game_log(label):
    if _CONSOLE is None:
        return
    text = str(_CONSOLE.ToString())
    _CONSOLE.GetStringBuilder().Clear()
    if not text:
        return
    sys.stdout.write(text)
    bad = [ln for ln in text.splitlines()
           if ln.startswith("[GAME] System.") and "Exception" in ln]
    if bad:
        raise GameException(f"{label}: the game swallowed {bad[0]}")


def boot():
    E._boot_and_init()
    # Run-end and Neow write progress through the profile; give it one.
    sm = call_static(find("SaveManager"), "get_Instance")
    call(sm, "InitProfileId", Int32(1))
    # Run history entries (card choices, rewards) serialize models through it;
    # its content sort needs AssemblyInfo first.
    call_static(find("AssemblyInfo"), "Init")
    call_static(find("ModelIdSerializationCache"), "Init")
    # The net action and message registries a .mcr's events deserialize
    # through (CombatReplayEvent.Deserialize -> ActionTypes.TryGetActionType).
    call_static(find("ActionTypes"), "Initialize")
    call_static(find("MessageTypes"), "Initialize")
    # No loc tables headless (LocManager.Instance is null). Unlike probe_neow,
    # answer "the entry exists" rather than "it does not": in the real game
    # every event option has a title, and GetIfExists (RVA 0xfe957) then
    # builds a plain LocString(table, key) with no table read. Answering
    # "no" left option titles null, and EventSynchronizer.
    # SaveEventOptionToHistory dereferences HistoryName (= Title).
    _patch_return_true(find("LocString"), "Exists")
    # EventSynchronizer.BeginEvent logs the option list (EventOption.ToString).
    host._patch_skip_named("LocString", "GetRawText")
    # Option text variables (CharacterModel.AddDetailsTo etc.) need loc tables.
    # Display only: an option's identity is its TextKey and OnChosen.
    host._patch_skip_named("EventOption", "AddLocVars")
    host._patch_skip_named("EventOption", "ToString")
    # Kaiser Crab arms: BeforeDeath (Rocket RVA 0xbcaf0, Crusher 0xb2070) is
    # audio, arm/body death anims and music only, with no null guard on the
    # view; the swallowed NRE left the boss fight unable to close.
    for arm in ("Rocket", "Crusher"):
        host._patch_skip_named(arm, "BeforeDeath")
    # SoulNexus::AfterDeath (RVA 0xbf314) unsubscribes itself, then sets a
    # spine animation on its NCombatRoom node (no guard). The handler does
    # nothing else, so skipping it is unobservable.
    host._patch_skip_named("SoulNexus", "AfterDeath")
    # Hover-tip atlases (Ancient relic options -> TanxsWhistle -> Whistle ->
    # StunIntent.GetStaticHoverTip -> AtlasManager) probe files natively.
    fa = host.godot_asm.GetType("Godot.FileAccess")
    for m in fa.GetMethods(ALL):
        if str(m.Name) == "FileExists":
            host.patch_skip(fa, "FileExists", m.ReturnType, "false",
                            m.GetParameters().Length)
    # View singletons that model code calls without a null guard
    # (Amalgamator: NDebugAudioManager.Play). The null dereference happens at
    # the call site, so the getter has to hand back an inert shell and the
    # effect methods become no-ops. NOT NGame: most callers null-guard
    # NGame.Instance, and a shell sends them into view code (DoHitStop,
    # NGainEpochVfx) -- tried and reverted. Amalgamator's unguarded
    # NGame.Instance.ScreenShakeTrauma stays a named gap.
    _shell_singleton("NAudioManager", ("PlayOneShot", "PlayLoop", "Play"))
    _shell_singleton("NDebugAudioManager", ("Play", "Stop"))
    _capture_crystal_sphere()
    # Test-mode branches in gameplay code (census 2026-10-29): a shop potion's
    # price jitter draws from PlayerRng.Shops only when TestMode is off
    # (MerchantPotionEntry::CalcCost RVA 0x11c550, IL_0035-006a). Skipping it
    # left the Shops stream one draw short per potion, so every later shop's
    # cards and potions diverged from real play.
    _real_play_during("MerchantPotionEntry", "CalcCost")
    # In test mode Calling Bell offers fixed relics (Anchor, ...) and Cauldron
    # fixed potions (`_testPotions`) instead of rolling them
    # (CallingBell::GenerateRewards RVA 0x91cc8 IL_000c, Cauldron::GenerateRewards
    # RVA 0x91f0c IL_0028). Both are synchronous.
    _real_play_during("CallingBell", "GenerateRewards")
    _real_play_during("Cauldron", "GenerateRewards")
    # Trial.Accept opens with NEventRoom.Instance.Layout.RemoveNodesOnPortrait()
    # (RVA 0xd0ef4, IL_0019-0023) before its Rng draw and new event state.
    _potion_cancel_as_in_test_mode()
    _cancel_without_godot()
    _log_a_cancelled_finish()
    _transpile_view_statements("Trial")
    # ... and Accept's verdict pages call AddVfxAnchoredToPortrait (RVA
    # 0xd1170): scene instantiate + NEventLayout.AddVfxAnchoredToPortrait only.
    host._patch_skip_named("Trial", "AddVfxAnchoredToPortrait")
    _scoped_ngame_shell(("Amalgamator", "PunchOff", "DenseVegetation"),
                        ("ScreenShakeTrauma", "ScreenRumble", "get_CurrentRunNode"))
    capture_console()
    # One thread for all game code (#3931): continuations the game posts run
    # from the driver's own pump loops, never beside them on the thread pool.
    # Without it, a fight's enemy turn could still be running on a pool thread
    # while the driver read the hand ("Collection was modified").
    global _CTX
    from one_thread import PumpContext
    _CTX = PumpContext().install()
    rl = host.godot_asm.GetType("Godot.ResourceLoader")
    for m in rl.GetMethods(ALL):
        if str(m.Name) == "Exists":
            host.patch_skip(rl, "Exists", m.ReturnType, "false",
                            m.GetParameters().Length)
        # Icons for hover tips (Ancient relic options: PowerModel.get_Icon).
        # The generic Load<T> funnels into the non-generic one.
        elif str(m.Name) == "Load" and not m.IsGenericMethodDefinition:
            pre = host._emit_skip_prefix(m.ReturnType, "null")
            hm = System.Activator.CreateInstance(host.HarmonyMethod, Array[Object]([pre]))
            host._patch.Invoke(host._h, Array[Object]([m, hm, None, None, None]))
    for name in ("GetCompressedTexture2D", "GetAsset", "LoadAsset"):
        try:
            host._patch_skip_named("AssetCache", name)
        except Exception:  # noqa: BLE001 - generic defs are expected to fail
            pass


def rm():
    return call_static(find("RunManager"), "get_Instance")


class TaskFailed(RuntimeError):
    pass


_CTX = None


def _tick(ex, label, unpause=True):
    """One turn of the game's loop: run queued actions and posted continuations."""
    if ex is not None:
        if unpause:
            call(ex, "Unpause")
        call(ex, "ExecuteActions")
    if _CTX is not None:
        _CTX.run_posted()
    check_game_log(label)


def _idle(seconds):
    if _CTX is not None:
        _CTX.idle(seconds)
    else:
        time.sleep(seconds)


def await_task(task, label, timeout_s=30.0):
    """Pump the action executor until `task` completes; raise on fault/timeout."""
    ex = prop(rm(), "ActionExecutor")
    t0 = time.time()
    while not bool(task.IsCompleted):
        _tick(ex, label, unpause=False)
        if bool(task.IsCompleted):
            break
        if time.time() - t0 > timeout_s:
            try:
                where = " > ".join(await_chain(task))
            except Exception as e:  # noqa: BLE001 - a diagnostic only
                where = f"? ({type(e).__name__})"
            raise TaskFailed(f"{label}: timed out after {timeout_s}s "
                             f"(status {task.Status}; waiting in {where})")
        _idle(0.005)
    check_game_log(label)
    if bool(task.IsFaulted):
        raise TaskFailed(f"{label}: {task.Exception}")
    return task


def await_chain(task, depth=12):
    """Where an unfinished async task is waiting: each async method on the
    chain as Type@state, innermost last (a diagnostic for timeouts)."""
    out = []
    for _ in range(depth):
        f = task.GetType().GetField("StateMachine", ALL)
        if f is None:
            out.append(str(task.GetType().Name))
            break
        sm = f.GetValue(task)
        st = sm.GetType().GetField("<>1__state", ALL)
        out.append(f"{sm.GetType().FullName.rsplit('.', 1)[-1]}@{st.GetValue(sm) if st else '?'}")
        nxt = None
        for af in sm.GetType().GetFields(ALL):
            if not af.Name.startswith("<>u__"):
                continue
            aw = af.GetValue(sm)
            tf = aw.GetType().GetField("m_task", ALL) if aw is not None else None
            t = tf.GetValue(aw) if tf is not None else None
            if t is not None and not bool(t.IsCompleted):
                nxt = t
        if nxt is None:
            break
        task = nxt
    return out


def model_by_id(model_type, model_id):
    """The canonical model with this id ("CARD.X", "POTION.X", ...), or None."""
    mid = _method(find("ModelId"), "Deserialize").Invoke(None, Array[Object]([String(model_id)]))
    return _method(find("ModelDb"), "GetByIdOrNull").MakeGenericMethod(find(model_type)).Invoke(
        None, Array[Object]([mid]))


def all_epochs():
    """Every epoch the DLL defines (a fully unlocked profile), as epoch ids.

    probe_neow's FULL_EPOCHS is one capture's profile and lacks DEFECT3-7:
    with it, every Defect run's act-1 encounters, elites and boss diverged
    from the recorded runs (the unlocked relic pool changes how far run setup
    advances the UpFront stream). Class `Act3BEpoch` -> id `ACT3_B_EPOCH`.
    """
    import re
    ids = sorted(re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", "_",
                        str(t.Name)).upper()
                 for t in asm.GetTypes()
                 if t.BaseType is not None and str(t.BaseType.Name) == "EpochModel")
    assert set(FULL_EPOCHS) <= set(ids), set(FULL_EPOCHS) - set(ids)
    return ids


def unlock_state(profile=None):
    """The run's UnlockState: every epoch, or a save's `unlock_state` block
    ({unlocked_epochs, encounters_seen, number_of_runs}) when one is given."""
    US = find("UnlockState")
    ctor = [c for c in US.GetConstructors(ALL) if c.GetParameters().Length == 3][0]
    if profile is None:
        epochs, seen, runs = all_epochs(), [], 551
    else:
        epochs = profile["unlocked_epochs"]
        seen = profile.get("encounters_seen") or []
        runs = profile.get("number_of_runs", 0)
    deser = _method(find("ModelId"), "Deserialize")
    return ctor.Invoke(Array[Object]([
        generic_list(System.String, [String(e) for e in epochs]),
        generic_list(find("ModelId"), [deser.Invoke(None, Array[Object]([String(e)])) for e in seen]),
        Int32(int(runs))]))


def pick_acts(seed, unlocks):
    """The game's own act choice.

    StartRunLobby::BeginRunLocally (RVA 0x77510, IL_000c-0034):
    ActModel.GetRandomList(new Rng(GetDeterministicHashCode(seed),
    "act_selection"), unlockState, isMultiplayer). GetRandomList (RVA
    0x7affc) forces a not-yet-discovered act only when TestMode is off
    (IL_0074); for a profile that has discovered every act that branch is
    unreachable, so test mode does not change the pick.
    """
    h = _method(find("StringHelper"), "GetDeterministicHashCode", 1).Invoke(
        None, Array[Object]([String(seed)]))          # UInt64
    ctor = [c for c in find("Rng").GetConstructors(ALL)
            if [str(p.ParameterType.Name) for p in c.GetParameters()] == ["UInt64", "String"]][0]
    rng = ctor.Invoke(Array[Object]([UInt64(int(h)), String("act_selection")]))
    return list(_method(find("ActModel"), "GetRandomList").Invoke(
        None, Array[Object]([rng, unlocks, False])))


def new_run(character, ascension, seed, acts=None, net_id=1, profile=None):
    Player_t = find("Player")
    cfnr = [m for m in Player_t.GetMethods(ALL) if str(m.Name) == "CreateForNewRun"
            and m.GetParameters().Length == 3][0]
    unlocks = unlock_state(profile)
    # NGame passes netId 1 (IL_0033 ldc.i4.1; conv.i8), as does the
    # single-player net service (NetSingleplayerGameService.get_NetId).
    player = cfnr.Invoke(None, Array[Object]([
        call_static(ModelDb, "Get", find(character)), unlocks, UInt64(int(net_id))]))
    chosen = (pick_acts(seed, unlocks) if acts is None
              else [call_static(ModelDb, "Get", find(a)) for a in acts])
    log("acts", acts=[str(prop(a, "Id")) for a in chosen])
    act_models = generic_list(find("ActModel"), [call(a, "ToMutable") for a in chosen])
    RunState_t = find("RunState")
    cfnr_run = [m for m in RunState_t.GetMethods(ALL)
                if str(m.Name) == "CreateForNewRun"][0]
    run = cfnr_run.Invoke(None, Array[Object]([
        generic_list(Player_t, [player]), act_models,
        generic_list(find("ModifierModel")),
        Enum.Parse(find("GameMode"), "Standard"), Int32(ascension), String(seed)]))
    R = rm()
    _method(find("RunManager"), "SetUpNewSingleplayer").Invoke(
        R, Array[Object]([run, False, None]))
    await_task(call(R, "FinalizeStartingRelics"), "FinalizeStartingRelics")
    call(R, "Launch")
    return run, player


def log(kind, **kw):
    if VERBOSE:
        print(kind, json.dumps(kw, default=str), flush=True)


VERBOSE = True


# ---------------------------------------------------------------- observation
def card_obs(c):
    o = {"id": str(prop(c, "Id")), "upgrades": int(prop(c, "CurrentUpgradeLevel"))}
    ench = prop(c, "Enchantment")
    if ench is not None:
        o["enchantment"] = str(prop(ench, "Id"))
    floor = prop(c, "FloorAddedToDeck")
    if floor is not None:
        o["floor"] = int(floor)
    return o


def card_label(c):
    return str(prop(c, "Id")) + ("+" if int(prop(c, "CurrentUpgradeLevel")) else "")


def me():
    return call_static(find("LocalContext"), "GetMe", prop(rm(), "State"))


def run_state():
    return prop(rm(), "State")


def summary():
    """The run as plain data: what every decision carries as `state`."""
    run, player = run_state(), me()
    cr = prop(player, "Creature")
    room = prop(run, "CurrentRoom")
    return {
        "character": str(prop(prop(player, "Character"), "Id")),
        "ascension": int(prop(run, "AscensionLevel")),
        "act": int(prop(run, "CurrentActIndex")),
        "floor": int(prop(run, "TotalFloor")),
        "act_floor": int(prop(run, "ActFloor")),
        "room": None if room is None else str(room.GetType().Name),
        "hp": int(prop(cr, "CurrentHp")),
        "max_hp": int(prop(cr, "MaxHp")),
        "gold": int(prop(player, "Gold")),
        "deck": [card_label(c) for c in prop(prop(player, "Deck"), "Cards")],
        "relics": [str(prop(r, "Id")) for r in prop(player, "Relics")],
        "potions": [str(prop(p, "Id")) for p in prop(player, "Potions") if p is not None],
        "potion_slots_open": bool(prop(player, "HasOpenPotionSlots")),
        "potion_slots": int(prop(player, "MaxPotionCount")),
    }


def combat_obs(pcs):
    cs = prop(me(), "Creature")
    cstate = prop(cs, "CombatState")
    enemies = []
    for e in prop(cstate, "Enemies"):
        enemies.append({
            "combat_id": int(prop(e, "CombatId")),
            "monster": str(prop(prop(e, "Monster"), "Id")),
            "hp": int(prop(e, "CurrentHp")), "max_hp": int(prop(e, "MaxHp")),
            "block": int(prop(e, "Block")), "alive": bool(prop(e, "IsAlive")),
        })
    return {
        "turn": int(prop(pcs, "TurnNumber")),
        "energy": int(prop(pcs, "Energy")),
        "block": int(prop(cs, "Block")),
        "hand": [card_label(c) for c in prop(prop(pcs, "Hand"), "Cards")],
        "draw_pile": len(list(prop(prop(pcs, "DrawPile"), "Cards"))),
        "discard_pile": len(list(prop(prop(pcs, "DiscardPile"), "Cards"))),
        "enemies": enemies,
    }


# ------------------------------------------------------------------- policies
class BadChoice(ValueError):
    """A policy returned a choice the decision does not allow."""


class RandomPolicy:
    """Uniform over legal choices; a stand-in for a real bot."""

    def __init__(self, seed=0):
        import random
        self.r = random.Random(seed)

    def __call__(self, d):
        kind, opts = d["kind"], d["options"]
        if kind == "select_cards":
            n = self.r.randint(d["min"], min(d["max"], len(opts))) if opts else 0
            return sorted(self.r.sample(range(len(opts)), n))
        if kind == "rewards":
            return [i for i, o in enumerate(opts)
                    if o["type"] != "PotionReward" or d["state"]["potion_slots_open"]]
        if kind == "shop" and (not opts or self.r.random() < 0.4):
            return None
        if kind == "rest" and d.get("again") and self.r.random() < 0.5:
            return None
        live = [i for i, o in enumerate(opts)
                if not o.get("locked") and o.get("enabled", True)]
        return self.r.choice(live) if live else None


class TracePolicy:
    """Replay a recorded trace, checking each decision's options match it."""

    def __init__(self, trace):
        self.trace = list(trace)
        self.i = 0

    def __call__(self, d):
        if self.i >= len(self.trace):
            raise BadChoice(f"trace exhausted at a {d['kind']} decision")
        rec = self.trace[self.i]
        self.i += 1
        if rec["kind"] != d["kind"] or rec["options"] != d["options"]:
            raise BadChoice(f"diverged at decision {self.i - 1}: recorded "
                            f"{rec['kind']} {rec['options']}, got {d['kind']} {d['options']}")
        return rec["choice"]


# ----------------------------------------------------------------- the driver
class RunEnv:
    def __init__(self, character="Ironclad", ascension=10, seed="SPIKE00001", heal=False,
                 net_id=1, profile=None, acts=None):
        self.character, self.ascension, self.seed = character, ascension, seed
        self.heal = heal
        self.trace = []
        self.policy = None
        self.replay = None            # an armed CombatReplay (see arm_replay)
        self.last_replay = None       # the last replayed fight, with its checksums
        self.odds_stale = False       # "?" odds and chests draw from a set a reload replaced
        self.checksums = []           # every checksum the game generated
        self._finishing_action = None # the action a checksum being taken is of
        self.global_pick = None       # card ids the next global selection takes
        self.pick_hook = None         # a combat policy answering card choices itself
        self.combat_picks = []        # choices the policy answered in a fight (_note_combat_pick)
        self._install_selectors()     # boots, after building the selector
        self.run, self.player = new_run(character, ascension, seed, acts=acts,
                                        net_id=net_id, profile=profile)
        self._collect_checksums()

    # every decision funnels through here
    def ask(self, kind, options, **extra):
        d = {"kind": kind, "state": summary(), "options": options, **extra}
        choice = self.policy(d)
        self._validate(d, choice)
        self.trace.append({"kind": kind, "floor": d["state"]["floor"],
                           "options": options, "choice": choice,
                           **({k: v for k, v in extra.items() if k not in ("combat", "sphere")})})
        log(kind, options=options if kind != "combat" else len(options), choice=choice)
        return choice

    @staticmethod
    def _validate(d, choice):
        kind, n = d["kind"], len(d["options"])
        if kind in ("select_cards", "rewards"):
            if not isinstance(choice, list) or any(not 0 <= i < n for i in choice) \
                    or len(set(choice)) != len(choice):
                raise BadChoice(f"{kind}: {choice!r}")
            if kind == "select_cards" and not d["min"] <= len(choice) <= d["max"]:
                raise BadChoice(f"select_cards: {len(choice)} not in [{d['min']}, {d['max']}]")
            return
        if choice is None:
            if kind in ("combat", "card_reward", "treasure", "shop") \
                    or (kind == "rest" and d.get("again")):
                return
            raise BadChoice(f"{kind}: a choice is required")
        if not isinstance(choice, int) or not 0 <= choice < n:
            raise BadChoice(f"{kind}: {choice!r} not in range({n})")
        o = d["options"][choice]
        if o.get("locked") or not o.get("enabled", True):
            raise BadChoice(f"{kind}: option {choice} is not available")

    def _note_combat_pick(self, options, picks):
        """Keep a card choice the policy answered in a fight, with the hand as
        it stood: a fight-opening relic (Gambling Chip, Toasty Mittens) asks
        during the opening pump, before search_fight.SearchFighter has its
        engine root, and the fighter replays the answer into that root
        (#4128)."""
        hand = list(prop(prop(prop(self.player, "PlayerCombatState"), "Hand"), "Cards"))

        def at(card):
            return next((j for j, h in enumerate(hand) if System.Object.ReferenceEquals(h, card)), None)
        self.combat_picks.append({
            "combat": prop(prop(self.player, "Creature"), "CombatState"),
            "hand": [card_label(c) for c in hand],
            "options": [card_label(c) for c in options],
            "positions": [at(options[i]) for i in picks]})

    def _install_selectors(self):
        env = self
        from MegaCrit.Sts2.Core.TestSupport import ICardSelector, CardRewardSelection
        from MegaCrit.Sts2.Core.Models import CardModel
        from MegaCrit.Sts2.Core.Rewards import RewardsSet
        from System import Func
        from System.Collections.Generic import IEnumerable, List
        from System.Threading.Tasks import Task
        import clr

        class PySelector(ICardSelector):
            __namespace__ = "StsRunEnv"

            def GetSelectedCards(self, options, minSelect, maxSelect):
                opts = list(options)
                if env.pick_hook is not None:
                    # A combat policy's own picks (search_fight.SearchFighter).
                    out = List[CardModel]()
                    for i in env.pick_hook(env, opts, int(minSelect), int(maxSelect)):
                        out.Add(opts[i])
                    return Task.FromResult[IEnumerable[CardModel]](out)
                if env.global_pick is not None:
                    # Answered as the global selector (RunEnv.select_globally).
                    want, env.global_pick = env.global_pick, None
                    picks = [i for i, o in enumerate(opts)
                             if str(prop(prop(o, "Id"), "Entry")) in want][:int(maxSelect)]
                    if not picks and env.replay is not None:
                        env.replay["problems"].append("a global selection names a card not offered")
                    out = List[CardModel]()
                    for i in picks:
                        out.Add(opts[i])
                    return Task.FromResult[IEnumerable[CardModel]](out)
                if env.replay is not None:
                    picks = env.recorded_choice(opts)
                    out = List[CardModel]()
                    for i in picks:
                        out.Add(opts[i])
                    return Task.FromResult[IEnumerable[CardModel]](out)
                picks = env.ask("select_cards", [card_obs(c) for c in opts],
                                min=int(minSelect), max=min(int(maxSelect), len(opts)),
                                purpose=_select_purpose())
                if combat_live():
                    env._note_combat_pick(opts, picks)
                out = List[CardModel]()
                for i in picks:
                    out.Add(opts[i])
                return Task.FromResult[IEnumerable[CardModel]](out)

            def GetSelectedCardReward(self, options, alternatives):
                opts = [prop(o, "Card") for o in options]
                i = env.ask("card_reward", [card_obs(c) for c in opts])
                sel = CardRewardSelection()
                if i is not None:
                    sel.card = opts[i]
                return sel

        # Built before boot() installs the Harmony shims: built after them,
        # pythonnet's generated constructor for this class failed about one
        # boot in six ("Invoked a non-static method with an invalid instance").
        self._selector = PySelector()
        boot()
        # Two stacks (CardSelectCmd::PushSelector RVA 0x131900, IL_000c-0016):
        # arg1=false is `_selectorStack`, read by get_Selector (card rewards);
        # arg1=true is `_localSelectorStack`, read by get_LocalSelector.
        # Only the local one stays pushed. A selection with a global selector
        # set takes the test path: no choice id reserved and no
        # SignalPlayerChoiceBegun before the pile is read (CardSelectCmd/
        # <FromHand>d__28 RVA 0x3e7568 IL_007c-00b3 jumps to IL_010d; every
        # From* selection has the same branch). The signal is what releases a
        # paused hook walk, so on the test path a turn-start Hand choice
        # (Toasty Mittens) read the hand before StartTurn's side-start tail
        # put a Furnace-forged Sovereign Blade in it, as a played game never
        # does (#4130). Without one, the local player's choice goes the played
        # game's way (ShouldSelectLocalCard -> LocalSelector ->
        # PlayerChoiceSynchronizer). The global one is pushed only where a
        # played game opens a screen the harness has not got: a card reward
        # (`choose` below, CardReward/<OnSelect>d__49 RVA 0x3125b0 reads
        # get_Selector alone) and select_globally.
        self._push_selector = _method(find("CardSelectCmd"), "PushSelector")
        self._push_selector.Invoke(None, Array[Object]([self._selector, True]))

        # RewardsSet.Offer in test mode (<Offer>d__33 RVA 0x313758) awaits
        # `testSelector(set)` when one is set (IL_0159-01c8), then requires the
        # set complete (IL_028e-02ae). The player takes what they want and
        # Proceed skips the rest: select the picks, then SkipLocalRewardsSet.
        def choose(rewards_set):
            sync = prop(rm(), "RewardsSetSynchronizer")
            rewards = list(prop(rewards_set, "Rewards"))
            env._offered = rewards
            picks = env.ask("rewards", [reward_obs(r) for r in rewards])
            scope = env._push_selector.Invoke(None, Array[Object]([env._selector, False]))
            try:
                for i in picks:
                    await_task(call(sync, "SelectLocalReward", rewards[i]),
                               f"reward {rewards[i].GetType().Name}")
            finally:
                call(scope, "Dispose")
            if not bool(call(sync, "IsRewardsSetCompleted", rewards_set)):
                call(sync, "SkipLocalRewardsSet")
            return Task.CompletedTask

        self._reward_fn = Func[RewardsSet, Task](choose)
        clr.GetClrType(RewardsSet).GetField("testSelector", ALL).SetValue(None, self._reward_fn)

    # ------------------------------------------------------------ the run loop
    def play(self, policy, max_floors=80):
        self.policy = policy
        self._record_node_saves()
        t0 = time.time()
        run = self.run
        await_task(call(rm(), "EnterAct", Int32(0), False), "EnterAct(0)")
        self.event_step()
        if hasattr(policy, "after_floor"):
            policy.after_floor(self)
        return self._floors(max_floors, t0)

    def resume(self, policy, max_floors=80):
        """Go on with a run from the map, with another policy: after
        `replay_run.replay_to` has replayed a recorded run up to a floor."""
        self.policy = policy
        self._record_node_saves()
        return self._floors(max_floors, time.time())

    def _record_node_saves(self):
        """A policy with a `fighter` (search_fight.SearchFighter) roots its
        engine in the run as saved on entering each node: have the game keep
        it (RunEnv.node_save)."""
        if getattr(self.policy, "fighter", None) is not None:
            _headless_release_info()
            call(prop(rm(), "CombatReplayWriter"), "set_IsEnabled", True)

    def node_save(self):
        """The run as the game saved it on entering the current map node, as
        the text of current_run.save. RunManager/<EnterMapPointInternal>
        d__192 saves the run (IL_016f-0176) and, with the combat replay writer
        on, records ToSave(null) as the replay's initial state (IL_01d4-01ed,
        CombatReplayWriter::RecordInitialState RVA 0x69928 IL_00da) before it
        builds the room; nothing is written to disk unless RunManager.
        WriteReplay is called. Serialized with the game's own type info, as
        SaveManager writes the save (the Autopilot mod's RootCapture)."""
        import clr
        from System.Text.Json import JsonSerializer
        writer = prop(rm(), "CombatReplayWriter")
        replay = writer.GetType().GetField("_replay", ALL).GetValue(writer)
        if replay is None:
            raise TaskFailed("no node-entry save: the combat replay writer was off at node entry")
        run = replay.GetType().GetField("serializableRun", ALL).GetValue(replay)
        # JsonSerializationUtility.GetTypeInfo<T> is Options.GetTypeInfo(typeof(T))
        # (RVA 0x147ab IL_0001-0010).
        options = call_static(find("JsonSerializationUtility"), "get_Options")
        info = call(options, "GetTypeInfo", find("SerializableRun"))
        ser = next(m for m in clr.GetClrType(JsonSerializer).GetMethods() if str(m.Name) == "Serialize"
                   and not m.IsGenericMethodDefinition and str(m.ReturnType.Name) == "String"
                   and [str(p.ParameterType.Name) for p in m.GetParameters()] == ["Object", "JsonTypeInfo"])
        return str(ser.Invoke(None, Array[Object]([run, info])))

    def settle(self, timeout_s=30.0):
        """Pump until the action queue has stayed empty for a few polls: one
        action's hooks can enqueue the next a moment later."""
        ex = prop(rm(), "ActionExecutor")
        streak = [0]

        def idle():
            done = bool(call(ex, "FinishedExecutingActions").IsCompleted) or not combat_live()
            streak[0] = streak[0] + 1 if done else 0
            return streak[0] >= 4
        pump_until(idle, "the game to settle", timeout_s)

    def _floors(self, max_floors, t0):
        run = self.run
        for _ in range(max_floors):
            if self.over():
                break
            if not self.travel():
                # Boss beaten: the rewards screen's Proceed calls
                # ActChangeSynchronizer.SetLocalPlayerReady -> OnPlayerReady ->
                # MoveToNextAct -> RunManager.EnterNextAct, which enters the
                # next act or, after the last, TheArchitect's victory event.
                act = int(prop(run, "CurrentActIndex"))
                call(prop(rm(), "ActChangeSynchronizer"), "SetLocalPlayerReady")
                pump_until(lambda: int(prop(run, "CurrentActIndex")) != act
                           or str(prop(run, "CurrentRoom").GetType().Name) == "EventRoom",
                           "act change")
                log("act_change", act=int(prop(run, "CurrentActIndex")))
                # The next act starts in a MapRoom; after the last act it is
                # TheArchitect's EventRoom. Only the latter has an event to run
                # (EventSynchronizer still holds the previous act's last event).
                if str(prop(run, "CurrentRoom").GetType().Name) == "EventRoom":
                    self.event_step()
                    if hasattr(self.policy, "after_floor") and not self.over():
                        self.policy.after_floor(self)
                continue
            room = prop(run, "CurrentRoom")
            kind = str(room.GetType().Name)
            if kind == "CombatRoom":
                self.combat_step()
                self._resume_event_after_combat(room)
            elif kind == "EventRoom":
                self.event_step()
            elif kind == "RestSiteRoom":
                self.rest_site_step()
            elif kind == "TreasureRoom":
                self.treasure_step()
            elif kind == "MerchantRoom":
                self.shop_step()
            else:
                raise TaskFailed(f"unhandled room {kind}")
            log("floor", **{k: v for k, v in summary().items() if k != "deck"})
            if hasattr(self.policy, "after_floor") and not self.over():
                self.policy.after_floor(self)
        return {"win": self.won(), "dead": bool(prop(run, "IsGameOver")) and not self.won(),
                "floor": int(prop(run, "TotalFloor")), "decisions": len(self.trace),
                "seconds": round(time.time() - t0, 2), "heal": self.heal,
                "final": summary()}

    # ------------------------------------------------- recorded fights (.mcr)
    def _collect_checksums(self):
        """Keep every checksum the game's ChecksumTracker generates, in order."""
        from System import Action, String as S
        from MegaCrit.Sts2.Core.Entities.Multiplayer import NetChecksumData, NetFullCombatState
        tracker = prop(rm(), "ChecksumTracker")
        if not bool(prop(tracker, "IsEnabled")):
            call(tracker, "set_IsEnabled", True)

        def got(data, context, state):
            rp = self.replay
            if rp is not None and not rp["started"]:
                if str(context).startswith("Exiting"):
                    # The room being left checksums on exit (EventRoom/
                    # CombatRoom Exit) before the recorded fight's first one:
                    # not part of the recording; restart the ids after it.
                    call(tracker, "set_NextId", UInt32(rp["next_checksum_id"]))
                    return
                rp["started"] = True
            self.checksums.append({"id": int(data.id), "value": int(data.checksum),
                                   "context": str(context), "state": state,
                                   "action": self._finishing_action})
        self._checksum_handler = Action[NetChecksumData, S, NetFullCombatState](got)
        call(tracker, "add_ChecksumGenerated", self._checksum_handler)

        # A played game checksums after every action: ActionExecutor's
        # interactive path subscribes each action's JustBeforeFinished to
        # JustBeforeActionFinished, which raises JustBeforeActionFinishedExecuting
        # -> RunManager.SendPostActionChecksum (<ExecuteActions>d__28 IL_01b8-01d4,
        # JustBeforeActionFinished RVA 0x10b9ac). Under NonInteractiveMode (on in
        # test mode, IL_012c-0131) the executor skips that subscription. While a
        # recording is armed, make it: the same private method, per action.
        from MegaCrit.Sts2.Core.GameActions import GameAction
        ex = prop(rm(), "ActionExecutor")
        just_before = _method(find("ActionExecutor"), "JustBeforeActionFinished")

        def finishing(action):
            self._finishing_action = action     # what the checksum is of
            try:
                just_before.Invoke(ex, Array[Object]([action]))
            finally:
                self._finishing_action = None

        def starting(action):
            # Once per action: a paused action passes here again on resume.
            if self.replay is not None and int(action.GetHashCode()) not in self.replay["hooked"]:
                self.replay["hooked"].add(int(action.GetHashCode()))
                self.replay["executed"].append((str(action.GetType().Name), str(prop(action, "Id"))))
                call(action, "add_JustBeforeFinished", self._finishing_handler)
        self._finishing_handler = Action[GameAction](finishing)
        self._starting_handler = Action[GameAction](starting)
        call(ex, "add_BeforeActionExecuted", self._starting_handler)

    def arm_replay(self, mcr_path, skip_events=(), skip_card_ids=None, reload_at=None,
                   console=None, skip_action_ids=None):
        """Load a .mcr with the game's own reader and play the next fight from it.

        Mirrors the game's replay runner (NMultiplayerTest/<RunReplay>d__35,
        IL_02a4-0312): the action, hook and checksum id counters start where the
        recording's did, and the recorded choice and reward ids are loaded.
        `skip_events` are event indexes not to feed (a reload's abandoned
        actions); `skip_card_ids` maps an event index to how many combat
        card ids to skip before feeding it (cards those actions created kept
        theirs); `skip_action_ids` likewise for action ids (an action a reload
        undid after its id was taken); `reload_at` are the event indexes a reload resumes play at,
        where the run's RunRngSet is replaced. `console` is told before each
        action and between events, to fill in what the player did at the dev
        console (replay_run.ConsoleFill). Returns the counters this run had,
        to compare with the recording's."""
        from System.IO import File
        reader_t = find("PacketReader")
        reader = System.Activator.CreateInstance(reader_t)
        call(reader, "Reset", File.ReadAllBytes(str(mcr_path)))
        read = [m for m in reader_t.GetMethods(ALL) if str(m.Name) == "Read"
                and m.IsGenericMethodDefinition and m.GetParameters().Length == 0][0]
        replay = read.MakeGenericMethod(find("CombatReplay")).Invoke(reader, None)
        f = lambda name: replay.GetType().GetField(name).GetValue(replay)
        R = rm()
        tracker = prop(R, "ChecksumTracker")
        before = {"next_checksum_id": int(prop(tracker, "NextId"))}
        call(prop(R, "ActionQueueSet"), "FastForwardNextActionId", UInt32(int(f("nextActionId"))))
        call(prop(R, "ActionQueueSynchronizer"), "FastForwardHookId", UInt32(int(f("nextHookId"))))
        call(tracker, "set_NextId", UInt32(int(f("nextChecksumId"))))
        call(prop(R, "PlayerChoiceSynchronizer"), "FastForwardChoiceIds", f("choiceIds"))
        rsync = prop(R, "RewardsSetSynchronizer")
        call(rsync, "FastForwardRewardIds", f("rewardIds"))
        # The recording's reward ids can be lower than ours: a continue makes
        # a new RewardsSetSynchronizer, ids from 0 and no completed sets
        # (Z2WCCF4NW622: 0 at floor 11 after sets 0-2 on floors 1-6). A new
        # set whose id is already in completedRewards is never completed:
        # CompleteRewardsSet (RVA 0x710f8 IL_0020-0097) logs "already
        # finished" and returns before the completion source's SetResult
        # (IL_00bd-00c2), so whatever awaits the set waits forever (a Tiny
        # Mailbox rest). Forget completed sets at or past the new ids.
        for state in rsync.GetType().GetField("_rewardStates", ALL).GetValue(rsync):
            st_t = state.GetType()
            nxt = int(st_t.GetField("nextId", ALL).GetValue(state))
            done = st_t.GetField("completedRewards", ALL).GetValue(state)
            for k in [int(k) for k in list(done.Keys) if int(k) >= nxt]:
                done.Remove(k)
        self.replay = {"events": list(f("events")), "i": 0, "used": set(skip_events),
                       "skip_card_ids": dict(skip_card_ids or {}), "started": False,
                       "console": console, "skip_action_ids": dict(skip_action_ids or {}),
                       "reload_at": set(reload_at or ()),
                       "next_checksum_id": int(f("nextChecksumId")), "log": [], "executed": [],
                       "hooked": set(),
                       "checksum_start": len(self.checksums), "path": str(mcr_path),
                       "problems": []}
        return before

    def _feed_replay(self, timeout_s=30.0):
        """Feed the armed recording's events the way the game's replay runner
        does (<RunReplay>d__35 IL_0489-0772): GameAction -> ToGameAction then
        EnqueueWithoutSynchronizing (after any turn-end phase settles, and for
        CombatPlayPhaseOnly actions not on the enemy's side); HookAction ->
        GetHookActionForId; ResumeAction -> ResumeActionWithoutSynchronizing;
        PlayerChoice -> ReceiveReplayChoice, unless the harness's card
        selector already answered it (`recorded_choice`).

        A written .mcr carries anonymized player ids (CombatReplayWriter.
        WriteReplay -> CombatReplay.Anonymized -> IdAnonymizer.Anonymize) but
        the checksums as computed, on the single-player id 1
        (NetSingleplayerGameService.get_NetId: ldc.i4.1); every event is the
        one local player's."""
        R = rm()
        rp = self.replay
        qset = prop(R, "ActionQueueSet")
        qsync = prop(R, "ActionQueueSynchronizer")
        cm = combat_manager()
        cs = prop(prop(self.player, "Creature"), "CombatState")
        ex = prop(R, "ActionExecutor")

        def settled_turn_end():
            return not bool(prop(cm, "EndingPlayerTurnPhaseOne")) \
                and not bool(prop(cm, "EndingPlayerTurnPhaseTwo"))

        def idle():
            return bool(call(ex, "FinishedExecutingActions").IsCompleted)

        events = rp["events"]
        console = rp.get("console")
        while rp["i"] < len(events):
            if console is not None:
                console.after_event(self)
            k = rp["i"]
            e = events[k]
            rp["i"] += 1
            # A reload can resume at an event a later reload abandoned
            # (ZGFRX9YJV929 floor 11 replays its turn three times): the
            # cards the first abandoned turn made still took their ids.
            if k in rp["skip_card_ids"]:
                db = find("NetCombatCardDb")
                inst = db.GetProperty("Instance", ALL).GetValue(None)
                nxt = db.GetField("_nextId", ALL)
                n = int(str(nxt.GetValue(inst))) + rp["skip_card_ids"][k]
                nxt.SetValue(inst, UInt32(n) if str(nxt.FieldType.Name) == "UInt32" else Int32(n))
            for _ in range(rp["skip_action_ids"].get(k, 0)):
                call(qset, "GetAndIncrementActionId")
            if k in rp["reload_at"]:
                self._reload_run_rng()
            if k in rp["used"]:
                continue
            kind = str(e.eventType)
            log("replay_event", index=k, event=kind,
                action=None if e.action is None else str(e.action.GetType().Name))
            if kind == "GameAction":
                if str(e.action.GetType().Name) in ("NetReadyToBeginEnemyTurnAction",
                                                    "NetEndPlayerTurnAction"):
                    rp["turn_ended_by"] = None
                elif rp.get("turn_ended_by") is not None:
                    # The player acted after a card ended the turn (Void Form,
                    # 7ZZEJ2NFQ3TH floor 38: PlayerCmd::EndTurn RVA 0x13362f
                    # only marks the player ready). The game gave the action
                    # an id and cancelled it: ActionQueueSet::
                    # EnqueueWithoutSynchronizing (RVA 0x10e970) takes the id
                    # at IL_009f and, while its queue is cancelling player-
                    # driven combat actions (set by ActionQueueSynchronizer::
                    # SetCombatState RVA 0x11015c IL_02a8 as the turn ends),
                    # Cancels it at IL_0188-0203: the card stays where it
                    # was, and no checksum. That window opens and closes
                    # inside one pump, and GameAction.Cancel ends in a
                    # deferred Godot call, so take the id it took, before the
                    # turn end takes the next.
                    call(qset, "GetAndIncrementActionId")
                    rp["log"].append((k, str(e.action.GetType().Name), "Canceled", "after the turn ended"))
                    continue
                pump_until(settled_turn_end, "replay: turn end settles", timeout_s)
                if str(e.action.GetType().Name) == "NetReadyToBeginEnemyTurnAction":
                    # The engine enqueues this itself unless the net service is
                    # a replay (CombatManager/<AfterAllPlayersReadyToEndTurn>
                    # d__127 IL_0268-02ae: Type != Replay -> RequestEnqueue).
                    # The harness runs as single-player, so the engine's own is
                    # the one the recording captured: feeding it again would
                    # run it twice and shift every later action id.
                    pump_until(lambda: idle() or not combat_live(), "replay: enemy turn", timeout_s)
                    continue
                ga = call(e.action, "ToGameAction", self.player)
                if str(prop(ga, "ActionType")) == "CombatPlayPhaseOnly":
                    pump_until(lambda: str(prop(cs, "CurrentSide")) != "Enemy",
                               "replay: player side", timeout_s)
                if console is not None:
                    console.before_action(self, ga)
                ready = bool(call(cm, "IsPlayerReadyToEndTurn", self.player))
                call(qset, "EnqueueWithoutSynchronizing", ga)
                pump_until(lambda: str(prop(ga, "State")) in (
                    "Finished", "Canceled", "GatheringPlayerChoice") or not combat_live(),
                    f"replay: {ga.GetType().Name}", timeout_s)
                if console is not None:
                    console.after_action(self)
                if str(ga.GetType().Name) == "PlayCardAction" and not ready \
                        and bool(call(cm, "IsPlayerReadyToEndTurn", self.player)):
                    rp["turn_ended_by"] = k      # the card ended the turn
                if str(ga.GetType().Name) in ("EndPlayerTurnAction", "ReadyToBeginEnemyTurnAction"):
                    pump_until(lambda: idle() or not combat_live(), "replay: turn", timeout_s)
                rp["log"].append((k, str(ga.GetType().Name), str(prop(ga, "State")), str(ga)[:80]))
            elif kind == "HookAction":
                hid = int(_nv(e.hookId))
                # Outside a replay net service the engine enqueues its hook
                # actions itself (ActionQueueSynchronizer.RequestEnqueueHook-
                # Action RVA 0x1105b0: Type 1 or 2 -> EnqueueHookAction at
                # IL_00b9), having made them with GenerateHookAction (RVA
                # 0x110584), which bumps _nextHookId. GetHookActionForId (RVA
                # 0x110df8 IL_0022-0043) hands back that same object until it
                # starts: enqueuing it again put an executing action back at
                # the queue's front ("is in invalid state Executing"), and
                # after it starts would make a second one. Feed the recorded
                # one only if the engine has not made it.
                pump_until(lambda: int(str(prop(qsync, "NextHookId"))) > hid or idle()
                           or not combat_live(), "replay: hook action made", timeout_s)
                if int(str(prop(qsync, "NextHookId"))) <= hid:
                    ha = call(qsync, "GetHookActionForId", UInt32(hid),
                              net_id(self.player), _nv(e.gameActionType))
                    call(qset, "EnqueueWithoutSynchronizing", ha)
                pump_until(lambda: idle() or not combat_live(), "replay: hook action", timeout_s)
            elif kind == "ResumeAction":
                aid = UInt32(int(_nv(e.actionId)))
                if not self._awaiting_choice(qset, aid):
                    # The action has already resumed itself, as it did in the
                    # played game: this record is that resume. It was answered
                    # by the local selector, or by the game alone (Hidden
                    # Daggers discarding a hand of two records a resume and no
                    # choice). ResumeActionWithoutSynchronizing (RVA 0x10fb04)
                    # takes an action id (IL_001f) before it looks the action
                    # up, so resuming it again would shift every later id. Let
                    # it finish before the next event, as the played game's
                    # resume did.
                    pump_until(lambda: idle() or not combat_live(), "replay: resumed", timeout_s)
                    continue
                call(qset, "ResumeActionWithoutSynchronizing", aid)
                pump_until(lambda: idle() or not combat_live(), "replay: resume", timeout_s)
            elif kind == "PlayerChoice":
                call(prop(R, "PlayerChoiceSynchronizer"), "ReceiveReplayChoice", self.player,
                     UInt32(int(_nv(e.choiceId))), _nv(e.playerChoiceResult))
                pump_until(lambda: idle() or not combat_live(), "replay: choice", timeout_s)
        pump_until(lambda: idle() or not combat_live(), "replay: last action", timeout_s)
        if console is not None:
            console.after_event(self)
        if combat_live() and not bool(prop(prop(self.player, "Creature"), "IsDead")):
            rp["truncated"] = True      # the recording ended with the fight still on

    @staticmethod
    def _cancelling_player_actions(qset):
        """Whether the local player's queue is cancelling player-driven
        combat actions, as it does while a turn ends."""
        for q in qset.GetType().GetField("_actionQueues", ALL).GetValue(qset):
            f = q.GetType().GetField("isCancellingPlayerDrivenCombatActions", ALL)
            if bool(f.GetValue(q)):
                return True
        return False

    def console(self, text):
        """Run a dev console command as a single-player game does.

        DevConsole::ProcessCommand (RVA 0x120c1c IL_0047-0051) hands a
        command straight to ProcessCommandInternal when the run is single
        player; only a multiplayer one becomes a ConsoleCmdGameAction
        (IL_0078-0093, RequestEnqueue). So a single-player recording has no
        trace of it: no event, no action id, no checksum of its own. The
        command is the game's own AbstractConsoleCmd, found by CmdName and
        given its arguments (EnergyConsoleCmd::Process RVA 0x123238 calls
        PlayerCmd.GainEnergy; CardConsoleCmd::Process RVA 0x122884 creates
        the card in the combat scope and CardPileCmd.Adds it). Returns
        (success, message)."""
        name, *args = text.split()
        base = find("AbstractConsoleCmd")
        cmd = next(System.Activator.CreateInstance(t) for t in base.Assembly.GetTypes()
                   if t.IsSubclassOf(base) and not t.IsAbstract
                   and str(System.Activator.CreateInstance(t).CmdName) == name)
        res = call(cmd, "Process", self.player, Array[String](args))
        task = res.task
        if task is not None:
            pump_until(lambda: bool(task.IsCompleted), f"console: {text}", 30.0)
        ex = prop(rm(), "ActionExecutor")
        pump_until(lambda: bool(call(ex, "FinishedExecutingActions").IsCompleted),
                   f"console: {text}", 30.0)
        log("console", cmd=text, ok=bool(res.success), msg=str(res.msg))
        return bool(res.success), str(res.msg)

    def checksum_now(self, entry):
        """The checksum `entry` (one of self.checksums) would have if it were
        taken now: ChecksumTracker::ObtainAndTrackChecksum (RVA 0x6c8f0
        IL_000c-001b) hashes NetFullCombatState.FromRun(its run state, the
        action) with GenerateChecksum (RVA 0x6cfec: XxHash32 of the state
        as written). Returns (value, state)."""
        tracker = prop(rm(), "ChecksumTracker")
        run_state = tracker.GetType().GetField("_runState", ALL).GetValue(tracker)
        state = find("NetFullCombatState").GetMethod("FromRun", ALL).Invoke(
            None, Array[Object]([run_state, entry.get("action")]))
        gen = next(m for m in tracker.GetType().GetMethods(ALL) if str(m.Name) == "GenerateChecksum"
                   and str(m.GetParameters()[0].ParameterType.Name) == "NetFullCombatState")
        return int(str(gen.Invoke(tracker, Array[Object]([state])))), state

    def select_globally(self, cards):
        """Have the next card selection answered as the global selector,
        taking `cards` (ids): no choice id reserved, no pause for a choice,
        no resume (CardSelectCmd/<FromChooseACardScreen>d__16 RVA 0x3e58c0
        IL_0073-00ee, before ReserveChoiceId at IL_0104). Returns the scope
        to Dispose once the action has finished."""
        self.global_pick = set(cards)
        return self._push_selector.Invoke(None, Array[Object]([self._selector, False]))

    @staticmethod
    def next_action_id():
        return int(str(prop(prop(rm(), "ActionQueueSet"), "NextActionId")))

    @staticmethod
    def dispose(scope):
        call(scope, "Dispose")

    @staticmethod
    def card_pile(action):
        """The pile (PileType name) a card play's card is in, or None."""
        if str(action.GetType().Name) != "PlayCardAction":
            return None
        card = call(prop(action, "NetCombatCard"), "ToCardModel")
        pile = prop(card, "Pile")
        return None if pile is None else str(prop(pile, "Type"))

    def energy_short(self, action):
        """For a card play the player cannot pay for: (card id, energy it
        spends, energy now). None for anything else. PlayerCombatState.
        HasEnoughResourcesFor is CardModel::CanPlay's energy test (RVA
        0x7dca8 IL_005a-0068)."""
        if str(action.GetType().Name) != "PlayCardAction":
            return None
        card = call(prop(action, "NetCombatCard"), "ToCardModel")
        pcs = prop(self.player, "PlayerCombatState")
        args = Array[Object]([card, None])
        ok = pcs.GetType().GetMethod("HasEnoughResourcesFor", ALL).Invoke(pcs, args)
        if bool(ok) or "Energy" not in str(args[1]):
            return None
        cost = int(call(prop(card, "EnergyCost"), "GetAmountToSpend"))
        return str(prop(prop(card, "Id"), "Entry")), cost, int(prop(pcs, "Energy"))

    def _reload_run_rng(self):
        """Give the run a new RunRngSet, as a mid-fight reload does, leaving
        whatever holds the old one drawing from it.

        Two things keep a reference rather than reading RunState.Rng when
        they draw. A monster draws its moves from the RunRngSet it was made
        with (CombatState::CreateCreature RVA 0x137074 IL_0013-001e stores
        it in MonsterModel._runRng; MonsterModel::RollMove RVA 0x825c8
        IL_0010-001a draws its MonsterAi). The "?" room roll draws from the
        UnknownMapPoint Rng its odds were made with (RunState::
        FromSerializable RVA 0x4e464 IL_00b1-00b6; AbstractOdds::.ctor RVA
        0x61755 stores it, UnknownMapPointOdds::Roll RVA 0x61e90 IL_00b5
        draws). A checksum reads RunState.Rng (NetFullCombatState::FromRun
        RVA 0x119988 IL_003e-0049).

        After a reload those draws stop showing. Across 149 reload fights
        the recorded MonsterAi counter never moves again in that fight,
        though monsters go on choosing moves, while Shuffle and
        CombatTargets do (XJ66KUKD49XN floor 22: three Exoskeletons rolling
        every turn before the reload, the counter at 8 for four turns
        after). ZGFRX9YJV929 rolls its floor 7 "?" room after a floor 6
        reload without UnknownMapPoint moving. The old set goes on from the
        checkpoint's state: drawing on from where the abandoned turns left
        it matches 16 of 384KEV0PX764 floor 5's 55 checksums, from the
        checkpoint all 55. Monsters made later, in this fight or the next,
        take the new set, so the next fight starts from the MonsterAi state
        the reload left the run (XJ66KUKD49XN floor 11)."""
        st = prop(rm(), "State")
        new = find("RunRngSet").GetMethod("FromSave", ALL).Invoke(
            None, Array[Object]([call(prop(st, "Rng"), "ToSerializable")]))
        st.GetType().GetField("<Rng>k__BackingField", ALL).SetValue(st, new)
        self.odds_stale = True

    def continue_run(self):
        """Do to the run's random state what a save-and-quit and continue
        does: rebind the holders of a RunRngSet's Rngs to the run's own.

        Two out-of-combat holders keep an Rng they were given rather than
        reading RunState.Rng when they draw, and are made only for a new run
        or from a save. The "?" odds (RunState::CreateForNewRun RVA 0x4e3a4
        IL_0015-001a; RunOddsSet::FromSerializable RVA 0x61cd8, its Rng from
        RunState::FromSerializable RVA 0x4e464 IL_00b1-00b6) and the treasure
        relic picker (RunManager::InitializeShared RVA 0x4bd24 passes
        TreasureRoomRelics to TreasureRoomRelicSynchronizer::.ctor; its
        BeginRelicPicking RVA 0x72718 IL_007e-0083 rolls the rarity from it).
        The save holds RunState.Rng. So after a reload the visible
        UnknownMapPoint and TreasureRoomRelics counters stay put until the
        player continues a saved run (80DUXNMVL72T: both still 0 at floor
        24 after "?" rooms and a chest, TreasureRoomRelics 1 after floor 26's
        chest once its "?" counter moves again). Captures do not record a
        continue: CaptureReplay places it from the counters at the next
        captured fight."""
        st = prop(rm(), "State")
        rngs = prop(st, "Rng")
        odds = prop(prop(st, "Odds"), "UnknownMapPoint")
        find("AbstractOdds").GetField("_rng", ALL).SetValue(odds, prop(rngs, "UnknownMapPoint"))
        sync = prop(rm(), "TreasureRoomRelicSynchronizer")
        sync.GetType().GetField("_rng", ALL).SetValue(sync, prop(rngs, "TreasureRoomRelics"))
        self.odds_stale = False

    def order_deck_like(self, saved):
        """Put the deck in a save's order when it holds the same cards (by id,
        upgrades, enchantment and floor added); a shuffle depends on it. The
        .run records what joined the deck, not where. Returns whether it
        moved, and the cards only ours has and only the save has."""
        deck = prop(self.player, "Deck")
        cards = deck.GetType().GetField("_cards", ALL).GetValue(deck)
        ours = list(cards)

        def key(c):
            o = card_obs(c)
            return (o["id"], o["upgrades"], o.get("enchantment"), o.get("floor"))
        want = [("CARD." + c["id"], c.get("upgrade_level") or 0,
                 ("ENCHANTMENT." + (c["enchantment"]["id"] if isinstance(c["enchantment"], dict)
                                    else c["enchantment"])) if c.get("enchantment") else None,
                 c.get("floor_added_to_deck")) for c in saved]
        import collections
        have = collections.Counter(key(c) for c in ours)
        need = collections.Counter(want)
        if have != need:
            return False, sorted(map(str, (have - need).elements())), \
                sorted(map(str, (need - have).elements()))
        if [key(c) for c in ours] == want:
            return False, [], []
        left = list(ours)
        cards.Clear()
        for w in want:
            c = next(c for c in left if key(c) == w)
            left.remove(c)
            cards.Add(c)
        return True, [], []

    def load_rng_like(self, saved_run, saved_player):
        """Set the run's and the player's Rngs to a save's (each stream's
        counter and xoshiro state, as Rng::LoadFromSerializable RVA 0x5eaed
        loads them), keeping the objects so holders of them see the change.
        A fight played in kill mode draws less than the played one did
        (QY09W8XRP433: Shuffle 283 entering floor 17 where the player's game
        was at 309), and every later fight would start from that. Returns
        the streams that moved, as "Name: ours -> saved"."""
        moved = []
        for owner, saved in ((prop(prop(rm(), "State"), "Rng"), saved_run),
                             (prop(self.player, "PlayerRng"), saved_player)):
            if not saved:
                continue
            rngs = owner.GetType().GetField("_rngs", ALL).GetValue(owner)
            for kv in rngs:
                name = str(kv.Key)
                if name not in (saved.get("counters") or {}) or name not in (saved.get("states") or {}):
                    continue
                rng = kv.Value
                ser = call(rng, "ToSerializable")
                t = ser.GetType()
                state = [int(t.GetField(f"state{i}").GetValue(ser)) for i in range(4)]
                counter = int(t.GetField("counter").GetValue(ser))
                want_state = [int(x) for x in saved["states"][name]]
                want_counter = int(saved["counters"][name])
                if (counter, state) == (want_counter, want_state):
                    continue
                moved.append(f"{name}: {counter} -> {want_counter}")
                t.GetField("counter").SetValue(ser, Int32(want_counter))
                for i in range(4):
                    t.GetField(f"state{i}").SetValue(ser, UInt64(want_state[i]))
                call(rng, "LoadFromSerializable", ser)
        return moved

    def load_inventory_like(self, saved):
        """Make the deck, relics, HP, max HP and gold a save's player's where
        they differ, building each card the way CardModel::FromSerializable
        (RVA 0x7e31c) does: the canonical card's ToMutable, its floor, its
        enchantment (EnchantInternal, ModifyCard), one UpgradeInternal and
        FinalizeUpgradeInternal per level; it joins the run through
        RunState.AddCard and the deck through AddInternal, as
        Player::LoadInventory (RVA 0x116d30) adds a loaded deck. Relics are
        the canonical relics' ToMutable through AddRelicInternal. What a
        .run cannot drive (Crystal Sphere clicks, a continue in a shop)
        leaves these wrong for every later fight. Returns what moved."""
        import collections
        st = prop(rm(), "State")
        moved = []

        def ckey(c):
            o = card_obs(c)
            return (o["id"], o["upgrades"], o.get("enchantment"), o.get("floor"))

        def skey(c):
            e = c.get("enchantment")
            return ("CARD." + c["id"], c.get("upgrade_level") or 0,
                    ("ENCHANTMENT." + (e["id"] if isinstance(e, dict) else e)) if e else None,
                    c.get("floor_added_to_deck"))

        def make(c):
            card = call(model_by_id("CardModel", "CARD." + c["id"]), "ToMutable")
            if c.get("floor_added_to_deck") is not None:
                call(card, "set_FloorAddedToDeck", Int32(int(c["floor_added_to_deck"])))
            e = c.get("enchantment")
            if e:
                eid, amount = (e["id"], e.get("amount", 1)) if isinstance(e, dict) else (e, 1)
                ench = call(model_by_id("EnchantmentModel", "ENCHANTMENT." + eid), "ToMutable")
                call(card, "EnchantInternal", ench, System.Decimal(float(amount or 1)))
                call(prop(card, "Enchantment"), "ModifyCard")
                call(card, "FinalizeUpgradeInternal")
            for _ in range(int(c.get("upgrade_level") or 0)):
                call(card, "UpgradeInternal")
                call(card, "FinalizeUpgradeInternal")
            return card

        deck = prop(self.player, "Deck")
        ours = list(prop(deck, "Cards"))
        have = collections.Counter(map(ckey, ours))
        need = collections.Counter(map(skey, saved.get("deck") or []))
        if have != need and all(model_by_id("CardModel", "CARD." + c["id"]) is not None
                                for c in saved.get("deck") or []):
            remove = [m for m in deck.GetType().GetMethods(ALL) if str(m.Name) == "RemoveInternal"][0]
            add = [m for m in deck.GetType().GetMethods(ALL) if str(m.Name) == "AddInternal"][0]
            add_card = [m for m in st.GetType().GetMethods(ALL) if str(m.Name) == "AddCard"
                        and m.GetParameters().Length == 2][0]
            # Keep the cards both have (their props); order_deck_like then
            # puts the deck in the save's order.
            extra = have - need
            for c in ours:
                if extra[ckey(c)] > 0:
                    extra[ckey(c)] -= 1
                    remove.Invoke(deck, Array[Object]([c] + [p.DefaultValue if p.HasDefaultValue else False
                                                             for p in list(remove.GetParameters())[1:]]))
                    call(st, "RemoveCard", c)
            missing = need - have
            for c in saved["deck"]:
                if missing[skey(c)] > 0:
                    missing[skey(c)] -= 1
                    card = make(c)
                    add_card.Invoke(st, Array[Object]([card, self.player]))
                    add.Invoke(deck, Array[Object]([card, Int32(-1), False]))
            moved.append(f"deck: -{sorted(map(str, (have - need).elements()))} "
                         f"+{sorted(map(str, (need - have).elements()))}")
        relics = list(prop(self.player, "Relics"))
        had = [str(prop(r, "Id")) for r in relics]
        want = ["RELIC." + r["id"] for r in saved.get("relics") or []]
        if had != want and all(model_by_id("RelicModel", w) is not None for w in want):
            # Keep the relics both have (their counters and floors; a relic
            # once removed stays marked removed from the state, and its hooks
            # stop), take out the ones only we have, and put the ones only
            # the save has at their place.
            rem = [m for m in self.player.GetType().GetMethods(ALL) if str(m.Name) == "RemoveRelicInternal"][0]
            addr = [m for m in self.player.GetType().GetMethods(ALL) if str(m.Name) == "AddRelicInternal"][0]
            need = collections.Counter(want)
            for r in relics:
                rid = str(prop(r, "Id"))
                if need[rid] > 0:
                    need[rid] -= 1
                    continue
                rem.Invoke(self.player, Array[Object]([r] + [
                    p.DefaultValue if p.HasDefaultValue else False for p in list(rem.GetParameters())[1:]]))
            have_now = collections.Counter(str(prop(r, "Id")) for r in prop(self.player, "Relics"))
            for i, (w, sr) in enumerate(zip(want, saved.get("relics") or [])):
                if have_now[w] > 0:
                    have_now[w] -= 1
                    continue
                r = call(model_by_id("RelicModel", w), "ToMutable")
                if sr.get("floor_added") is not None:
                    call(r, "set_FloorAddedToDeck", Int32(int(sr["floor_added"])))
                addr.Invoke(self.player, Array[Object]([r, Int32(i)] + [
                    p.DefaultValue if p.HasDefaultValue else False for p in list(addr.GetParameters())[2:]]))
            moved.append(f"relics: -{[i for i in had if i not in want]} +{[w for w in want if w not in had]}")
        cr = prop(self.player, "Creature")
        for name, have_v, want_v, set_ in (
                ("max_hp", int(prop(cr, "MaxHp")), saved.get("max_hp"),
                 lambda v: call(cr, "SetMaxHpInternal", System.Decimal(v))),
                ("hp", int(prop(cr, "CurrentHp")), saved.get("current_hp"),
                 lambda v: call(cr, "SetCurrentHpInternal", System.Decimal(v))),
                ("gold", int(prop(self.player, "Gold")), saved.get("gold"), self.set_gold)):
            if want_v is not None and have_v != int(want_v):
                set_(int(want_v))
                moved.append(f"{name}: {have_v} -> {want_v}")
        return moved

    def load_grab_bags_like(self, player_bag, shared_bag):
        """Set the player's and the shared relic grab bags to a save's, as
        RelicGrabBag::LoadFromSerializable (RVA 0x4aaa0) refills each
        rarity's deque with the canonical relics. Returns what moved."""
        moved = []
        for label, bag, saved in (("grab bag", prop(self.player, "RelicGrabBag"), player_bag),
                                  ("shared grab bag", prop(prop(rm(), "State"), "SharedRelicGrabBag"),
                                   shared_bag)):
            if bag is None or not saved:
                continue
            deques = bag.GetType().GetField("_deques", ALL).GetValue(bag)
            for kv in deques:
                rarity, lst = str(kv.Key), kv.Value
                if rarity not in saved:
                    continue
                have = [str(prop(r, "Id")) for r in lst]
                want = ["RELIC." + r for r in saved[rarity]]
                if have == want or any(model_by_id("RelicModel", w) is None for w in want):
                    continue
                lst.Clear()
                for w in want:
                    lst.Add(model_by_id("RelicModel", w))
                moved.append(f"{label} {rarity}: -{[h for h in have if h not in want]} "
                             f"+{[w for w in want if w not in have]}")
        return moved

    def load_relic_props_like(self, saved):
        """Set the relics' saved counters to a save's (the `props` of each
        relic, by id in order): what a relic counts across fights, which a
        fight played in kill mode does not count (QY09W8XRP433: Tuning
        Fork's SkillsPlayed 6 here, 3 in the player's game). Returns what
        moved."""
        moved = []
        ours = [r for r in prop(self.player, "Relics")]
        used = set()
        for sr in saved or []:
            props = sr.get("props")
            if not props:
                continue
            r = next((r for i, r in enumerate(ours) if i not in used
                      and str(prop(r, "Id")) == "RELIC." + sr["id"]), None)
            if r is None:
                continue
            used.add(ours.index(r))
            for name, value in props.items():
                p = r.GetType().GetProperty(name, ALL)
                if p is None or not p.CanWrite or not isinstance(value, (int, bool)):
                    continue
                have = p.GetValue(r)
                if str(have) == str(value) or (isinstance(value, bool) and bool(have) == value):
                    continue
                typed = {"Int32": Int32, "Boolean": System.Boolean, "Decimal": System.Decimal}.get(
                    str(p.PropertyType.Name))
                if typed is None:
                    continue
                p.SetValue(r, typed(value))
                moved.append(f"{sr['id']}.{name}: {have} -> {value}")
        return moved

    def load_potions_like(self, saved):
        """Fill the belt as a save has it ({id, slot} each). A potion the
        record cannot name (one traded or thrown away where several fit)
        leaves the belt wrong for every later fight. Returns what moved."""
        slots = list(prop(self.player, "PotionSlots"))
        ours = {i: str(prop(p, "Id")) for i, p in enumerate(slots) if p is not None}
        want = {int(p["slot"]): "POTION." + p["id"] for p in saved or []}
        if ours == want or any(i >= len(slots) for i in want):
            return []
        for p in [p for p in slots if p is not None]:
            call(self.player, "RemovePotionInternal", p)
        add = [m for m in self.player.GetType().GetMethods(ALL) if str(m.Name) == "AddPotionInternal"][0]
        for i, pid in sorted(want.items()):
            potion = call(model_by_id("PotionModel", pid), "ToMutable")
            rest = [pa.DefaultValue if pa.HasDefaultValue else False
                    for pa in list(add.GetParameters())[2:]]
            add.Invoke(self.player, Array[Object]([potion, Int32(i)] + rest))
        return [f"potions: {sorted(ours.values())} -> {sorted(want.values())}"]

    def load_act_rooms(self, acts):
        """Set each act's events, encounters, boss and ancient to a save's
        (SerializableActModel.rooms, as RoomSet::FromSave RVA 0x597ac reads
        them), keeping how far into each list the run is. ActModel::
        GenerateRooms (RVA 0x7a9e0) drops events whose epoch is not revealed
        (IL_0029-00ac) before the shuffle that also orders the encounters,
        so the unlocks at the run's start decide every list; a capture's
        profile is the player's later one (QY09W8XRP433: SLIMES_WEAK second
        in the save, SHRINKER_BEETLE_WEAK with its profile). Returns the
        acts whose lists changed."""
        def model(kind, entry):
            return model_by_id(f"{kind.title()}Model", f"{kind}.{entry}")

        changed = []
        for i, (act, saved) in enumerate(zip(list(prop(self.run, "Acts")), acts)):
            rs = act.GetType().GetField("_rooms", ALL).GetValue(act)
            t = rs.GetType()
            r = saved["rooms"]
            before = None
            for field, key, kind in (("events", "event_ids", "EVENT"),
                                     ("normalEncounters", "normal_encounter_ids", "ENCOUNTER"),
                                     ("eliteEncounters", "elite_encounter_ids", "ENCOUNTER")):
                lst = t.GetField(field, ALL).GetValue(rs)
                old = [str(prop(m, "Id")) for m in lst]
                new = [model(kind, e) for e in r.get(key) or []]
                if any(m is None for m in new):
                    continue                    # an id this build does not have
                if old != [f"{kind}.{e}" for e in r.get(key) or []]:
                    before = field
                lst.Clear()
                for m in new:
                    lst.Add(m)
            for field, key, kind in (("_boss", "boss_id", "ENCOUNTER"),
                                     ("_ancient", "ancient_id", "EVENT")):
                f = t.GetField(field, ALL)
                if f is not None and r.get(key):
                    m = model(kind, r[key])
                    if m is not None:
                        f.SetValue(rs, m)
            if before:
                changed.append(i)
        return changed

    def rng_counter(self, name):
        """A counter of the run's own RunRngSet, as a checksum reads it."""
        rng = prop(prop(prop(rm(), "State"), "Rng"), name)
        return int(find("Rng").GetField("_counter", ALL).GetValue(rng))

    @staticmethod
    def _awaiting_choice(qset, action_id):
        """Whether the action with this id is paused for a player choice: the
        test ResumeActionWithoutSynchronizing makes (TryGetAction, then
        State == GatheringPlayerChoice, RVA 0x10fb04 IL_002b-0039)."""
        m = [m for m in qset.GetType().GetMethods(ALL) if str(m.Name) == "TryGetAction"][0]
        args = Array[Object]([action_id, None, None])
        if not bool(m.Invoke(qset, args)) or args[1] is None:
            return False
        return str(prop(args[1], "State")) == "GatheringPlayerChoice"

    def recorded_choice(self, options):
        """Answer a card selection from the next PlayerChoice in the recording."""
        rp = self.replay
        events = rp["events"]
        k = next((j for j in range(rp["i"], len(events))
                  if j not in rp["used"] and str(events[j].eventType) == "PlayerChoice"), None)
        if k is None:
            rp["problems"].append("a card selection with no recorded choice")
            return []
        rp["used"].add(k)
        res = _nv(events[k].playerChoiceResult)
        kind = str(res.type)
        if kind == "CombatCard":
            want = [call(c, "ToCardModelOrNull") for c in res.combatCards]
        elif kind == "Index":
            return [int(i) for i in res.indexes]
        elif kind == "DeckCard":
            deck = list(prop(prop(self.player, "Deck"), "Cards"))
            want = [deck[int(prop(c, "DeckIndex"))] for c in res.deckCards]
        else:
            rp["problems"].append(f"recorded choice of type {kind} not mapped")
            return []
        picks = []
        for w in want:
            j = next((j for j, o in enumerate(options)
                      if System.Object.ReferenceEquals(o, w) and j not in picks), None)
            if j is None:
                rp["problems"].append("a recorded choice names a card not offered")
                continue
            picks.append(j)
        return picks

    def disarm_replay(self):
        rp, self.replay = self.replay, None
        if rp is not None:
            rp["checksums"] = self.checksums[rp["checksum_start"]:]
        return rp

    def _kill_all(self):
        _kill_all_enemies()
        # Killed from outside an action, the win is seen only when the turn
        # loop next runs; in play the last hit lands inside a PlayCardAction.
        # Ending the turn hands control back to the loop, which closes combat.
        if bool(prop(combat_manager(), "IsInProgress")):
            pcs = prop(self.player, "PlayerCombatState")
            end_ctor = [c for c in find("EndPlayerTurnAction").GetConstructors(ALL)
                        if not c.IsStatic][0]
            run_action(end_ctor.Invoke(Array[Object](
                [self.player, Int32(int(prop(pcs, "TurnNumber")))])), "end turn after kill")

    def map_graph(self):
        """{(col, row): {"type", "children": [(col, row)]}} for the current act."""
        amap = prop(self.run, "Map")
        points = list(call(amap, "GetAllMapPoints")) + [
            p for p in (prop(amap, "StartingMapPoint"), prop(amap, "BossMapPoint"),
                        prop(amap, "SecondBossMapPoint")) if p is not None]
        return {_coord(p): {"type": str(prop(p, "PointType")),
                            "children": [_coord(k) for k in prop(p, "Children")]}
                for p in points}

    def free_travels(self):
        """Moves left to any point of the next row (Winged Boots: three,
        WingedBoots::get_IsUsedUp RVA 0x9e193)."""
        for r in prop(self.player, "Relics"):
            if str(prop(r, "Id")) == "RELIC.WINGED_BOOTS":
                return max(0, 3 - int(r.GetType().GetField("_timesUsed", ALL).GetValue(r)))
        return 0

    def current_coord(self):
        p = prop(self.run, "CurrentMapPoint")
        return None if p is None else _coord(p)

    def set_hp(self, hp):
        cr = prop(self.player, "Creature")
        call(cr, "SetCurrentHpInternal", System.Decimal(int(hp)))

    def remove_card(self, card_id):
        """Take one card with this id out of the deck (no hooks): replay only,
        for what a fight played in kill mode would have taken (a thief)."""
        deck = prop(self.player, "Deck")
        for c in list(prop(deck, "Cards")):
            if str(prop(c, "Id")) == card_id:
                m = [m for m in deck.GetType().GetMethods(ALL) if str(m.Name) == "RemoveInternal"][0]
                rest = [p.DefaultValue if p.HasDefaultValue else False for p in list(m.GetParameters())[1:]]
                m.Invoke(deck, Array[Object]([c] + rest))
                return True
        return False

    def use_potion(self, potion_id):
        """Drink a belt potion out of combat through the game's own
        UsePotionAction (as the belt's view enqueues it, WasEnqueuedInCombat
        false), if it is usable then (PotionModel.Usage AnyTime): Foul
        Potion's gold, Fruit Juice's max HP. False if it was not drunk."""
        slots = list(prop(self.player, "PotionSlots"))
        for i, p in enumerate(slots):
            if p is None or str(prop(p, "Id")) != potion_id:
                continue
            if str(prop(p, "Usage")) != "AnyTime":
                return False
            ctor = [c for c in find("UsePotionAction").GetConstructors(ALL)
                    if not c.IsStatic and c.GetParameters().Length == 5][0]
            action = ctor.Invoke(Array[Object]([self.player, UInt32(i), None, None, False]))
            return run_action(action, f"use {potion_id}") == "Finished"
        return False

    def remove_potion(self, potion_id):
        """Take one potion with this id off the belt (no hooks): replay only."""
        for p in prop(self.player, "Potions"):
            if p is not None and str(prop(p, "Id")) == potion_id:
                call(self.player, "RemovePotionInternal", p)
                return True
        return False

    # Relics whose AfterObtained upgrades random deck cards: the deck's
    # upgradable cards of one type (WarPaint/<>c::<AfterObtained>b__6_0 RVA
    # 0x333f6e: Type == 2, Skill; Whetstone's RVA 0x333f98: Type == 1,
    # Attack), StableShuffle on RunState.Rng.Niche, Take(DynamicVars.Cards)
    # (WarPaint::AfterObtained RVA 0x9dd50 IL_000c-0070, Whetstone RVA
    # 0x9de24 the same).
    UPGRADE_ON_OBTAIN = {"WarPaint": "Skill", "Whetstone": "Attack"}

    def predict_upgrades(self, relic_i, card_i=None, card_id=None):
        """The cards the relic at rewards option `relic_i` would upgrade if
        taken now, after the card `card_id` from option `card_i` when given:
        its own shuffle on a copy of Niche. None for any other relic.
        StableShuffle (ListExtensions RVA 0x1131a4) sorts before shuffling,
        so deck order does not matter, only which cards are in it."""
        import clr
        from MegaCrit.Sts2.Core.Models import CardModel
        from System.Collections.Generic import List
        relic = prop(self._offered[relic_i], "Relic")
        kind = self.UPGRADE_ON_OBTAIN.get(str(relic.GetType().Name))
        if kind is None:
            return None
        n = int(prop(prop(prop(relic, "DynamicVars"), "Cards"), "IntValue"))
        cards = list(prop(prop(self.player, "Deck"), "Cards"))
        if card_i is not None:
            cards += [c for c in prop(self._offered[card_i], "Cards")
                      if str(prop(c, "Id")) == card_id][:1]
        pool = List[CardModel]()
        for c in cards:
            if str(prop(c, "Type")) == kind and bool(prop(c, "IsUpgradable")):
                pool.Add(c)
        niche = prop(prop(self.run, "Rng"), "Niche")
        copy = System.Activator.CreateInstance(niche.GetType(),
                                               Array[Object]([call(niche, "ToSerializable")]))
        shuffle = [m for m in find("ListExtensions").GetMethods(ALL)
                   if str(m.Name) == "StableShuffle"][0].MakeGenericMethod(clr.GetClrType(CardModel))
        shuffle.Invoke(None, Array[Object]([pool, copy]))
        return [str(prop(pool[i], "Id")) for i in range(min(n, pool.Count))]

    def set_gold(self, gold):
        _method(find("Player"), "set_Gold").Invoke(self.player, Array[Object]([Int32(int(gold))]))

    def won(self):
        return int(prop(rm(), "WinTime")) > 0

    def over(self):
        return bool(prop(self.run, "IsGameOver")) or self.won()

    # ------------------------------------------------------------------ rooms
    def travel(self):
        run = self.run
        point = prop(run, "CurrentMapPoint")
        # A fresh act (no Neow) starts in a MapRoom with no point yet: the only
        # move is onto the act's starting point.
        # MapTravel::GetTravelablePointsFrom (RVA 0xfa860): the point's
        # children, or its whole next row while Hook.ShouldAllowFreeTravel
        # (Winged Boots, three times). The boss is in no row, so from the
        # last row its child is the way on either way.
        if point is None:
            children = [prop(prop(run, "Map"), "StartingMapPoint")]
        else:
            children = list(prop(point, "Children"))
            children += [p for p in call_static(find("MapTravel"), "GetTravelablePointsFrom", run, point)
                         if p not in children]
        if not children:
            return False
        coords = [p.GetType().GetField("coord", ALL).GetValue(p) for p in children]
        opts = [{"type": str(prop(p, "PointType")), "col": int(c.col), "row": int(c.row)}
                for p, c in zip(children, coords)]
        i = self.ask("map", opts)
        if hasattr(self.policy, "before_enter"):
            self.policy.before_enter(self, int(prop(run, "TotalFloor")) + 1)
        await_task(call(rm(), "EnterMapCoord", coords[i]), f"EnterMapCoord {coords[i]}")
        return True

    def event_step(self):
        """Resolve the current event one option at a time until it finishes."""
        es = prop(rm(), "EventSynchronizer")
        shopped = False
        for _ in range(30):
            ev = call(es, "GetLocalEvent")
            # FakeMerchant has no options: the view opens its MerchantInventory
            # (made in BeforeEventStarted, RVA 0xc94f8 IL_000c-0018), and
            # OnEventFinished (RVA 0xc9594) records what is left in it.
            inv_p = ev.GetType().GetProperty("Inventory", ALL)
            if inv_p is not None and not shopped and inv_p.GetValue(ev) is not None:
                shopped = True
                self.shop_step(inv=inv_p.GetValue(ev))
            if bool(prop(ev, "IsFinished")):
                return
            options = list(prop(ev, "CurrentOptions"))
            if not options:
                raise TaskFailed(f"{prop(ev, 'Id')}: unfinished with no options "
                                 "(an option builder threw? see the [GAME] log)")
            opts = [{"key": str(prop(o, "TextKey")), "locked": bool(prop(o, "IsLocked")),
                     **({"relic": str(prop(prop(o, "Relic"), "Id"))}
                        if prop(o, "Relic") is not None else {}),
                     **({"vars": option_vars(o)} if option_vars(o) else {}),
                     # What the run history names the pick, when not its title
                     # (DollRoom::OptionFromChoice RVA 0xc8788 IL_009c-00a1:
                     # the relic's title).
                     **({"history": str(prop(prop(o, "HistoryName"), "LocEntryKey"))}
                        if prop(o, "HistoryName") is not None else {})}
                    for o in options]
            i = self.ask("event", opts, event=str(prop(ev, "Id")))
            call(es, "ChooseLocalOption", Int32(i))
            pending = call(es, "AwaitPendingOptionTasks")
            try:
                pump_until(lambda: bool(pending.IsCompleted)
                           or _SPHERE_HOLDER.GetValue(None) is not None, "event option")
            except TaskFailed as e:
                raise TaskFailed(f"{e} (waiting in {' > '.join(await_chain(pending))})") from None
            grid = take_crystal_sphere()
            if grid is not None:
                self.crystal_sphere(grid)
            await_task(pending, "event option")
            room = prop(self.run, "CurrentRoom")
            if str(room.GetType().Name) == "CombatRoom":
                # EventModel.EnterCombatWithoutExitingEvent pushed a fight on
                # top of the event room.
                self.combat_step()
                if self.over() or not self._resume_event_after_combat(room):
                    return
        raise TaskFailed("event did not finish in 30 options")

    def crystal_sphere(self, grid):
        """Click for the policy until every divination is spent. The policy
        sees revealed cells only; a hidden cell's item is not observable."""
        from System import Enum
        tool_t = [t for t in asm.GetTypes() if str(t.Name) == "CrystalSphereToolType"][0]
        tools = {n: Enum.Parse(tool_t, n) for n in ("Small", "Big")}
        cells_f = grid.GetType().GetField("cells", ALL)
        for _ in range(100):
            if int(prop(grid, "DivinationCount")) <= 0:
                return
            cells = cells_f.GetValue(grid)
            flat = [cells.GetValue(x, y) for x in range(cells.GetLength(0))
                    for y in range(cells.GetLength(1))]
            hidden = [c for c in flat if bool(prop(c, "IsHidden"))]
            if not hidden:
                return
            revealed = [{"x": int(prop(c, "X")), "y": int(prop(c, "Y")),
                         "item": None if prop(c, "Item") is None
                         else str(prop(c, "Item").GetType().Name)}
                        for c in flat if not bool(prop(c, "IsHidden"))]
            opts = [{"x": int(prop(c, "X")), "y": int(prop(c, "Y")), "tool": t}
                    for c in hidden for t in tools]
            size = prop(grid, "GridSize")
            i = self.ask("crystal_sphere", opts,
                         sphere={"width": int(size.X), "height": int(size.Y),
                                 "divinations": int(prop(grid, "DivinationCount")),
                                 "revealed": revealed})
            o = opts[i]
            call(grid, "SetTool", tools[o["tool"]])
            await_task(call(grid, "CellClicked", hidden[i // len(tools)]), "crystal sphere click")
        raise TaskFailed("crystal sphere did not finish in 100 clicks")

    def _resume_event_after_combat(self, room):
        """Proceed after an event's fight resumes the event when the room stack
        holds it (<ProceedFromTerminalRewardsScreen>d__211: CurrentRoomCount > 1
        at IL_002b-0030, then IL_0050-0058)."""
        if int(prop(self.run, "CurrentRoomCount")) > 1 \
                and bool(prop(room, "ShouldResumeParentEventAfterCombat")) \
                and not self.over():
            await_task(call(rm(), "ResumePreviousRoom"), "resume event")
            if str(room.GetType().Name) == "CombatRoom" and \
                    str(prop(self.run, "CurrentRoom").GetType().Name) == "EventRoom":
                self.event_step()
            return True
        return False

    def rest_site_step(self):
        """Choose rest site options while any stay enabled. A choice clears
        the rest unless ShouldDisableRemainingRestSiteOptions says otherwise
        (RestSiteSynchronizer/<ChooseOption>d__31 IL_0327-0374), which
        Miniature Tent does (RVA 0x96f40): then each later choice may be
        declined (None) to leave."""
        sync = prop(rm(), "RestSiteSynchronizer")
        for again in range(8):
            options = list(call(sync, "GetLocalOptions"))
            opts = [{"id": str(prop(o, "OptionId")), "enabled": bool(prop(o, "IsEnabled"))}
                    for o in options]
            if not any(o["enabled"] for o in opts):
                return
            i = self.ask("rest", opts, **({"again": True} if again else {}))
            if i is None:
                return
            await_task(call(sync, "ChooseLocalOption", Int32(i)), "rest site option")

    def treasure_step(self):
        """NTreasureRoom/<OpenChest>d__26 (RVA 0x448b3c): DoNormalRewards
        (IL_0083), DoExtraRewardsIfNeeded (IL_0105); relic picking began on
        room entry."""
        room = prop(self.run, "CurrentRoom")
        await_task(call(room, "DoNormalRewards"), "treasure normal rewards")
        await_task(call(room, "DoExtraRewardsIfNeeded"), "treasure extra rewards")
        sync = prop(rm(), "TreasureRoomRelicSynchronizer")
        relics = list(prop(sync, "CurrentRelics") or [])
        i = self.ask("treasure", [{"relic": str(prop(r, "Id"))} for r in relics])
        if i is None:
            call(sync, "SkipRelicLocally")
            return
        from System import Action, Nullable
        from System.Collections.Generic import List
        from MegaCrit.Sts2.Core.Entities.TreasureRelicPicking import RelicPickingResult
        # PickRelicLocally -> OnPicked -> AwardRelics decides the outcome and
        # raises RelicsAwarded; the view grants it. NTreasureRoomRelicCollection/
        # <AnimateRelicAwards>d__31 (RVA 0x42496c, IL_0797-07fc): for every
        # result whose type is not Skipped (3), RelicCmd.Obtain(result.relic
        # .ToMutable(), result.player, -1). Headless, do that call here.
        results = []
        handler = Action[List[RelicPickingResult]](lambda rs: results.extend(list(rs)))
        call(sync, "add_RelicsAwarded", handler)
        try:
            call(sync, "PickRelicLocally", Nullable[Int32](Int32(i)))
        finally:
            call(sync, "remove_RelicsAwarded", handler)
        obtain = [m for m in find("RelicCmd").GetMethods(ALL) if str(m.Name) == "Obtain"
                  and m.GetParameters().Length == 3
                  and str(m.GetParameters()[0].ParameterType.Name) == "RelicModel"][0]
        for r in results:
            if int(r.GetType().GetField("type").GetValue(r)) == 3:
                continue
            relic = call(r.GetType().GetField("relic").GetValue(r), "ToMutable")
            owner = r.GetType().GetField("player").GetValue(r)
            await_task(obtain.Invoke(None, Array[Object]([relic, owner, Int32(-1)])),
                       "treasure relic")

    def shop_step(self, max_buys=12, inv=None):
        if inv is None:
            inv = call(prop(self.run, "CurrentRoom"), "GetLocalInventory")
        for _ in range(max_buys):
            stocked = [e for e in prop(inv, "AllEntries") if bool(prop(e, "IsStocked"))]
            entries = [e for e in stocked if bool(prop(e, "EnoughGold"))]
            i = self.ask("shop", [shop_obs(e) for e in entries],
                         stock=[shop_obs(e) for e in stocked])
            if i is None:
                return
            e = entries[i]
            wrapper = [m for m in e.GetType().GetMethods(ALL)
                       if str(m.Name) == "OnTryPurchaseWrapper"][0]
            args = [inv, False] + [True] * (wrapper.GetParameters().Length - 2)
            await_task(wrapper.Invoke(e, Array[Object](args)), "shop purchase")

    def combat_step(self, max_actions=1500):
        """Play the current fight to its end through PlayCardAction /
        EndPlayerTurnAction, then offer the rewards as the view would."""
        player = self.player
        pcs = prop(player, "PlayerCombatState")
        play_ctor = [c for c in find("PlayCardAction").GetConstructors(ALL)
                     if not c.IsStatic and c.GetParameters().Length == 2][0]
        end_ctor = [c for c in find("EndPlayerTurnAction").GetConstructors(ALL)
                    if not c.IsStatic][0]
        self.play_ctor, self.end_ctor = play_ctor, end_ctor
        pump_until(lambda: not combat_live() or str(prop(pcs, "Phase")) == "Play",
                   "opening turn")
        fighter = getattr(self.policy, "fighter", None)
        if self.replay is not None:
            # A recording that stops fitting the fight raises here and ends the
            # run: recovering from a half-run action reached native view code
            # (a segfault) when tried.
            self._feed_replay()
            if combat_live() and not bool(prop(prop(player, "Creature"), "IsDead")):
                self._kill_all()      # diverged: finish the fight, keep the run going
            self.last_replay = self.disarm_replay()
        elif getattr(self.policy, "combat_mode", None) == "kill":
            self._kill_all()
        elif fighter is not None:
            # The search plays the fight; whatever it hands back (a refusal,
            # a disagreement) the policy's own combat decisions finish.
            fighter.play(self)
        for _ in range(max_actions):
            if not combat_live():
                break
            moves = legal_moves(pcs)
            opts = [{"card": card_label(c), "hand_index": h,
                     "target": None if t is None else int(prop(t, "CombatId"))}
                    for c, h, t in moves]
            i = self.ask("combat", opts, combat=combat_obs(pcs))
            if i is None:
                if self.heal:
                    heal_full(player)
                turn = int(prop(pcs, "TurnNumber"))
                run_action(end_ctor.Invoke(Array[Object]([player, Int32(turn)])), "end turn")
                pump_until(lambda: not combat_live() or (
                    str(prop(pcs, "Phase")) == "Play" and int(prop(pcs, "TurnNumber")) > turn),
                    "next turn")
                continue
            card, _, target = moves[i]
            run_action(play_ctor.Invoke(Array[Object]([card, target])), f"play {card_label(card)}")
        else:
            raise TaskFailed("combat did not end within the action budget")
        pump_until(lambda: not bool(prop(combat_manager(), "IsInProgress")), "combat close")
        if bool(prop(prop(player, "Creature"), "IsDead")):
            return
        if self.heal:
            heal_full(player)
        # The view starts the rewards: NCombatUi::OnCombatWon (RVA 0x2c984f)
        # calls ShowRewards when Encounter.ShouldGiveRewards (IL_0002-0010),
        # which waits out death animations and then calls
        # CombatRoom::OfferRoomEndRewards (<ShowRewards>d__96 IL_023f).
        room = prop(self.run, "CurrentRoom")
        if bool(prop(prop(room, "Encounter"), "ShouldGiveRewards")):
            await_task(call(room, "OfferRoomEndRewards"), "OfferRoomEndRewards")


def _select_purpose():
    """What a card selection is for, named by the CardSelectCmd method that
    asked: "DeckForRemoval", "DeckForUpgrade", "DeckForTransformation",
    "HandForDiscard", "ChooseACardScreen", ... (None if none is on the stack).
    Each asks the selector from inside its own async state machine
    (CardSelectCmd/<FromDeckForRemoval>d__N::MoveNext), so the managed stack
    at the selector names it."""
    for frame in System.Diagnostics.StackTrace().GetFrames() or []:
        m = frame.GetMethod()
        t = None if m is None else m.DeclaringType
        name = "" if t is None else str(t.Name)
        if t is not None and t.DeclaringType is not None \
                and str(t.DeclaringType.Name) == "CardSelectCmd" and name.startswith("<From"):
            return name[len("<From"):name.index(">")]
    return None


def _headless_release_info():
    """Install ReleaseInfoManager's instance from release_info.json. Its
    constructor finds that file through Godot.OS (LoadConfig RVA 0x12b264),
    which bare CoreCLR lacks, and CombatReplayWriter::RecordInitialState
    (RVA 0x69928 IL_001c-0069) reads its Version and Commit. host.py serves
    NGame.GetGameVersion from the same file."""
    import json as _json
    import host as _host
    mgr_t = find("ReleaseInfoManager")
    field = mgr_t.GetField("_instance", ALL)
    if field.GetValue(None) is not None:
        return
    release = _json.loads((_host.GAME.parent / "release_info.json").read_text())
    info = System.Activator.CreateInstance(find("ReleaseInfo"))
    for key in ("Version", "Commit", "Branch"):
        if release.get(key.lower()) is not None:
            call(info, f"set_{key}", str(release[key.lower()]))
    from System.Runtime.CompilerServices import RuntimeHelpers
    mgr = RuntimeHelpers.GetUninitializedObject(mgr_t)
    mgr_t.GetField("<ReleaseInfo>k__BackingField", ALL).SetValue(mgr, info)
    field.SetValue(None, mgr)


def _nv(x):
    """A Nullable<T> field's value: pythonnet hands some over unwrapped."""
    return x.Value if hasattr(x, "HasValue") else x


def _coord(point):
    c = point.GetType().GetField("coord", ALL).GetValue(point)
    return (int(c.col), int(c.row))


def _kill_all_enemies():
    """Win the fight through the game's own CreatureCmd.Kill(creatures, force).
    REPLAY ONLY: a .run records no combat actions, so a replay ends each fight
    at once; combat RNG streams then differ from the recorded run."""
    from System.Collections.Generic import List
    from MegaCrit.Sts2.Core.Entities.Creatures import Creature
    kill = [m for m in find("CreatureCmd").GetMethods(ALL) if str(m.Name) == "Kill"
            and str(m.GetParameters()[0].ParameterType.Name) != "Creature"][0]
    for _ in range(20):
        if not combat_live():
            return
        cs = prop(prop(me(), "Creature"), "CombatState")
        alive = [e for e in prop(cs, "Enemies") if bool(prop(e, "IsAlive"))]
        if not alive:
            return
        lst = List[Creature]()
        for e in alive:
            lst.Add(e)
        await_task(kill.Invoke(None, Array[Object]([lst, True])), "kill enemies")
        pump_until(lambda: True, "settle")
    raise TaskFailed("enemies kept coming back after 20 kills")


def option_vars(option):
    """An event option's text variables (e.g. The Future of Potions' Rarity):
    what tells apart options that share a TextKey."""
    title = prop(option, "Title")
    if title is None:
        return {}
    out = {}
    for kv in prop(title, "Variables"):
        v = kv.Value
        for attr in ("StringValue", "BaseValue", "Value"):
            try:
                v = prop(v, attr)
                break
            except AttributeError:
                continue
        out[str(kv.Key)] = str(v)
    return out


def legal_moves(pcs):
    """(card, hand index, target creature or None) for every legal play."""
    out = []
    for h, c in enumerate(prop(prop(pcs, "Hand"), "Cards")):
        if not bool(call(c, "CanPlay")):
            continue
        if str(prop(c, "TargetType")) == "AnyEnemy":
            out += [(c, h, e) for e in prop(prop(c, "CombatState"), "HittableEnemies")
                    if bool(call(c, "CanPlayTargeting", e))]
        else:
            out.append((c, h, None))
    return out


def reward_obs(r):
    kind = str(r.GetType().Name)
    o = {"type": kind}
    try:
        if kind == "RelicReward":
            o["relic"] = str(prop(prop(r, "Relic"), "Id"))
        elif kind == "PotionReward":
            o["potion"] = str(prop(prop(r, "Potion"), "Id"))
        elif kind == "GoldReward":
            o["gold"] = int(prop(r, "Amount"))
        elif kind == "CardReward" and bool(prop(r, "IsPopulated")):
            o["cards"] = [str(prop(c, "Id")) for c in prop(r, "Cards")]
        elif kind == "SpecialCardReward":
            card = r.GetType().GetField("_card", ALL).GetValue(r)
            if card is not None:
                o["card"] = str(prop(card, "Id"))
    except AttributeError:
        pass
    return o


def shop_obs(e):
    kind = str(e.GetType().Name)
    o = {"cost": int(prop(e, "Cost"))}
    if kind == "MerchantCardEntry":
        o.update(kind="card", item=card_label(prop(prop(e, "CreationResult"), "Card")))
    elif kind == "MerchantRelicEntry":
        o.update(kind="relic", item=str(prop(prop(e, "Model"), "Id")))
    elif kind == "MerchantPotionEntry":
        o.update(kind="potion", item=str(prop(prop(e, "Model"), "Id")))
    else:
        o.update(kind="card_removal", item=None)
    return o


def net_id(player):
    return UInt64(int(str(prop(player, "NetId"))))


def run_action(action, label, timeout_s=15.0):
    """Enqueue a player action on the real input queue and pump until it resolves."""
    R = rm()
    call(prop(R, "ActionQueueSynchronizer"), "EnqueueAction", action, net_id(me()))
    ex = prop(R, "ActionExecutor")
    t0 = time.time()
    while time.time() - t0 < timeout_s:
        _tick(ex, label)
        st = str(prop(action, "State"))
        if st in ("Finished", "Canceled"):
            return st
        _idle(0.002)
    raise TaskFailed(f"{label}: action stuck in state {prop(action, 'State')}")


def combat_manager():
    return call_static(find("CombatManager"), "get_Instance")


def combat_live():
    cm = combat_manager()
    return bool(prop(cm, "IsInProgress")) and not bool(prop(cm, "IsOverOrEnding"))


def pump_until(pred, label, timeout_s=30.0):
    ex = prop(rm(), "ActionExecutor")
    t0 = time.time()
    while not pred():
        _tick(ex, label)
        if pred():
            break
        if time.time() - t0 > timeout_s:
            raise TaskFailed(f"{label}: timed out")
        _idle(0.002)


def heal_full(player):
    """COVERAGE ONLY (--heal): not game behaviour."""
    cr = prop(player, "Creature")
    if not bool(prop(cr, "IsDead")):
        call(cr, "SetCurrentHpInternal", System.Decimal(int(prop(cr, "MaxHp"))))


def main():
    global VERBOSE
    ap = argparse.ArgumentParser()
    ap.add_argument("--seed", default="SPIKE00001")
    ap.add_argument("--character", default="Ironclad")
    ap.add_argument("--ascension", type=int, default=10)
    ap.add_argument("--floors", type=int, default=80)
    ap.add_argument("--policy-seed", type=int, default=0)
    ap.add_argument("--heal", action="store_true",
                    help="restore HP each turn (coverage only)")
    ap.add_argument("--trace-out", help="write the decision trace here")
    ap.add_argument("--replay-trace", help="replay this trace instead of a policy")
    ap.add_argument("--quiet", action="store_true")
    args = ap.parse_args()
    VERBOSE = not args.quiet
    policy = RandomPolicy(args.policy_seed)
    if args.replay_trace:
        rec = json.load(open(args.replay_trace))
        args.seed, args.character, args.ascension, args.heal = (
            rec["seed"], rec["character"], rec["ascension"], rec["heal"])
        policy = TracePolicy(rec["trace"])
    env = RunEnv(args.character, args.ascension, args.seed, heal=args.heal)
    result = env.play(policy, args.floors)
    if args.replay_trace and policy.i != len(policy.trace):
        raise BadChoice(f"replay used {policy.i} of {len(policy.trace)} decisions")
    if args.trace_out:
        json.dump({"seed": args.seed, "character": args.character,
                   "ascension": args.ascension, "heal": args.heal,
                   "result": result, "trace": env.trace},
                  open(args.trace_out, "w"))
    print("RESULT " + json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
