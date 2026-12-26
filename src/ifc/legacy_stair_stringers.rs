//! Stringers of legacy sketch stairs, from their saved drawings (#2559).
//!
//! A legacy stair's saved drawing holds its storey cells in one element. Each cell draws its
//! open treads and risers, its landing slab and, where the stair has them, its stringers, all
//! as separate closed solids of saved triangles. The stringers are the closed manifold solids
//! drawn with render style 170392 that enclose at least 0.002 m³ (on the sample the smallest
//! stringer is 0.003150 m³; the 25 trim strips stay below 0.002 m³). Each becomes an
//! `IFCMEMBER` under its storey's `IFCSTAIR`, as Revit's own export puts it.
//!
//! Clean-room: the rule comes from the saved drawing and measurements of Revit's IFC export;
//! no exporter source was read.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::HashMap;

use super::IfcModel;
use super::entities::{BrepTriangle, IfcEntity, Property, PropertySet, PropertyValue, SolidShape};
use super::export_content::{
    ELEMENT_RECORD_PROPERTY_SET, FAMILY_NAME_PROPERTY, TYPE_NAME_PROPERTY,
};
use super::saved_meshes::{
    SAVED_MESH_BODY_SOURCE, SavedMeshReport, aggregate_stair_part, local_mesh,
};
use crate::native_saved_mesh::Primitive;

/// The render style the stringers and their trim strips are drawn with.
pub(super) const STRINGER_RENDER_STYLE: i64 = 170_392;
/// Vertices closer than this, in feet, are the same vertex when triangles are joined.
const VERTEX_STEP_FEET: f64 = 1e-4;
/// Solids smaller than this volume (m³) are trim strips, not stringers. 0.002 m³ lies between
/// the largest trim strip (0.001040 m³) and the smallest stringer (0.003150 m³) on the sample.
const MIN_STRINGER_VOLUME_CUBIC_METRES: f64 = 0.002;
const CUBIC_FEET_PER_CUBIC_METRE: f64 = 35.314_666_721_488_6;

/// One closed manifold solid of a stair cell's saved drawing, in the cell's frame, feet.
#[derive(Debug, Clone)]
pub(super) struct StairStringer {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<BrepTriangle>,
    pub volume_cubic_feet: f64,
}

/// A vertex in integer units of 1e-4 ft: the position rounded to 1e-4 ft, independent of the
/// sign of a zero coordinate.
fn vertex_key(point: [f64; 3]) -> [i64; 3] {
    [
        (point[0] / VERTEX_STEP_FEET).round() as i64,
        (point[1] / VERTEX_STEP_FEET).round() as i64,
        (point[2] / VERTEX_STEP_FEET).round() as i64,
    ]
}

type EdgeKey = (i64, i64, i64, i64, i64, i64);

fn edge_key(start: [i64; 3], end: [i64; 3]) -> EdgeKey {
    let (low, high) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    (low[0], low[1], low[2], high[0], high[1], high[2])
}

fn triangle_keys(triangle: &BrepTriangle, vertices: &[[f64; 3]]) -> Option<[[i64; 3]; 3]> {
    let a = vertices.get(triangle.0 as usize)?;
    let b = vertices.get(triangle.1 as usize)?;
    let c = vertices.get(triangle.2 as usize)?;
    Some([vertex_key(*a), vertex_key(*b), vertex_key(*c)])
}

fn find(parent: &mut [usize], mut item: usize) -> usize {
    while parent[item] != item {
        parent[item] = parent[parent[item]];
        item = parent[item];
    }
    item
}

fn union(parent: &mut [usize], left: usize, right: usize) {
    let left = find(parent, left);
    let right = find(parent, right);
    if left != right {
        parent[left] = right;
    }
}

