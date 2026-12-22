# RE-540: Revit 2019 and 2020 saved primitives carry a per-face render style that names a material

**Date:** 2026-12-22
**Issues:** #2426.
**Artefacts:** two private projects, not in the repository and not on Measure (paths omitted): a Revit 2019
architectural model (sha256 `acfb7880ea58c10a9ac49015763ec03e3a7f056e21d4c0e96f25bc985efcc1b9`) and a Revit 2020
project (sha256 `e3a9fbf31ed2ce9ba9cac903dccd7b43d25ea9e39d3a42b6d2acfcd97bd21240`); Revit's own export
of each (the per-primitive material name of every mesh) as the reference. Counts and material names only; no
project name and no path.
**Probe:** `probes/examples/probe_re540_face_styles_2019_2020.rs`.
**Status:** positive. On both releases a saved primitive's `m_renderStyleId` is a `MaterialElem` ElementId:
680,387 of the 1,044,470 parts (65.1%) of the 24,370 elements with saved parts on the 2019 model and 24,208 of the
98,554 parts (24.6%) of the 1,715 elements with saved parts on the 2020 model name one, and the names resolve for
59 of the 60 distinct ids on 2019 and all 51 on 2020. The set of material names an element's faces name equals
Revit's exported material-name set for 13,997 of the 14,824 elements both sides have on 2019 (94.4%) and 799 of
806 on the 2020 model's main document (99.1%). On these two files `Primitive::material_id` is `None` on every
part, so only `render_style_id` carries this.

## 1. What the file holds

`probe_re540_face_styles_2019_2020` reads the declared elements' saved graphics with the same scene reader the
IFC pass uses (`research::native_saved_scene::extract_at_detail`, `selected_ids` = the declared ElementIds, the
release in `NATIVE_RELEASES`, `deferred_history_episodes: true`), then counts each primitive's
`render_style_id`, whether that id is a declared ElementId, whether `partition_materials::scan_materials_32`
(RE-180) reads the material and `scan_material_names` names it, and whether `scan_material_appearances` has a
shading frame for it. The file is opened with the CLI's large-model limits: the 2020 project has a partition
over the default stream limit, and without `--large-model` 14 of its 22,204 declared elements decode (the
probe says `unread_partitions`; the export says the same in `rvt-ifc`'s warning).

| | Revit 2019 | Revit 2020 (main document) |
| --- | ---: | ---: |
| declared ElementIds | 86,273 | 22,204 |
| materials read (named / with shading) | 186 (184 / 185) | 313 (313 / 301) |
| saved elements / with parts | 86,273 / 24,370 | 22,204 / 1,715 |
| parts / triangles | 1,044,470 / 30,803,959 | 98,554 / 2,640,817 |
| parts with a positive style id | 680,387 (65.1%) | 24,208 (24.6%) |
| style `-1` (by category) | 350,979 | 74,150 |
| other style id (negative but -1, or zero) | 13,104 | 196 |
| distinct positive style ids | 60 | 51 |
| ... declared / scanned / named / shaded | 60 / 60 / 59 / 60 | 51 / 51 / 51 / 47 |
| parts with `material_id` set | 0 | 0 |
| elements by number of distinct style ids | 1: 17,627; 2: 6,225; 3: 188; 4: 319; 5: 11 | 1: 1,585; 2: 92; 3: 9; 4: 14; 5: 15 |

On 2019 the largest style is 2406323 "樱桃木" on 337,824 parts of 4,968 elements; style 4581686 names no material
in the scan (`scan_material_names` returns no name for it) and is on 7,352 parts of 1,048 elements. On 2020 the
largest is 5711015 "光伏板材质" on 4,800 parts of 162 elements and 4588802 "幕墙玻璃" is on 1,436 parts of 222
elements. The style is not limited to doors, windows and lamps: on 2019 6,743 of the 24,370 elements with saved
parts name more than one material, across walls, floors, curtain panels, railings, stairs, furniture and generic
models as well as the openings.

## 2. What rvt-rs writes today

`src/ifc/saved_meshes.rs` reads a part's render style only on the releases of
`PART_STYLE_REVIT_VERSIONS = &[2024]` (`part_style_materials`), and `part_material_runs` returns runs only for
an element whose parts include both a see-through and an opaque material; only `IFCDOOR`, `IFCWINDOW` and
`IFCLIGHTFIXTURE` are offered runs (`saved_meshes.rs:1326`). See-through parts take the model material the style
names; opaque parts take the element's material. Part runs only reach the glTF writer; the IFC export is
unchanged (RE-500).

## 3. Measured against Revit's own export

Revit's export gives each mesh primitive a material name; the oracle is the set of those names per element
(rows with `r<d>g<d>b<d>a<d>` synthetic names dropped). The probe's side is the set of names the styles of an
element's parts resolve to, `-` and `?<id>` dropped.

| | 2019 | 2020 (main document) |
| --- | ---: | ---: |
| elements in Revit's export with a mesh | 14,880 | 828 |
| ... also in the probe | 14,824 | 806 |
| same material-name set | 13,997 (94.4%) | 799 (99.1%) |
| differ | 827 | 7 |
| ... style 4581686 (no scanned name) against `BL_BL(玻璃)` alone | 704 | - |

The 2019 remainder: Revit's export gives 101 elements one more name ("车位黄色"), 18 elements three more names
("橡胶，黑色", "渲染材质 255-191-0"), 1 element "HNT_X"; twice the scan's name reads "1:1:4水泥石灰砂浆" against
Revit's "1:4水泥石灰砂浆" and once "1:3水泥砂浆" against "3水泥砂浆". On 2020 the seven are three elements whose
Revit side has only "楼梯面层" where the probe also names "钢筋混凝土", one whose Revit side has four names where the
probe has two ("混凝土 - 外墙", "钛合金板"), one where it has four and the probe one ("锈蚀钢板"), one where it has
"PVC", "混凝土 - 外墙" and the probe only "PVC", and one where it has "Aluminum" with four tones and "Lense" and the
probe lacks "Lense". The probe also has elements Revit's export does not (9,546 on 2019, 909 on 2020), because it
asks for every declared ElementId; those are not counted above.

What the 24,370 / 1,715 elements with saved parts are not compared to Revit's export; only the elements Revit's
export lists with a mesh are.

## 4. What this would give

Per-part render-style → material mapping, with the same material lookup the 2024 paper path uses, on 2019 and
2020. Extending `PART_STYLE_REVIT_VERSIONS` to `2019, 2020` would give the glTF writer the same see-through split
it gives 2024 doors, windows and lamps: counting the elements where Revit's own export has both a see-through
and an opaque material (alpha in (0, 1) against 1 on the oracle's materials), 2019 has 59 windows, 2020's main
document has 8 doors and 9 lights. That is a count from the oracle's material alpha, not from rvt-rs's
`MaterialInfo`, and no GLB has been written on either file with the version list extended.

## 5. Not measured

- Any release but 2019 and 2020. 2024 is the only release whose render style `part_style_materials` reads today.
- Whether every face of an element has the right style: only the set of its names is compared, not the area or
  the triangles of each material (RE-500 did that for 2024).
- The look of the export, GLB or IFC, on either file; no export was run with part materials extended.
- These two files are not on Measure and CI does not see them; hash and counts only.

## 6. Reproduce

```sh
cargo run --profile ci -p rvt-probes --example probe_re540_face_styles_2019_2020 -- MODEL.rvt [--elements]
```

`--elements` prints one `element material tag=<ElementId> parts=<n> styles=<n> materials=<name>|...` line per
element; without it the probe prints counts only.
