//! Procesado en segundo plano de ficheros `.epdz` subidos al servidor.

use std::collections::HashMap;
use std::path::PathBuf;

use ecad_core::{Epdz, svg};
use ecad_front::{PartMeta, ViewPlane, project_svg_with_meta, project_wire_path};
use serde::Serialize;

use crate::config::Config;
use crate::db::Db;

pub struct UploadJobInput {
    pub job_id: i64,
    pub proyecto_id: i64,
    pub usuario_id: i64,
    pub epdz_rel: String,
    pub epdz_path: PathBuf,
    pub notas: String,
}

/// Procesa `input.epdz_path` en `spawn_blocking`, guarda los artefactos en
/// caché y actualiza el estado de `input.job_id`.
pub async fn process_upload(db: Db, config: Config, input: UploadJobInput) {
    let job_id = input.job_id;
    let db_err = db.clone();
    let res = tokio::task::spawn_blocking(move || process_sync(&db, &config, &input)).await;

    match res {
        Ok(Ok(rev_id)) => {
            let _ = db_err.update_upload_job(job_id, "completado", 100, None, Some(rev_id));
        }
        Ok(Err(e)) => {
            tracing::error!("error procesando subida {job_id}: {e}");
            let _ = db_err.update_upload_job(job_id, "error", 100, Some(&e), None);
        }
        Err(e) => {
            tracing::error!("panic procesando subida {job_id}: {e}");
            let _ = db_err.update_upload_job(job_id, "error", 100, Some("fallo interno"), None);
        }
    }
}

fn process_sync(db: &Db, config: &Config, input: &UploadJobInput) -> Result<i64, String> {
    db.update_upload_job(input.job_id, "procesando", 10, None, None)
        .map_err(|e| e.to_string())?;

    let epdz = Epdz::open(&input.epdz_path).map_err(|e| format!("no se pudo abrir .epdz: {e}"))?;
    let project = epdz.project();
    db.update_upload_job(input.job_id, "procesando", 40, None, None)
        .map_err(|e| e.to_string())?;

    let rev = db
        .insert_revision(
            input.proyecto_id,
            &input.epdz_rel,
            input.usuario_id,
            &input.notas,
        )
        .map_err(|e| e.to_string())?;

    let rev_cache = config.cache_dir().join(format!("rev_{}", rev.id));
    let pages_dir = rev_cache.join("pages");
    let assets_dir = rev_cache.join("assets");
    let plates_dir = rev_cache.join("plates");
    std::fs::create_dir_all(&pages_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&assets_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&plates_dir).map_err(|e| e.to_string())?;

    let project_json = serde_json::to_vec(&project).map_err(|e| e.to_string())?;
    std::fs::write(rev_cache.join("project.json"), project_json).map_err(|e| e.to_string())?;

    let asset_prefix = format!("/api/revisions/{}/assets/", rev.id);
    for (idx, page) in project.pages.iter().enumerate() {
        let Some(data) = page.file.as_deref().and_then(|f| epdz.get(f)) else {
            continue;
        };
        let text = String::from_utf8_lossy(data);
        if let Ok(clean) = svg::sanitize_with(&text, Some(&asset_prefix)) {
            let _ = std::fs::write(pages_dir.join(format!("{}.svg", idx + 1)), clean);
        }
    }

    for entry in epdz.images() {
        if entry.name.contains("/pagesvg/")
            && let Some(file_name) = entry.name.rsplit('/').next()
        {
            let _ = std::fs::write(assets_dir.join(file_name), &entry.data);
        }
    }

    db.update_upload_job(input.job_id, "procesando", 75, None, Some(rev.id))
        .map_err(|e| e.to_string())?;

    // Índice de dispositivos y metadatos para enriquecer las vistas de placa.
    let mut part_meta: HashMap<String, PartMeta> = HashMap::new();
    if let Ok(Some(aml)) = epdz.aml() {
        for (k, idx) in aml.by_key() {
            let el = &aml.elements[idx];
            part_meta.insert(
                k.to_owned(),
                PartMeta {
                    designation: el.name.clone(),
                    part_number: el.part_number.clone(),
                },
            );
        }
    }

    let mut devices = Vec::new();
    for f in &project.functions {
        let part_number = f.parts.first().map(|p| p.number.clone());
        if !f.designation.full.is_empty() || f.svg_id.is_some() || part_number.is_some() {
            devices.push(DeviceEntry {
                designation: f.designation.full.clone(),
                part_number,
                oid: f.oid.clone(),
                svg_id: f.svg_id.clone(),
                pages: f.pages.clone(),
            });
        }
    }
    if let Ok(dev_json) = serde_json::to_vec(&devices) {
        let _ = std::fs::write(rev_cache.join("devices.json"), dev_json);
    }

    let mut scenes_by_space: HashMap<String, ecad_core::e3d::Scene> = HashMap::new();
    for space in &project.installation_spaces {
        let Some(file) = &space.file else { continue };
        if let Ok(scene) = epdz.scene(file) {
            let parts = scene.parts.iter().filter(|p| p.kind().is_physical());
            let svg = project_svg_with_meta(&scene, parts, ViewPlane::default(), &part_meta);
            let slug = sanitize_slug(space.code.as_deref().unwrap_or(&space.name));
            let _ = std::fs::write(plates_dir.join(format!("{slug}.svg")), svg);
            scenes_by_space.insert(slug, scene);
        }
    }

    let mut wire_paths: HashMap<String, Vec<[f64; 2]>> = HashMap::new();
    for c in &project.connections {
        let key = format!(
            "{}->{}",
            c.source.designation.full, c.target.designation.full
        );
        let space_slug = c.installation_space.as_deref().map(sanitize_slug);
        let scene = space_slug
            .as_deref()
            .and_then(|s| scenes_by_space.get(s))
            .or_else(|| scenes_by_space.values().next());
        let src_xyz = c
            .source
            .position
            .as_ref()
            .map(|v| [v.value[0] as f32, v.value[1] as f32, v.value[2] as f32]);
        let dst_xyz = c
            .target
            .position
            .as_ref()
            .map(|v| [v.value[0] as f32, v.value[1] as f32, v.value[2] as f32]);
        let pts = project_wire_path(
            scene,
            c.wire_3d.as_deref(),
            src_xyz,
            dst_xyz,
            ViewPlane::default(),
        );
        if !pts.is_empty() {
            wire_paths.insert(key, pts);
        }
    }
    if let Ok(wp_json) = serde_json::to_vec(&wire_paths) {
        let _ = std::fs::write(rev_cache.join("wire_paths.json"), wp_json);
    }

    Ok(rev.id)
}

#[derive(Serialize)]
struct DeviceEntry {
    designation: String,
    part_number: Option<String>,
    oid: Option<String>,
    svg_id: Option<String>,
    pages: Vec<i64>,
}

pub fn sanitize_slug(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