/// The stringers a stair cell's saved primitives draw. Split the render-style-170392 triangles
/// into individual triangles, join triangles sharing an undirected edge (vertices rounded to
/// 1e-4 ft), keep components whose every edge is shared by exactly two triangles and whose
/// volume is at least 0.002 m³, and return each as a triangulated solid in the cell's frame.
///
/// The vertices and triangles are local to the cell at `placement`, as [`local_mesh`] makes
/// them. Empty when the cell has no stringer triangles.
pub(super) fn stringer_shells(
    primitives: &[Primitive],
    placement: [f64; 3],
    rotation_radians: Option<f64>,
) -> Vec<StairStringer> {
    let style_primitives: Vec<Primitive> = primitives
        .iter()
        .filter(|primitive| primitive.render_style_id == STRINGER_RENDER_STYLE)
        .cloned()
        .collect();
    if style_primitives.is_empty() {
        return Vec::new();
    }
    let (local_vertices, local_triangles) =
        local_mesh(&style_primitives, placement, rotation_radians);
    if local_triangles.is_empty() {
        return Vec::new();
    }

    // Triangle-level union-find: triangles sharing an undirected edge belong to one solid.
    let mut parent: Vec<usize> = (0..local_triangles.len()).collect();
    let mut first_on_edge: HashMap<EdgeKey, usize> = HashMap::new();
    for (index, triangle) in local_triangles.iter().enumerate() {
        let Some(points) = triangle_keys(triangle, &local_vertices) else {
            continue;
        };
        let [a, b, c] = points;
        for (start, end) in [(a, b), (b, c), (c, a)] {
            if start == end {
                continue;
            }
            let key = edge_key(start, end);
            match first_on_edge.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    union(&mut parent, index, *entry.get());
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(index);
                }
            }
        }
    }
    let mut components: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..local_triangles.len() {
        let root = find(&mut parent, index);
        components.entry(root).or_default().push(index);
    }
    let mut shells = Vec::new();
    for mut triangles in components.into_values() {
        triangles.sort_unstable();
        // An edge can only be shared by two triangles in a closed manifold; any other count
        // rejects the whole component.
        let mut edges: HashMap<EdgeKey, usize> = HashMap::new();
        let mut closed = true;
        for &index in &triangles {
            let triangle = &local_triangles[index];
            let Some(points) = triangle_keys(triangle, &local_vertices) else {
                closed = false;
                break;
            };
            let [a, b, c] = points;
            for (start, end) in [(a, b), (b, c), (c, a)] {
                if start == end {
                    closed = false;
                    break;
                }
                *edges.entry(edge_key(start, end)).or_insert(0) += 1;
            }
            if !closed {
                break;
            }
        }
        if !closed || edges.values().any(|&count| count != 2) {
            continue;
        }
        let mut volume = 0.0;
        for &index in &triangles {
            let triangle = &local_triangles[index];
            let [a, b, c] = [
                local_vertices[triangle.0 as usize],
                local_vertices[triangle.1 as usize],
                local_vertices[triangle.2 as usize],
            ];
            volume += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
        }
        let volume_cubic_feet = (volume / 6.0).abs();
        if volume_cubic_feet / CUBIC_FEET_PER_CUBIC_METRE < MIN_STRINGER_VOLUME_CUBIC_METRES {
            continue;
        }
        // Compact the component to its own vertices, in first-triangle order.
        let mut remap: HashMap<[i64; 3], u32> = HashMap::new();
        let mut vertices = Vec::new();
        let mut out_triangles = Vec::with_capacity(triangles.len());
        for &index in &triangles {
            let triangle = &local_triangles[index];
            let points = [
                local_vertices[triangle.0 as usize],
                local_vertices[triangle.1 as usize],
                local_vertices[triangle.2 as usize],
            ];
            let mut ids = [0u32; 3];
            for (slot, point) in points.iter().enumerate() {
                let key = vertex_key(*point);
                ids[slot] = *remap.entry(key).or_insert_with(|| {
                    vertices.push(*point);
                    (vertices.len() - 1) as u32
                });
            }
            if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
                closed = false;
                break;
            }
            out_triangles.push(BrepTriangle(ids[0], ids[1], ids[2]));
        }
        if !closed {
            continue;
        }
        shells.push(StairStringer {
            vertices,
            triangles: out_triangles,
            volume_cubic_feet,
        });
    }
    // A deterministic order, so k in each member's name and GlobalId never depends on hash
    // iteration: larger solids first, then by bounding box centre.
    shells.sort_by(|left, right| {
        // Volumes of one solid drawn at different heights can differ in the last bits of the
        // triple-product sum; compare millionths of a cubic foot to keep the order stable.
        let left_micro = (left.volume_cubic_feet * 1e6).round() as i64;
        let right_micro = (right.volume_cubic_feet * 1e6).round() as i64;
        right_micro.cmp(&left_micro).then_with(|| {
            centre(left)
                .partial_cmp(&centre(right))
                .unwrap_or(Ordering::Equal)
        })
    });
    shells
}

fn centre(shell: &StairStringer) -> [f64; 3] {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for vertex in &shell.vertices {
        for axis in 0..3 {
            low[axis] = low[axis].min(vertex[axis]);
            high[axis] = high[axis].max(vertex[axis]);
        }
    }
    [
        (low[0] + high[0]) / 2.0,
        (low[1] + high[1]) / 2.0,
        (low[2] + high[2]) / 2.0,
    ]
}

fn property_text(set: &PropertySet, name: &str) -> Option<String> {
    set.properties.iter().find_map(|property| {
        if property.name == name {
            if let PropertyValue::Text(text) = &property.value {
                return Some(text.clone());
            }
        }
        None
    })
}

