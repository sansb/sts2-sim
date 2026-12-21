"""The version-impact scanner's pure parts (#4182).

`compare_managed_assemblies.py` decides which method bodies a game update
changed. Two of its behaviours are easy to break silently, and both
over-reported the v0.111.0 -> v0.113.0 delta before #4182 fixed them:

- every token-carrying opcode must resolve its operand to a name, or the
  build-local token number makes an unchanged body read as changed;
- compiler ordinals (closures, state machines, cache fields) must be erased
  before pairing, or a renumbered lambda reads as one removed body plus one
  added body and its real change is never listed.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent / "tools"))

from compare_managed_assemblies import (  # noqa: E402
    AssemblyInventory, erase_ordinals, ordinal_body_delta)


def test_every_metadata_token_opcode_resolves_its_operand():
    # ECMA-335 Partition III: the opcodes whose operand is a metadata token.
    token_opcodes = {
        "box", "call", "callvirt", "castclass", "constrained.", "cpobj",
        "initobj", "isinst", "jmp", "ldelem", "ldelema", "ldfld",
        "ldflda", "ldftn", "ldobj", "ldsfld", "ldsflda", "ldstr",
        "ldtoken", "ldvirtftn", "mkrefany", "newarr", "newobj",
        "refanyval", "sizeof", "stelem", "stfld", "stobj", "stsfld",
        "unbox", "unbox.any",
    }
    assert token_opcodes <= AssemblyInventory.TOKEN_OPS


def test_erase_ordinals_maps_renumbered_compiler_names_together():
    pairs = [
        ("Foo/<>c__DisplayClass12_0::<Bar>b__0",
         "Foo/<>c__DisplayClass13_0::<Bar>b__0"),
        ("Foo/<AfterPlay>d__15::MoveNext", "Foo/<AfterPlay>d__17::MoveNext"),
        ("Foo/<>c::<Setup>b__4_2", "Foo/<>c::<Setup>b__5_1"),
        ("Foo/<>c::<>9__4_2", "Foo/<>c::<>9__6_0"),
        ("Foo::<Run>g__Local|3_0", "Foo::<Run>g__Local|7_1"),
        ("Foo/<Bar>d__2::<x>5__3", "Foo/<Bar>d__9::<x>5__1"),
    ]
    for before, after in pairs:
        assert erase_ordinals(before) == erase_ordinals(after)
    # A real rename is not an ordinal.
    assert erase_ordinals("Foo/<AfterPlay>d__1::MoveNext") != \
        erase_ordinals("Foo/<BeforePlay>d__1::MoveNext")


def _inventory(bodies):
    # name -> (raw digest, ordinal-erased digest)
    return {"bodies": {k: raw for k, (raw, _) in bodies.items()},
            "ordinal_bodies": {k: erased for k, (_, erased) in bodies.items()}}


def test_ordinal_delta_pairs_renamed_bodies_and_compares_their_il():
    old = _inventory({
        "T/<A>d__1::MoveNext": ("r1", "e1"),   # renumbered, same IL
        "T/<B>d__2::MoveNext": ("r2", "e2"),   # renumbered, IL changed
        "T::Same": ("r3", "e3"),               # untouched
        "T::Gone": ("r4", "e4"),
    })
    new = _inventory({
        "T/<A>d__5::MoveNext": ("r1b", "e1"),
        "T/<B>d__6::MoveNext": ("r2b", "e2-changed"),
        "T::Same": ("r3", "e3"),
        "T::New": ("r5", "e5"),
    })
    delta = ordinal_body_delta(old, new)
    assert delta == {
        "added": ["T::New"],
        "removed": ["T::Gone"],
        "changed": ["T/<B>d__#::MoveNext"],
        "ordinal_only": ["T/<A>d__#::MoveNext"],
    }


def test_ordinal_delta_compares_same_named_groups_as_multisets():
    # Two closures in one method share an erased name; swapping their
    # ordinals is not a change, altering one of them is.
    old = _inventory({
        "T/<>c__DisplayClass1_0::<M>b__0": ("a", "x"),
        "T/<>c__DisplayClass1_1::<M>b__0": ("b", "y"),
    })
    swapped = _inventory({
        "T/<>c__DisplayClass1_0::<M>b__0": ("b2", "y"),
        "T/<>c__DisplayClass1_1::<M>b__0": ("a2", "x"),
    })
    altered = _inventory({
        "T/<>c__DisplayClass1_0::<M>b__0": ("a", "x"),
        "T/<>c__DisplayClass1_1::<M>b__0": ("c", "z"),
    })
    name = "T/<>c__DisplayClass#::<M>b__#"
    assert ordinal_body_delta(old, swapped)["ordinal_only"] == [name]
    assert ordinal_body_delta(old, swapped)["changed"] == []
    assert ordinal_body_delta(old, altered)["changed"] == [name]
    assert ordinal_body_delta(old, old) == {
        "added": [], "removed": [], "changed": [], "ordinal_only": []}
