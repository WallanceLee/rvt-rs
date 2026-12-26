//! RE-534 (#2395): on Revit 2015 to 2023 a stair holds its runs, landings, stringers
//! and railings, each named by it, as on the same project's 2024 save.
//!
//! The parts and names below are those of the projects' 2024 saves.
//!
//! Runs against `RVT_SAMPLE_PROJECTS_DIR`, a folder holding the files
//! (tools/fetch-autodesk-samples.sh). Skips when absent.

use rvt::RevitFile;
use rvt::ifc::entities::{IfcEntity, PropertyValue, SolidShape};
use rvt::ifc::step_writer::write_step;
use rvt::ifc::{ExportOptions, IfcModel, run_export};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The names of a stair's parts, and whether it has a body of its own.
type Stair = (Vec<String>, bool);

/// The model of `file`'s export.
fn model(file: &str) -> Option<IfcModel> {
    let Some(dir) = std::env::var_os("RVT_SAMPLE_PROJECTS_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RVT_SAMPLE_PROJECTS_DIR is unset");
        return None;
    };
    let path = dir.join(file);
    if !path.is_file() {
        eprintln!("skipping: {file} is absent");
        return None;
    }
    let mut rf = RevitFile::open(&path).expect("open");
    let export = run_export(&mut rf, &ExportOptions::default()).expect("export");
    Some(export.model)
}

/// The stairs of `file`'s export, by name.
fn stairs(file: &str) -> Option<BTreeMap<String, Stair>> {
    let step = write_step(&model(file)?);
    let lines: BTreeMap<&str, &str> = step
        .lines()
        .filter_map(|line| line.strip_prefix('#')?.split_once('='))
        .collect();
    let name = |id: &str| lines[id].split('\'').nth(3).unwrap_or("").to_string();
    let mut out: BTreeMap<String, Stair> = BTreeMap::new();
    for (id, line) in &lines {
        if line.starts_with("IFCSTAIR(") {
            // GlobalId, OwnerHistory, Name, Description, ObjectType, Placement, Representation.
            let after_type = line.rsplit(',').nth(2).unwrap_or("$");
            out.insert(name(id), (Vec::new(), after_type != "$"));
        }
    }
    for line in lines.values() {
        if !line.starts_with("IFCRELAGGREGATES(") {
            continue;
        }
        let mut ids = line.split('#').skip(1).map(|text| {
            let digits = text.find(|c: char| !c.is_ascii_digit());
            &text[..digits.unwrap_or(text.len())]
        });
        // The first is the owner history, the second the whole.
        let Some(whole) = ids.nth(1) else {
            continue;
        };
        if let Some((parts, _)) = out.get_mut(&name(whole)) {
            parts.extend(ids.map(&name));
            parts.sort();
        }
    }
    Some(out)
}

#[test]
fn rst_basic_2019_stair_holds_its_run_and_stringers() {
    let Some(stairs) = stairs("2019-rst_basic_sample_project.rvt") else {
        return;
    };
    let stair = "Assembled Stair:Stair:513254";
    let parts = [
        format!("{stair} Run 1"),
        format!("{stair} Stringer 1"),
        format!("{stair} Stringer 2"),
    ];
    assert_eq!(stairs.len(), 1);
    assert_eq!(stairs[stair], (parts.to_vec(), false));
}

#[test]
fn rac_basic_2023_stairs_hold_their_landing_and_railings() {
    let Some(stairs) = stairs("2023-racbasicsampleproject.rvt") else {
        return;
    };
    assert_eq!(stairs.len(), 3);
    let precast = "Precast Stair:Stair:725045";
    let parts = [
        format!("{precast} Landing 1"),
        format!("{precast} Run 1"),
        "Railing:SH_1100mm:932401".to_string(),
        "Railing:SH_1100mm:933811".to_string(),
    ];
    assert_eq!(stairs[precast], (parts.to_vec(), false));
    let assembled = "Assembled Stair:Stair:665557";
    let parts = [
        format!("{assembled} Run 1"),
        "Railing:SH_1100mm:665711".to_string(),
    ];
    assert_eq!(stairs[assembled], (parts.to_vec(), false));
}

