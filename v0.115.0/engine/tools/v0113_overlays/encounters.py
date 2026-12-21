"""v0.113.0 encounter rosters (#4181): no registry row changes.

Every one of the 32 encounters the bump touched was diffed v0.111.0 against
v0.113.0 (`GenerateMonsters` and siblings, with metadata tokens, branch
offsets and local slots normalized). Outside the Dread run mode none changes
a roster, and the Dread differences need no registry row either (#4285): the
roster builders read the run mode from `EncounterCtx::dread`.

* 29 differ only in the `ValueTuple<MonsterModel, string>` TypeSpec token of
  their `stelem` (the generic-instantiation table was renumbered).
* `KaiserCrabBoss` and `QueenBoss` add a Dread-only `GetDominion` and the
  same token ripple.
* `TheKinBoss` (`GenerateMonsters` RVA 0xe19c8) builds a third follower and a
  third slot only under `AscensionHelper.IsDread`; outside it the two
  followers take `KinFollower.Index` 0 and 1, which open on POWER_DANCE_MOVE
  and QUICK_SLASH_MOVE exactly as v0.111.0's `StartsWithDance` did
  (`KinFollower::GenerateMoveStateMachine` RVA 0xc20d0 IL_00c2). The citation
  lives on `encounters::boss::build_the_kin_boss`, which builds the third
  follower (`Index` 2, BOOMERANG_MOVE) in a Dread run.

HP bands, spawn powers and Encounter-stream draw bounds are read from the
assembly by `dll_content` and need no overlay.
"""

VOCABULARY = {}
STEP_KIND_FAMILIES = {}
REMOVED = {}


def apply(registry):
    del registry
