# DLL archive — game version snapshots

Local-only archive of the game's managed assemblies, one directory per
game version (`vX.Y.Z/`, matching `release_info.json`). Contents are
gitignored (about 106 MB per version) — only this README is tracked.

**Archive on EVERY game version bump, immediately, before anything
else.**

This is now checked rather than remembered: `dll archive check` runs daily on
the self-hosted runner and fails loudly if the installed build is unarchived,
or if an archived version string's installed `sts2.dll` no longer matches
(a depot rebuilt under an unchanged version is a different build). The
machine-readable record is `index.json` — version, sha256, release date, and
commit per build; `sim/v0.111.0/python/test_dll_archive_index.py` pins
that every admitted build is archived, because admission promises the DLL is
available for re-verification (I11).

Archive with the tool rather than by hand — it verifies the copy's hash and
writes the index entry:

```sh
python3 sim/dll-archive/archive_build.py --archive   # from the MAIN checkout
```
 Steam auto-updates in place and deletes the old build; v0.108
is unrecoverable because nobody archived it, which is why all v0.108
IL reads can never be re-verified against their source (see #309).

To archive the current install:

```sh
SRC="$HOME/Library/Application Support/Steam/steamapps/common/Slay the Spire 2/SlayTheSpire2.app/Contents/Resources"
VER=$(python3 -c "import json;print(json.load(open('$SRC/release_info.json'))['version'])")
DEST="sim/dll-archive/$VER"
mkdir -p "$DEST"
cp -R "$SRC/data_sts2_macos_arm64" "$DEST/"
cp "$SRC/release_info.json" "$DEST/"
shasum -a 256 "$SRC/data_sts2_macos_arm64/sts2.dll" "$DEST/data_sts2_macos_arm64/sts2.dll"
```

Run it from the MAIN repo checkout, not a disposable worktree — a
gitignored copy inside a worktree is deleted when the worktree is
cleaned up.

Archived versions:

- `v0.103.3/` — archived 2026-09-26 UTC (commit 460a0ece, built
  2026-05-29T13:36:05-07:00, main assembly hash 418053415,
  `release_info.json` sha256
  `2f3888abf6061dd97987f6970b217fb4766765c9bdd13ca69a373141361d9de1`,
  `sts2.dll` sha256
  `348523fa6a3dccbc0635d1068d306ca9549785c398eefbbda0c9b5219a6548a0`).
  Recovered retroactively, not from an install: the Steam console's
  `download_depot 2868840 2868842 4577611564181546473` fetched the
  public-branch macOS depot manifest SteamDB first saw 2026-05-29, and
  `archive_build.archive()` was pointed at that download. The ARM64 runtime
  subtree is 203 files and 104,339,264 bytes. It was the PUBLIC build while
  public-beta ran v0.104-v0.106.1. Those beta builds are what most
  late-May/early-June runs carry, and they are not recoverable this way:
  `download_depot` cannot name a branch, and the v0.106.1 beta manifest
  5855589493078469321 fails with "No connection". The same console path
  re-fetched v0.107.1's public manifest byte-identical to its archive below,
  which is the control for this method. No version-impact comparison was run;
  nothing is certified or admitted against this build.
- `v0.107.1/` — archived 2026-08-05 (commit 59260271, built
  2026-06-18T15:43:56-07:00, main assembly hash -1718063421, `sts2.dll`
  sha256
  `e7ceb80669bfaf5c8fccabaa126ae2bb283aba514be5b5b55612579cfd285f18`).
  Archived from the installed Steam default-branch build (public branch
  build 23811903, macOS depot 2868842 manifest 8653035385353091849) for
  #974 (mainline v0.107.1 support). Contains `data_sts2_macos_arm64/` +
  `release_info.json`, 105 MB.
- `v0.109.0/` — archived 2026-07-16 (commit c12f634d, sts2.dll sha256
  06c78d946ca70658e85abb28f6dc2ee0a023a4467faf0708ff542180fe5f4c82)
- `v0.109.1/` — archived 2026-07-26 (commit c8c577f6, sts2.dll sha256
  2cb39e2eee651743829abcc0df4dd9cd7e65f46287c7ca264481115c9602382f).
  The #625 version-impact check found the same 204-file release layout and
  zero managed type, field, method-signature, or CIL-body changes from
  v0.109.0; only `sts2.dll` differed.
- `v0.110.1/` — archived 2026-07-31 (commit db5d3552, main assembly hash
  348485714, `sts2.dll` sha256
  `5a8fb7eb62510a86fd03653b9210cd8f67b511b632331a1f174042de39c92bd9`).
  Installed and archived `release_info.json` files were byte-identical; the
  exact macOS ARM64 runtime subtrees were also byte-for-byte equal at 206
  files and 110,826,139 bytes. The managed assembly changed materially
  from v0.109.1: TypeDef 9,627 -> 9,737, Field 41,144 -> 41,563,
  MethodDef 50,854 -> 51,443, and parsed RVA bodies 50,080 -> 50,669
  (zero parse errors). A signature/token-normalized comparison recorded
  182 removed / 292 added types, 1,137 removed / 1,556 added fields,
  654 removed / 1,243 added methods, and 1,013 changed method bodies.
  The 50,080-body baseline is not comparable to #625's 43,794-body figure:
  #625 used its earlier per-type hash scanner, while Batch 202's normalized
  scanner enumerates the complete nonzero-RVA MethodDef universe. Within the
  Batch 202 scanner the like-for-like comparison is 50,080 -> 50,669, with
  zero parse errors on both assemblies.
  Batch 202 / #793 classified the behavior-bearing changes under #794 and
  its child issues; unlike the v0.109.1 point release, this archive must not
  be treated as behaviorally interchangeable with its predecessor.
- `v0.111.0/` — archived 2026-08-13 (commit 41cef1ea, built
  2026-08-13T17:39:18-07:00, main assembly hash 1172974615,
  `release_info.json` sha256
  `97c0cef5a032ff6ed0826c161f5b72778753e9645c3f6dfe9503b5c3d03a8530`,
  `sts2.dll` sha256
  `9cb4f1ad8c9f284aa8fec3122ffd6d780bbf543d875c817abdd12ff63fbf12b4`).
  Installed/archive release metadata and DLL are byte-identical; both runtime
  subtrees contain 206 files and 110,898,550 bytes. Batch 293 / #1214's
  normalized comparison covered TypeDef 9,737 -> 9,760, Field 41,563 ->
  41,712, MethodDef 51,443 -> 51,602, and parsed RVA bodies 50,669 ->
  50,816 with zero parse errors. It classified 207 removed / 230 added types,
  1,107 removed / 1,256 added fields, 746 removed / 905 added methods, and
  744 removed / 891 added / 1,842 changed normalized bodies. Current-build
  display-value extraction enumerated 596 cards, 221 relics, 48 potions,
  5 enchantments, and 596 color rows. It found 15 changed card rows, Regalite
  Block 6 -> 4, and Inky's removed Damage 1; the exact distinct build is
  shipped through `data/game_values.json`. Batches 294-298 completed the card,
  encounter, RNG/relic, Inky, and shared-combat remodels under
  #1215/#1216/#1218/#1222/#1217. Exact v0.111.0 combat is admitted with the
  archive remaining its immutable provenance source.
- `v0.111.1/` — archived 2026-11-24 (commit cc1f9462, built
  2026-11-13T12:26:17-08:00, main assembly hash 491555337,
  `release_info.json` sha256
  `389b93f84fff6f44e2c995e9b9f3fa3e5d97c1edf0de58f956cf40b253d23c3a`,
  `sts2.dll` sha256
  `0dba5816282c6483d9305032acbe1a9be1e5e31b505421834ef7d1e786c19abf`).
  Archived by `archive_build.py --archive` from the default (public) Steam
  branch on the CI Mac mini, while the beta branch was on v0.113.1. The
  runtime subtree is 206 files and 110,898,550 bytes; against v0.111.0 only
  `sts2.dll` differs, at the same size. The normalized
  `compare_managed_assemblies.py` scan against v0.111.0 found the same
  universe (TypeDef 9,760, Field 41,712, MethodDef 51,602, parsed RVA bodies
  50,816, zero parse errors) and no added, removed or changed types, fields,
  methods or bodies, raw or ordinal-erased. Only the module MVID differs, so
  this is a rebuild of v0.111.0 with no semantic IL change. Nothing is
  certified or admitted against this build yet.
- `v0.113.0/` — archived 2026-11-13 (commit 16ac0fe3, built
  2026-11-12T18:09:24+00:00, main assembly hash -1193471172,
  `release_info.json` sha256
  `38601177e63676f664cee1b4c0f619fa105cfd173940f20de7a4ba53bad37671`,
  `sts2.dll` sha256
  `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`).
  Archived by `archive_build.py --archive` from the installed Steam build;
  the runtime subtree is 206 files and 112,225,121 bytes. No v0.112.x build
  is archived; if one shipped, it is unrecoverable from an install. The normalized
  `compare_managed_assemblies.py` scan against v0.111.0 covered TypeDef
  9,760 -> 10,703, Field 41,712 -> 45,787, MethodDef 51,602 -> 56,255 and parsed RVA
  bodies 50,816 -> 55,445, with zero parse errors on both assemblies. It
  classified 704 removed / 1,647 added types, 5,398 removed / 9,473 added
  fields, 3,717 removed / 8,370 added methods, and 3,710 removed / 8,339
  added / 2,633 changed bodies. Paired by ordinal-erased name (#4182), the
  bodies are 531 removed / 4,994 added / 1,987 changed, with 2,863 that only
  renumbered. The first scan reported 3,817 changed bodies because five
  token-carrying opcodes went unresolved; #4182 fixed the scanner.
  The added models include a new character (`Fool`) with about 121 cards,
  17 relics, 3 potions, 2 monsters (`ByrdineMonster`, `Wuppy`), 5 events,
  41 powers and a new `Models.Dread` namespace. The version-impact triage
  (`sim/meta/version-impact/v0.113.0.json`, per-type verdicts in
  `v0.113.0-classification.json`) classified every changed body; the gaps
  it found are filed under #4181. Nothing is certified or admitted against
  this build yet.
- `v0.113.1/` — archived 2026-11-15 UTC (commit d09d48e5, built
  2026-11-14T02:31:11+00:00, main assembly hash -1414792094,
  `release_info.json` sha256
  `6446ec25e4f2ee9fba348378b0a036710dec673c37b52d595c67f274c98b988a`,
  `sts2.dll` sha256
  `a671e9efb86a7b80405133105665867b053c787670d475b4347cf5ccc15cb5fb`).
  Archived by `archive_build.py --archive` from the installed Steam build;
  the runtime subtree is 206 files and 112,229,133 bytes. A patch: the normalized
  `compare_managed_assemblies.py` scan against v0.113.0 covered TypeDef
  10,703 -> 10,704, Field 45,787 -> 45,791, MethodDef 56,255 -> 56,263 and
  parsed RVA bodies 55,445 -> 55,453, with zero parse errors on both
  assemblies. Paired by ordinal-erased name, the bodies are 1 removed / 9
  added / 34 changed, with 46 that only renumbered. The one combat change is
  Stretch's new `GainsBlock` (the card's or its enchantment's; Adroit is the
  only enchantment that gains block); the rest is UI, cloud sync and the
  run-history file filter. The ModelDb walk is unchanged (modelIdHash
  `0x6834a6a5` on both builds). The triage is
  `sim/meta/version-impact/v0.113.1.json`. The engine moved forward from
  `sim/v0.113.0/engine` to `sim/v0.113.1/engine` rather than forking. Nothing
  is certified or admitted against this build yet.
- `v0.114.0/` — archived 2026-11-25 UTC (commit a7b9a9c0, built
  2026-11-25T01:08:25+00:00, main assembly hash 539816144,
  `release_info.json` sha256
  `07d0e47e32200265a098c338fabe336b635b1ac9a0df43807ffb45ac757372ee`,
  `sts2.dll` sha256
  `ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`).
  Archived by `archive_build.py --archive` from the installed Steam build
  (public-beta, Steam build 26909018), about three hours after it shipped. The
  runtime subtree is 206 files and 112,318,147 bytes; against v0.113.1 only
  `sts2.dll` and `sts2.xml` differ. The normalized
  `compare_managed_assemblies.py` scan against v0.113.1 covered TypeDef
  10,704 -> 10,736, Field 45,791 -> 45,943, MethodDef 56,263 -> 56,515 and
  parsed RVA bodies 55,453 -> 55,700, with zero parse errors on both
  assemblies. Paired by ordinal-erased name, the bodies are 101 removed / 346
  added / 382 changed, with 715 that only renumbered. Combat changes reach the
  shared damage path (`CreatureCmd.Damage` now builds `DamageResults`), add a
  `BeforeActEntered` hook, and rebalance about 60 Fool cards (Optimism and Twin
  Shot added, Rapid Shot removed). The ModelDb walk changed (modelIdHash
  `0x6834a6a5` -> `0xca7a6b67`), and the run save schema moves 21 -> 22. The
  scan is `sim/meta/version-impact/v0.114.0.json`; its classification is still
  owed. Nothing is certified or admitted against this build yet.
- `v0.115.0/` — archived 2026-12-11 UTC (commit 5b7e59a8, built
  2026-12-10T22:46:58+00:00, main assembly hash -591696300,
  `release_info.json` sha256
  `9041a67ab475b4fc8ce314bb46f723fd21c2aa039677258a783695c59ad0ba89`,
  `sts2.dll` sha256
  `370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d`).
  Archived by `archive_build.py --archive` from the installed Steam build on
  the day it shipped, on the laptop; the Mac mini's copy was made by hand from
  its own install the same day (the tool saw the index row and copied
  nothing, #4728), byte-identical and `--check` green. The runtime subtree is
  206 files and 112,668,538 bytes (v0.114.0: 206 files, 112,318,147 bytes);
  against v0.114.0 only `sts2.dll` and `sts2.xml` differ. The ModelDb walk
  gains one type (modelIdHash `0xca7a6b67` -> `0x20b31905`, 1,864 -> 1,865
  entries). The normalized `compare_managed_assemblies.py` scan against
  v0.114.0 covered TypeDef 10,736 -> 10,866, Field 45,943 -> 46,610,
  MethodDef 56,515 -> 57,486 and parsed RVA bodies 55,700 -> 56,665, with
  zero parse errors on both assemblies. Paired by ordinal-erased name, the
  bodies are 224 removed / 1,131 added / 413 changed, with 1,432 that only
  renumbered. Every one of the 1,768 is classified in
  `sim/meta/version-impact/v0.115.0.json`: 183 combat, 83 no behaviour, 1,122
  outside combat and 380 presentation. Combat changes reach the shared damage
  path (results recomputed after `Hook.BeforeDamageReceived`), turn end (held
  hook actions), the melody system (Steady Cadence's reset), about a dozen
  powers and about 30 Fool cards; no RNG, map, Neow, reward or merchant
  inventory body changed. Progress saves move 25 -> 27; the run save stays
  at 22. Nothing is certified or admitted against this build yet.