/// A flight and a landing are on their stair's storey, whatever Level their own base or top
/// is at.
#[test]
fn rac_basic_2023_flights_and_landings_are_on_their_stairs_storey() {
    let Some(model) = model("2023-racbasicsampleproject.rvt") else {
        return;
    };
    let element = |index: usize| match model.entities.get(index) {
        Some(IfcEntity::BuildingElement {
            ifc_type,
            storey_index,
            ..
        }) => Some((ifc_type.as_str(), *storey_index)),
        _ => None,
    };
    let mut held = 0;
    for entity in &model.entities {
        let IfcEntity::Aggregate { whole, parts } = entity else {
            continue;
        };
        let Some(("IFCSTAIR", storey)) = element(*whole) else {
            continue;
        };
        assert!(storey.is_some());
        for (kind, own) in parts.iter().filter_map(|part| element(*part)) {
            if matches!(kind, "IFCSTAIRFLIGHT" | "IFCSLAB") {
                assert_eq!(own, storey, "{kind}");
                held += 1;
            }
        }
    }
    assert_eq!(held, 4);
}

/// What a legacy sketched `Stairs` exports as: its body in the element's own frame,
/// where the element stands in the model (feet), and the properties it carries.
struct LegacyStair {
    name: String,
    global_id: String,
    storey: Option<usize>,
    origin: [f64; 3],
    local_lo: [f64; 3],
    local_hi: [f64; 3],
    triangles: usize,
    properties: Vec<(String, PropertyValue)>,
}

impl LegacyStair {
    fn property(&self, name: &str) -> Option<&PropertyValue> {
        self.properties
            .iter()
            .find(|(each, _)| each == name)
            .map(|(_, value)| value)
    }

    fn world_z(&self) -> (f64, f64) {
        (
            self.local_lo[2] + self.origin[2],
            self.local_hi[2] + self.origin[2],
        )
    }
}

/// Every stair of `model` that draws a body, and the number of flights. A stair
/// without a triangulated body fails the test rather than counting as zero.
fn stairs_of(model: &IfcModel) -> (Vec<LegacyStair>, usize) {
    let mut stairs = Vec::new();
    let mut flights = 0;
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            name,
            storey_index,
            property_set,
            location_feet,
            solid_shape,
            ..
        } = entity
        else {
            continue;
        };
        if ifc_type == "IFCSTAIRFLIGHT" {
            flights += 1;
            continue;
        }
        if ifc_type != "IFCSTAIR" {
            continue;
        }
        let Some(SolidShape::TriangulatedFaceSet {
            vertices_feet,
            triangles,
        }) = solid_shape
        else {
            panic!("{name}: a stair without its triangulated body");
        };
        let Some(origin) = *location_feet else {
            panic!("{name}: a stair without a placement");
        };
        let Some(set) = property_set else {
            panic!("{name}: a stair without properties");
        };
        assert!(
            !vertices_feet.is_empty(),
            "{name}: a stair without body vertices"
        );
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in vertices_feet {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(v[axis]);
                hi[axis] = hi[axis].max(v[axis]);
            }
        }
        stairs.push(LegacyStair {
            name: name.clone(),
            global_id: model
                .global_ids
                .elements
                .get(&index)
                .cloned()
                .unwrap_or_default(),
            storey: *storey_index,
            origin,
            local_lo: lo,
            local_hi: hi,
            triangles: triangles.len(),
            properties: set
                .properties
                .iter()
                .map(|property| (property.name.clone(), property.value.clone()))
                .collect(),
        });
    }
    (stairs, flights)
}

