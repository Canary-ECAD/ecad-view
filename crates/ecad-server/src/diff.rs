//! Comparación entre dos revisiones de un proyecto (cables y piezas).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WireChange {
    pub clave: String,
    pub campos: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartChange {
    pub designation: String,
    pub detalle: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RevisionDiff {
    pub added_wires: Vec<String>,
    pub removed_wires: Vec<String>,
    pub modified_wires: Vec<WireChange>,
    pub added_parts: Vec<String>,
    pub removed_parts: Vec<String>,
    pub moved_parts: Vec<PartChange>,
}

fn wire_key(c: &serde_json::Value) -> String {
    let src = c["source"]["designation"]["full"].as_str().unwrap_or("");
    let dst = c["target"]["designation"]["full"].as_str().unwrap_or("");
    format!("{src}->{dst}")
}

/// Compara dos `project.json` (y opcionalmente `mounting.json`) devolviendo las
/// diferencias exactas por clave estable.
pub fn diff_revisions(
    old_project: &serde_json::Value,
    new_project: &serde_json::Value,
    old_mounting: &[serde_json::Value],
    new_mounting: &[serde_json::Value],
) -> RevisionDiff {
    let old_wires = index_wires(old_project);
    let new_wires = index_wires(new_project);

    let mut added_wires = Vec::new();
    let mut removed_wires = Vec::new();
    let mut modified_wires = Vec::new();

    for k in new_wires.keys() {
        if !old_wires.contains_key(k) {
            added_wires.push(k.clone());
        }
    }
    for (k, old_w) in &old_wires {
        match new_wires.get(k) {
            None => removed_wires.push(k.clone()),
            Some(new_w) => {
                let mut campos = Vec::new();
                for field in [
                    "cross_section",
                    "color",
                    "length",
                    "conductor_type",
                    "potential",
                    "cable",
                ] {
                    if old_w[field] != new_w[field] {
                        campos.push(field.to_owned());
                    }
                }
                if !campos.is_empty() {
                    modified_wires.push(WireChange {
                        clave: k.clone(),
                        campos,
                    });
                }
            }
        }
    }

    let old_parts = index_parts(old_mounting);
    let new_parts = index_parts(new_mounting);
    let old_keys: BTreeSet<_> = old_parts.keys().cloned().collect();
    let new_keys: BTreeSet<_> = new_parts.keys().cloned().collect();

    let added_parts: Vec<String> = new_keys.difference(&old_keys).cloned().collect();
    let removed_parts: Vec<String> = old_keys.difference(&new_keys).cloned().collect();
    let mut moved_parts = Vec::new();
    for k in old_keys.intersection(&new_keys) {
        let a = old_parts[k];
        let b = new_parts[k];
        if a["part_number"] != b["part_number"]
            || (a["x"].as_f64().unwrap_or(0.0) - b["x"].as_f64().unwrap_or(0.0)).abs() > 0.5
            || (a["y"].as_f64().unwrap_or(0.0) - b["y"].as_f64().unwrap_or(0.0)).abs() > 0.5
        {
            moved_parts.push(PartChange {
                designation: k.clone(),
                detalle: "posición o artículo modificado".into(),
            });
        }
    }

    RevisionDiff {
        added_wires,
        removed_wires,
        modified_wires,
        added_parts,
        removed_parts,
        moved_parts,
    }
}

fn index_wires(project: &serde_json::Value) -> BTreeMap<String, &serde_json::Value> {
    let mut map = BTreeMap::new();
    if let Some(arr) = project["connections"].as_array() {
        for c in arr {
            map.insert(wire_key(c), c);
        }
    }
    map
}

fn index_parts(mounting: &[serde_json::Value]) -> BTreeMap<String, &serde_json::Value> {
    let mut map = BTreeMap::new();
    for p in mounting {
        if let Some(des) = p["designation"].as_str() {
            map.insert(des.to_owned(), p);
        }
    }
    map
}