fn stringer_global_id(stem: &str, number: usize) -> String {
    crate::revit_global_ids::hashed_global_id(&format!("IfcMember:Stringer:{stem}:{number}"))
}

/// Give each storey's stair the stringers its own cell draws (#2559).
///
/// `parts` pairs a stair entity's index with the stringers of the cell drawn for it, in the
/// stair's own frame. Each stringer becomes an `IFCMEMBER` at the stair's placement, with the
/// stair's Tag and storey, the material of style 170392, a `Pset_MemberCommon` as Revit writes
/// for a stair member, and a place in the stair's aggregate.
pub(super) fn attach_stringers(
    model: &mut IfcModel,
    styles: &BTreeMap<i64, usize>,
    parts: &[(usize, Vec<StairStringer>)],
    report: &mut SavedMeshReport,
) {
    let material_index = styles.get(&STRINGER_RENDER_STYLE).copied();
    for (stair_index, shells) in parts {
        let stair_index = *stair_index;
        if shells.is_empty() {
            continue;
        }
        let Some((
            stair_name,
            stair_tag,
            origin,
            rotation_radians,
            storey_index,
            family_name,
            type_name,
        )) = stair_stringer_context(model, stair_index)
        else {
            continue;
        };
        let reference = type_name.clone().unwrap_or_else(|| stair_name.clone());
        let global_id_stem = model
            .global_ids
            .elements
            .get(&stair_index)
            .cloned()
            .unwrap_or_else(|| format!("{stair_tag}:{stair_name}:{storey_index:?}"));
        for (slot, shell) in shells.iter().enumerate() {
            let number = slot + 1;
            let mut properties = Vec::new();
            if let Some(family) = &family_name {
                properties.push(Property {
                    name: FAMILY_NAME_PROPERTY.into(),
                    value: PropertyValue::Text(family.clone()),
                });
            }
            if let Some(type_name) = &type_name {
                properties.push(Property {
                    name: TYPE_NAME_PROPERTY.into(),
                    value: PropertyValue::Text(type_name.clone()),
                });
            }
            properties.push(Property {
                name: "BodySource".into(),
                value: PropertyValue::Text(SAVED_MESH_BODY_SOURCE.into()),
            });
            let member = IfcEntity::BuildingElement {
                ifc_type: "IFCMEMBER".into(),
                name: format!("{stair_name}:{number}"),
                type_guid: Some(stair_tag.clone()),
                predefined_type: None,
                storey_index,
                material_index,
                property_set: Some(PropertySet {
                    name: ELEMENT_RECORD_PROPERTY_SET.into(),
                    properties,
                }),
                location_feet: Some(origin),
                rotation_radians,
                extrusion: None,
                host_element_index: None,
                material_layer_set_index: None,
                material_profile_set_index: None,
                solid_shape: Some(SolidShape::TriangulatedFaceSet {
                    vertices_feet: shell.vertices.clone(),
                    triangles: shell.triangles.clone(),
                }),
                representation_map_index: None,
            };
            let member_index = model.entities.len();
            model.entities.push(member);
            model
                .global_ids
                .elements
                .insert(member_index, stringer_global_id(&global_id_stem, number));
            model.entities.push(IfcEntity::ElementPropertySet {
                element: member_index,
                set: PropertySet {
                    name: "Pset_MemberCommon".into(),
                    properties: vec![
                        Property {
                            name: "IsExternal".into(),
                            value: PropertyValue::Boolean(false),
                        },
                        Property {
                            name: "LoadBearing".into(),
                            value: PropertyValue::Boolean(true),
                        },
                        Property {
                            name: "Reference".into(),
                            value: PropertyValue::Identifier(reference.clone()),
                        },
                    ],
                },
            });
            aggregate_stair_part(model, stair_index, member_index);
            report.legacy_stringers += 1;
        }
    }
}

type StairStringerContext = (
    String,
    String,
    [f64; 3],
    Option<f64>,
    Option<usize>,
    Option<String>,
    Option<String>,
);

fn stair_stringer_context(model: &IfcModel, stair_index: usize) -> Option<StairStringerContext> {
    let IfcEntity::BuildingElement {
        ifc_type,
        name,
        type_guid,
        location_feet,
        rotation_radians,
        storey_index,
        property_set,
        ..
    } = model.entities.get(stair_index)?
    else {
        return None;
    };
    if ifc_type != "IFCSTAIR" {
        return None;
    }
    let set = property_set.as_ref()?;
    Some((
        name.clone(),
        type_guid.clone()?,
        (*location_feet)?,
        *rotation_radians,
        *storey_index,
        property_text(set, FAMILY_NAME_PROPERTY),
        property_text(set, TYPE_NAME_PROPERTY),
    ))
}