/// Issue #2559: the 2019 RAC advanced sample saves five pre-assembled, sketched
/// `Stairs` instances with a second storey of copies in `meshes.placed`. Each of
/// those is one IFCSTAIR body of its own, holding only its storey's primitives.
/// Each storey stair also gets the two `IfcStairFlight` parts and the landing
/// `IfcSlab` of its legacy symbol's run records (#2559, slice 3), the legacy
/// stair's `IfcRailing` children from that storey (slice 4), and its
/// `IfcMember` stringers from the saved drawing. The flights and landing share
/// the rvt-rs stair's local frame, so they lie within its body.
#[test]
fn rac_advanced_2019_sketched_stairs_are_split_by_storey() {
    let Some(model) = model("2019-rac_advanced_sample_project.rvt") else {
        return;
    };
    let (stairs, flights) = stairs_of(&model);
    assert_eq!(
        flights, 20,
        "each of the ten storey stairs gets its two flights (#2559)"
    );
    assert_eq!(
        stairs.len(),
        10,
        "five stairs, each drawn at the ground storey and again at the second"
    );
    let storeys: Vec<&str> = model
        .building_storeys
        .iter()
        .map(|storey| storey.name.as_str())
        .collect();
    assert_eq!(
        &storeys[..3],
        ["01 - Entry Level", "02 - Floor", "03 - Floor"]
    );
    let base = model.building_storeys[0].elevation_feet;
    let second = model.building_storeys[1].elevation_feet;
    let third = model.building_storeys[2].elevation_feet;
    // 3.8 m: 12.4672 ft per storey.
    let height = third - second;
    assert!((second - base - 12.4671916).abs() < 1e-3);
    assert!((height - 12.4671916).abs() < 1e-3);
    let triangles = [
        (172987_u64, 938_usize),
        (173290, 968),
        (180746, 968),
        (181184, 968),
        (181700, 938),
    ];
    let mut seen = std::collections::BTreeSet::new();
    let mut originals = 0;
    let mut copies = 0;
    let mut original_triangles = 0;
    let mut copy_triangles = 0;
    for stair in &stairs {
        assert!(
            seen.insert(stair.global_id.clone()),
            "{}: duplicate GlobalId",
            stair.name
        );
        assert_eq!(stair.global_id.len(), 22, "{}: GlobalId", stair.name);
        let copy = stair.property("MultistoryCopyOf").is_some();
        let stem = stair.name.as_str();
        let (prefix, suffix) = stem.rsplit_once(':').expect("the ElementId suffix");
        assert_eq!(prefix, "Stair:150mm max riser 300mm tread");
        let id: u64 = suffix.parse().expect("a numeric ElementId");
        let expected = triangles
            .iter()
            .find(|(each, _)| *each == id)
            .map(|(_, count)| *count);
        assert_eq!(Some(stair.triangles), expected, "{}: triangles", stair.name);

        let (storey, bottom, top) = if copy {
            (1, second, third)
        } else {
            (0, base, second)
        };
        assert_eq!(stair.storey, Some(storey), "{}: storey", stair.name);
        assert!(
            stair.local_lo[2].abs() < 1e-4,
            "{}: body starts at its own origin",
            stair.name
        );
        assert!(
            (stair.local_hi[2] - height).abs() < 1e-4,
            "{}: body is one storey high, not {:.4} ft",
            stair.name,
            stair.local_hi[2]
        );
        assert!(
            (stair.origin[2] - bottom).abs() < 1e-3,
            "{}: base at {:.4} ft, expected {bottom:.4}",
            stair.name,
            stair.origin[2]
        );
        let (world_lo, world_hi) = stair.world_z();
        assert!(
            (world_lo - bottom).abs() < 1e-3 && (world_hi - top).abs() < 1e-3,
            "{}: body spans {world_lo:.4}..{world_hi:.4} ft world, expected {bottom:.4}..{top:.4}",
            stair.name
        );
        assert!(
            matches!(
                stair.property("BodySource"),
                Some(PropertyValue::Text(source)) if source == "saved_graphics_mesh"
            ),
            "{}: BodySource",
            stair.name
        );
        assert!(
            matches!(
                stair.property("RevitClass"),
                Some(PropertyValue::Text(class)) if class == "Stairs"
            ),
            "{}: RevitClass",
            stair.name
        );
        assert!(
            matches!(
                stair.property("SourceStream"),
                Some(PropertyValue::Text(stream)) if stream == "Partitions/6"
            ),
            "{}: SourceStream",
            stair.name
        );

        let copy_of = stair.property("MultistoryCopyOf");
        if copy {
            let original = stairs
                .iter()
                .find(|each| each.name == stem && each.property("MultistoryCopyOf").is_none())
                .expect("the original of a copy");
            assert_eq!(
                stair.name, original.name,
                "a legacy storey copy keeps its stair's name without a :2 suffix"
            );
            assert!(
                matches!(copy_of, Some(PropertyValue::Integer(value)) if *value == id as i64),
                "{}: MultistoryCopyOf should name {id}",
                stair.name
            );
            // The record's own properties come over whole; the copy marker is
            // the only addition, as for a stair Revit itself saves copied.
            assert_eq!(stair.properties.len(), original.properties.len() + 1);
            for (name, value) in &original.properties {
                let copied = stair
                    .property(name)
                    .unwrap_or_else(|| panic!("{}: lacks property {name}", stair.name));
                assert_eq!(
                    serde_json::to_string(value).unwrap(),
                    serde_json::to_string(copied).unwrap(),
                    "{}: property {name}",
                    stair.name
                );
            }
            // The same cell at the next storey: same footprint and placement
            // in XY, same local body, its own GlobalId.
            for axis in 0..2 {
                assert!((stair.origin[axis] - original.origin[axis]).abs() < 1e-6);
                assert!((stair.local_lo[axis] - original.local_lo[axis]).abs() < 1e-6);
                assert!((stair.local_hi[axis] - original.local_hi[axis]).abs() < 1e-6);
            }
            assert!((stair.origin[2] - original.origin[2] - height).abs() < 1e-3);
            assert_ne!(stair.global_id, original.global_id);
            copies += 1;
            copy_triangles += stair.triangles;
        } else {
            assert!(
                copy_of.is_none(),
                "{}: an original has no copy marker",
                stair.name
            );
            originals += 1;
            original_triangles += stair.triangles;
        }
    }
    assert_eq!(originals, 5);
    assert_eq!(copies, 5);
    assert_eq!(original_triangles, 4780);
    assert_eq!(copy_triangles, 4780);
    assert_eq!(original_triangles + copy_triangles, 9560);

    // The flights hang off their stair as its parts and carry the counts and
    // rise/going the legacy stair symbol's run records give. A storey copy is
    // named after the original stair, as Revit's export names its flights:
    // both copies of a stair carry the same two flight names, so every name
    // below occurs twice.
    let mut flight_names: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut part_counts, mut railing_parts, mut landing_parts) = (0, 0, 0);
    let (mut stringer_parts, mut framed_parts) = (0, 0);
    let mut aggregated = vec![false; model.entities.len()];
    for (index, entity) in model.entities.iter().enumerate() {
        match entity {
            IfcEntity::BuildingElement {
                ifc_type,
                name,
                type_guid,
                storey_index,
                ..
            } if ifc_type == "IFCSTAIRFLIGHT" => {
                assert_eq!(
                    *storey_index, None,
                    "{name}: a flight hangs off its stair, not off a storey"
                );
                let (prefix, suffix) = name.rsplit_once(':').expect("the flight suffix");
                assert!(
                    prefix.ends_with(type_guid.as_deref().unwrap_or("")),
                    "{name}: a flight's name ends in its stair's ElementId"
                );
                let measures = model
                    .stair_flight_measures
                    .get(&index)
                    .unwrap_or_else(|| panic!("{name}: no riser and tread measures"));
                if suffix == "1" {
                    assert_eq!((measures.risers, measures.treads), (13, 12), "{name}");
                } else {
                    assert_eq!(suffix, "2", "{name}");
                    assert_eq!((measures.risers, measures.treads), (12, 12), "{name}");
                }
                *flight_names.entry(name.as_str()).or_default() += 1;
            }
            IfcEntity::Aggregate { whole, parts } => {
                let Some(IfcEntity::BuildingElement {
                    ifc_type,
                    type_guid,
                    solid_shape: stair_shape,
                    ..
                }) = model.entities.get(*whole)
                else {
                    continue;
                };
                if ifc_type != "IFCSTAIR" {
                    continue;
                }
                let stair_guid = type_guid.as_deref().unwrap_or("");
                let Some(SolidShape::TriangulatedFaceSet {
                    vertices_feet: body_vertices,
                    ..
                }) = stair_shape
                else {
                    panic!("{stair_guid}: a stair without its triangulated body");
                };
                let (mut body_lo, mut body_hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for vertex in body_vertices {
                    for axis in 0..3 {
                        body_lo[axis] = body_lo[axis].min(vertex[axis]);
                        body_hi[axis] = body_hi[axis].max(vertex[axis]);
                    }
                }
                let (mut flights, mut railings, mut landings, mut stringers) = (0, 0, 0, 0);
                for part in parts {
                    let Some(IfcEntity::BuildingElement {
                        ifc_type,
                        name,
                        storey_index,
                        solid_shape: part_shape,
                        ..
                    }) = model.entities.get(*part)
                    else {
                        panic!("a stair part is not a building element: {part}");
                    };
                    match ifc_type.as_str() {
                        "IFCSTAIRFLIGHT" => {
                            assert_eq!(
                                *storey_index, None,
                                "{name}: a flight hangs off its stair, not off a storey"
                            );
                            flights += 1;
                        }
                        "IFCRAILING" => railings += 1,
                        "IFCSLAB" => {
                            assert_eq!(
                                *storey_index, None,
                                "{name}: a landing hangs off its stair, not off a storey"
                            );
                            landings += 1;
                        }
                        "IFCMEMBER" => stringers += 1,
                        other => panic!("unexpected stair part {other}: {name}"),
                    }
                    // New symbol-derived children (flights and the landing)
                    // must use the same rvt-rs local frame as the stair body,
                    // not Revit's stair-symbol frame with its different origin.
                    if matches!(ifc_type.as_str(), "IFCSTAIRFLIGHT" | "IFCSLAB") {
                        let Some(SolidShape::TriangulatedFaceSet {
                            vertices_feet: part_vertices,
                            ..
                        }) = part_shape
                        else {
                            panic!("{name}: a stair part without its triangulated body");
                        };
                        assert!(
                            !part_vertices.is_empty(),
                            "{name}: a stair part without vertices"
                        );
                        for vertex in part_vertices {
                            for axis in 0..3 {
                                assert!(
                                    vertex[axis] >= body_lo[axis] - 1e-4
                                        && vertex[axis] <= body_hi[axis] + 1e-4,
                                    "{name}: vertex[{axis}] = {:.5} ft lies outside its stair body's local frame {:.5}..{:.5} ft",
                                    vertex[axis],
                                    body_lo[axis],
                                    body_hi[axis]
                                );
                            }
                        }
                        framed_parts += 1;
                    }
                    aggregated[*part] = true;
                }
                assert_eq!(flights, 2, "{stair_guid}: a stair's two flights");
                assert_eq!(landings, 1, "{stair_guid}: a stair's one landing slab");
                // Two railings on the first and fifth stairs, three on the other three.
                let expected_railings = if matches!(stair_guid, "172987" | "181700") {
                    2
                } else {
                    3
                };
                assert_eq!(railings, expected_railings, "{stair_guid}: railings");
                // Straight stairs have a stringer on either side; switchbacks
                // have four, two per flight.
                let expected_stringers = if matches!(stair_guid, "172987" | "181700") {
                    2
                } else {
                    4
                };
                assert_eq!(stringers, expected_stringers, "{stair_guid}: stringers");
                railing_parts += railings;
                landing_parts += landings;
                stringer_parts += stringers;
                part_counts += 1;
            }
            _ => {}
        }
    }
    assert_eq!(part_counts, 10, "ten storey stairs with flight parts");
    assert_eq!(
        railing_parts, 26,
        "thirteen legacy railings on both storeys"
    );
    assert_eq!(landing_parts, 10, "one landing slab on every storey stair");
    assert_eq!(
        stringer_parts, 32,
        "sixteen legacy stringers on both storeys"
    );
    assert_eq!(
        framed_parts, 30,
        "twenty flights and ten landings checked in their parent's local frame"
    );
    assert_eq!(
        model
            .entities
            .iter()
            .filter(|entity| matches!(
                entity,
                IfcEntity::BuildingElement { ifc_type, .. } if ifc_type == "IFCRAILING"
            ))
            .count(),
        35,
        "twenty-six aggregated and nine standalone railings"
    );
    let standalone: Vec<_> = model
        .entities
        .iter()
        .enumerate()
        .filter(|(index, entity)| {
            !aggregated[*index]
                && matches!(
                    entity,
                    IfcEntity::BuildingElement { ifc_type, .. } if ifc_type == "IFCRAILING"
                )
        })
        .collect();
    assert_eq!(
        standalone.len(),
        9,
        "railings without a stair parent stay directly in their storey"
    );
    assert!(
        standalone.iter().all(|(_, entity)| matches!(
            entity,
            IfcEntity::BuildingElement {
                storey_index: Some(_),
                ..
            }
        )),
        "a standalone railing keeps its storey"
    );
    assert_eq!(flight_names.len(), 10, "two flights per original stair");
    for (name, count) in &flight_names {
        assert_eq!(*count, 2, "{name}: original and storey copy");
    }
    assert!(flight_names.contains_key("Stair:150mm max riser 300mm tread:172987:1"));
    assert!(flight_names.contains_key("Stair:150mm max riser 300mm tread:172987:2"));
}

