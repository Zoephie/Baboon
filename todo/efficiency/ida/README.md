# Console and MCC resource audit

Scope: 49 `.i64` files discovered under `~/Halo`, including the identical September Halo 2 copy. Each database has one IDA owner. Read-only bridge requests use the full database identity. Additional analysis runs on temporary copies, at most one private IDA process per lane. The lane numbers control machine load and do not denote evidence quality.

This table assigns coverage. The individual reports distinguish verified callers, signatures and strings, unresolved branches, and databases that provide no usable evidence for a given question. A file on the list does not itself prove a behavior.

| Lane | Report | Directory and database stems (`.i64` omitted) | Count |
|---|---|---|---:|
| 0 | [Original Xbox runtime](xbox-runtime.md) | `halo2_xbox/2003/tools/bin/{halo2symbols,halo2tagdebug}.xbe`; `haloce_xbox/haloce_xbox_2001-09-25/cachebeta.xbe` | 3 |
| 0 | [September 2004 Halo 2](h2-xbox-2004.md) | `halo2_xbox/Halo 2 02.09.17.09696 - Sep 17 2004/halo2symbols.xbe` and `halo2symbols.xbe copy` (identical) | 2 |
| 1 | [2003 Halo 2 tools](xbox-tools.md) | `halo2_xbox/2003/tools/{guerilla,sapien,tool}.exe` | 3 |
| 2 | [CE variants](ce-platforms.md) | `haloce_xbox360/haloce_xbox360_2011-06-24/HCEX_Release.xex`; `haloce_macos/Halo`; `haloce_mcc/dsound.dll` | 3 |
| 0 | [Halo 3 console](h3-console.md) | `halo3_xbox360/Halo 3 (March 8 2007)/halo3_cache_{debug,play}.xex` | 2 |
| 1 | [Halo 4 console](h4-console.md) | `halo4_xbox360/[X360] Halo 4 [2013-01-14] (MAP)/midnight_{cache,tag}_debug.xex` | 2 |
| 2 | [H2A console](h2a-console.md) | `halo2amp_xbox360/21659.14.04.17.1655-1/midnight_cache_debug.xex` | 1 |
| 0 | [Reach console](reach-console.md) | `haloreach_xbox360/[X360] Halo Reach [2011-07-07] (MAP)/haloreach_tag_debug.xex` | 1 |
| 1 | [CE MCC](ce-mcc.md) | `haloce_mcc/haloce_mcc_{guerilla,sapien,tag_test,tool}.exe` | 4 |
| 2 | [Halo 2 MCC](h2-mcc.md) | `halo2_mcc/{halo2_mcc_guerilla,halo2_mcc_tool,halo2_tag_test,sapien}.exe` | 4 |
| 0 | [ODST MCC](odst-mcc.md) | `halo3odst_mcc/{atlas_tag_test,halo3odst_mcc_guerilla,halo3odst_mcc_sapien,halo3odst_mcc_tool}.exe` | 4 |
| 1 | [Reach MCC](reach-mcc.md) | `haloreach_mcc/{sapien.exe,reach_tag_test.exe,haloreach.dll}` | 3 |
| 2 | [Reach tools](reach-tools.md) | `haloreach_mcc/{tool.exe,ManagedBlam_patched.reach.dll}`; `reach_tool_work/idb_latest/tool.exe` | 3 |
| 0 | [Halo 4 MCC](h4-mcc.md) | `halo4_mcc/{sapien,halo4_tag_test}.exe` | 2 |
| 1 | [H2A MCC](h2a-mcc.md) | `halo2amp_mcc/{sapien,halo2a_tag_test}.exe` | 2 |
| 2 | [Halo 3 runtime variants](h3-runtime.md) | `halo3_mcc/{halo3_sapien.exe,halo3.dll}`; `halo3_dllcache/{halo3_dllcache_play,xg_x}.dll`; `haloonline_pc/eldorado` | 5 |
| 0 | [Halo 3 tools](h3-tools.md) | `halo3_mcc/{tool.exe,tool copy.exe,halo3_guerilla.exe,halo3_guerilla-DEBUG_SNAPSHOT.exe,ManagedBlam.patched.dll}` | 5 |

## Comparing implementations

- Use the 2003 Halo 2 tag build to study loose classic reads. Keep CE cache evidence separate; the local original Xbox CE executable uses a cache.
- For Reach and Halo 4 compare monolithic tag streams, prepared resources and published pages separately. Preserve control data, offsets, version selection and alias semantics.
- For H2A compare the April 2014 pre-release cache to MCC's loose material and texture system. Use the console predictor as a reference for scheduling. Import neither an arena size nor a quality setting without verifying how that setting maps to the desktop asset.
- Keep compiler/runtime variants separate. Compare actual consumers of the same fields, then require an editor trace and a correctness gate before changing defaults. Findings that conflict with matched MCC behavior inform optimizations only.