/// Issue #2559: every storey stair of the 2019 RAC advanced sample gets the
/// landing `IfcSlab` Revit 2019 writes as its third part: uncontained, with the
/// stair's Tag and placement, a 50 mm thick box whose flat top is the landing
/// level, named like the stair's first flight, carrying only `Pset_SlabCommon`
/// (`Reference` from the stair, `IsExternal` false) and `PredefinedType`
/// `LANDING`. The oracle bounds are Revit's exported landing slabs for the five
/// stair symbols, in Revit's stair placement frame. rvt-rs puts the stair at
/// its own bounding-box origin, so the expected bounds in the rvt-rs local
/// frame are the oracle bounds shifted by that stair origin. The oracle slabs
/// are beveled/S-shaped prisms; this is the box with the same bounding box.
#[test]
fn rac_advanced_2019_stair_landings_match_revit_export() {
    let Some(model) = model("2019-rac_advanced_sample_project.rvt") else {
        return;
    };
    let (stairs, _) = stairs_of(&model);
    // Revit 2019's landing slab bounds (feet) in Revit's stair placement frame,
    // by stair ElementId.
    let revit_bounds: [(u64, [f64; 3], [f64; 3]); 5] = [
        (
            172987,
            [5.931_825_44, -31.404_398_93, 6.069_553_81],
            [11.263_190_27, -25.991_013_10, 6.233_595_80],
        ),
        (
            181700,
            [5.931_825_44, 7.466_992_14, 6.069_553_81],
            [11.263_190_27, 12.880_377_97, 6.233_595_80],
        ),
        (
            173290,
            [176.442_185_41, -75.889_637_08, 6.069_553_81],
            [184.775_518_75, -72.067_458_61, 6.233_595_80],
        ),
        (
            180746,
            [-4.382_544_09, -75.889_637_08, 6.069_553_81],
            [3.950_789_24, -72.067_458_61, 6.233_595_80],
        ),
        (
            181184,
            [80.770_668_99, 96.043_440_81, 6.069_553_81],
            [89.104_002_33, 99.865_619_28, 6.233_595_80],
        ),
    ];
    let mut slabs = Vec::new();
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            name,
            type_guid,
            predefined_type,
            storey_index,
            property_set,
            location_feet,
            rotation_radians,
            solid_shape,
            ..
        } = entity
        else {
            continue;
        };
        // Storey floors are slabs too; the landings are the `LANDING` slabs.
        if ifc_type != "IFCSLAB" || predefined_type.as_deref() != Some("LANDING") {
            continue;
        }
        let Some(SolidShape::TriangulatedFaceSet {
            vertices_feet,
            triangles,
        }) = solid_shape
        else {
            panic!("{name}: a landing without its triangulated body");
        };
        assert!(
            !vertices_feet.is_empty(),
            "{name}: a landing without vertices"
        );
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for vertex in vertices_feet {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(vertex[axis]);
                hi[axis] = hi[axis].max(vertex[axis]);
            }
        }
        slabs.push((
            index,
            name.as_str(),
            type_guid.clone(),
            predefined_type.clone(),
            *storey_index,
            property_set.is_some(),
            *location_feet,
            *rotation_radians,
            lo,
            hi,
            triangles.len(),
        ));
    }
    assert_eq!(slabs.len(), 10, "one landing slab per storey stair");
    let mut by_tag: BTreeMap<u64, Vec<(&str, [f64; 3], [f64; 3], [f64; 3], Option<f64>)>> =
        BTreeMap::new();
    for (
        index,
        name,
        type_guid,
        predefined_type,
        storey,
        has_property_set,
        location,
        rotation,
        lo,
        hi,
        triangles,
    ) in slabs
    {
        assert_eq!(
            predefined_type.as_deref(),
            Some("LANDING"),
            "{name}: PredefinedType"
        );
        assert_eq!(
            storey, None,
            "{name}: a landing hangs off its stair, not off a storey"
        );
        assert!(
            has_property_set,
            "{name}: a landing carries its own BodySource record set"
        );
        // The oracle bounds below are axis-aligned in the stair frame, so the
        // origin-only conversion is exact for this fixture only while every
        // stair is unrotated. Keep that assumption explicit instead of silently
        // treating a future rotated fixture as identity.
        assert!(
            rotation.unwrap_or(0.0).abs() < 1e-9,
            "{name}: this fixture's stair is rotated; apply the stair rotation to the oracle bounds"
        );
        assert_eq!(triangles, 12, "{name}: one box");
        let tag: u64 = type_guid
            .clone()
            .unwrap_or_else(|| panic!("{name}: a landing without its stair's Tag"))
            .parse()
            .unwrap_or_else(|_| panic!("{name}: a non-numeric Tag"));
        let (_, revit_lo, revit_hi) = revit_bounds
            .iter()
            .find(|(each, _, _)| *each == tag)
            .unwrap_or_else(|| panic!("{name}: a tag outside the five stair symbols"));
        // Revit's symbol frame starts at Revit's stair placement; rvt-rs starts
        // at its own placed cell's origin. Use the original stair's origin for
        // both storey copies, since they share the same local geometry.
        let stair_origin = stairs
            .iter()
            .find(|stair| {
                stair.property("MultistoryCopyOf").is_none()
                    && stair.name.ends_with(&format!(":{tag}"))
            })
            .unwrap_or_else(|| panic!("{name}: no original stair with Tag {tag}"))
            .origin;
        for axis in 0..3 {
            let expected_lo = revit_lo[axis] - stair_origin[axis];
            let expected_hi = revit_hi[axis] - stair_origin[axis];
            assert!(
                (lo[axis] - expected_lo).abs() < 1e-4,
                "{name}: local lo[{axis}] = {:.5}, expected {:.5} (Revit 2019's exported slab shifted by the rvt-rs stair origin {:.5})",
                lo[axis],
                expected_lo,
                stair_origin[axis]
            );
            assert!(
                (hi[axis] - expected_hi).abs() < 1e-4,
                "{name}: local hi[{axis}] = {:.5}, expected {:.5} (Revit 2019's exported slab shifted by the rvt-rs stair origin {:.5})",
                hi[axis],
                expected_hi,
                stair_origin[axis]
            );
        }
        assert!(
            (hi[2] - lo[2] - 50.0 / 304.8).abs() < 1e-6,
            "{name}: a 50 mm thick landing"
        );
        let global_id = model
            .global_ids
            .elements
            .get(&index)
            .unwrap_or_else(|| panic!("{name}: a landing without a GlobalId"));
        assert_eq!(global_id.len(), 22, "{name}: GlobalId");
        // Only Pset_SlabCommon: the stair's Reference and IsExternal false.
        let sets: Vec<_> = model
            .entities
            .iter()
            .filter_map(|entity| match entity {
                IfcEntity::ElementPropertySet { element, set } if *element == index => Some(set),
                _ => None,
            })
            .collect();
        assert_eq!(sets.len(), 1, "{name}: one property set");
        let set = sets[0];
        assert_eq!(set.name, "Pset_SlabCommon", "{name}");
        let property = |key: &str| {
            set.properties
                .iter()
                .find(|property| property.name == key)
                .map(|property| &property.value)
        };
        assert!(
            matches!(
                property("Reference"),
                Some(PropertyValue::Identifier(reference))
                    if reference == "150mm max riser 300mm tread"
            ),
            "{name}: Reference"
        );
        assert!(
            matches!(property("IsExternal"), Some(PropertyValue::Boolean(false))),
            "{name}: IsExternal"
        );
        assert_eq!(
            set.properties.len(),
            2,
            "{name}: Pset_SlabCommon properties"
        );
        let record = match &model.entities[index] {
            IfcEntity::BuildingElement {
                property_set: Some(set),
                ..
            } => set,
            _ => panic!("{name}: a landing without BodySource"),
        };
        assert_eq!(record.name, "RvtElementRecordGeometry", "{name}");
        assert_eq!(
            record.properties.len(),
            1,
            "{name}: one landing record property"
        );
        assert_eq!(record.properties[0].name, "BodySource", "{name}");
        assert!(
            matches!(
                &record.properties[0].value,
                PropertyValue::Text(source) if source == "legacy_stair_landing_box"
            ),
            "{name}: landing BodySource"
        );
        by_tag
            .entry(tag)
            .or_default()
            .push((name, location.expect("placement"), lo, hi, rotation));
    }
    // Each symbol's two slabs are its two storey copies: same local bounds and
    // XY placement, one storey apart in world Z, named after the original stair.
    for (tag, list) in &by_tag {
        assert_eq!(list.len(), 2, "{tag}: two storey copies");
        let (name, location, lo, hi, _) = list[0];
        assert_eq!(
            name.rsplit_once(':').expect("the landing suffix").1,
            "1",
            "{tag}: a landing is named like the first flight"
        );
        let copy = list[1];
        assert_eq!(
            copy.0, name,
            "{tag}: the storey copies share the landing's name"
        );
        for axis in 0..2 {
            assert!(
                (copy.1[axis] - location[axis]).abs() < 1e-6,
                "{tag}: placement"
            );
            assert!((copy.2[axis] - lo[axis]).abs() < 1e-6, "{tag}: local lo");
            assert!((copy.3[axis] - hi[axis]).abs() < 1e-6, "{tag}: local hi");
        }
        let storey_height = 3.8 / 0.3048;
        assert!(
            (copy.1[2] - location[2] - storey_height).abs() < 1e-3,
            "{tag}: the second slab is one 3.8 m storey above the first"
        );
    }
    // Every slab is owned by exactly one IFCSTAIR aggregate: a storey stair of
    // the same Tag, at the same placement, whose name the slab's extends.
    for entity in &model.entities {
        let IfcEntity::Aggregate { whole, parts } = entity else {
            continue;
        };
        let Some(IfcEntity::BuildingElement {
            ifc_type,
            name,
            type_guid,
            location_feet,
            rotation_radians,
            ..
        }) = model.entities.get(*whole)
        else {
            continue;
        };
        if ifc_type != "IFCSTAIR" {
            continue;
        }
        for part in parts {
            let IfcEntity::BuildingElement {
                ifc_type,
                name: part_name,
                location_feet: part_location,
                rotation_radians: part_rotation,
                ..
            } = &model.entities[*part]
            else {
                continue;
            };
            if ifc_type != "IFCSLAB" {
                continue;
            }
            let stem = name.as_str();
            assert_eq!(
                *part_name,
                format!("{stem}:1"),
                "a landing is named like its stair's first flight"
            );
            assert_eq!(
                part_location, location_feet,
                "{part_name}: the stair's placement"
            );
            assert_eq!(
                part_rotation, rotation_radians,
                "{part_name}: the stair's rotation"
            );
            assert!(type_guid.is_some());
        }
    }
}

/// Issue #2559 only touches pre-2024 sketched stairs. The assembled stairs of
/// the 2022 and 2024 RAC advanced saves still contain their flights and keep
/// their body-less stair elements and railings.
#[test]
fn rac_advanced_2022_and_2024_assembled_stairs_are_unchanged() {
    for file in [
        "2022-racadvancedsampleproject.rvt",
        "2024-racadvancedsampleproject.rvt",
    ] {
        let Some(model) = model(file) else {
            continue;
        };
        let mut stairs = 0;
        let mut flights = 0;
        let mut railings = 0;
        for entity in &model.entities {
            let IfcEntity::BuildingElement { ifc_type, .. } = entity else {
                continue;
            };
            match ifc_type.as_str() {
                "IFCSTAIR" => stairs += 1,
                "IFCSTAIRFLIGHT" => flights += 1,
                "IFCRAILING" => railings += 1,
                _ => {}
            }
        }
        assert_eq!((stairs, flights, railings), (10, 20, 35), "{file}");
    }
}
