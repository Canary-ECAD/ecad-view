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

    // Índice de dispositivos y metadatos para enriquecer las vistas de placa,
    // además de BOM, lista de montaje, cortes y plano de mecanizado desde AML.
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
        write_aml_manufacturing(&rev_cache, &aml);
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

#[derive(Serialize)]
struct BomItem {
    part_number: String,
    manufacturer: Option<String>,
    description: Option<String>,
    gtin: Option<String>,
    datasheet: Option<String>,
    quantity: usize,
}

#[derive(Serialize)]
struct MountingItem {
    designation: String,
    plate: String,
    role: Option<String>,
    part_number: Option<String>,
    x: f64,
    y: f64,
    z: f64,
}

#[derive(Serialize)]
struct CutItem {
    designation: String,
    plate: Option<String>,
    role: String,
    part_number: Option<String>,
    length: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
}

fn write_aml_manufacturing(rev_cache: &std::path::Path, aml: &ecad_core::aml::Aml) {
    use std::collections::BTreeMap;

    let mut bom_map: BTreeMap<String, BomItem> = BTreeMap::new();
    let mut mounting: Vec<MountingItem> = Vec::new();
    let mut cuts: Vec<CutItem> = Vec::new();
    let mut holes_by_plate: BTreeMap<String, Vec<(String, f64, f64, String)>> = BTreeMap::new();

    for (idx, el) in aml.elements.iter().enumerate() {
        if let Some(pn) = &el.part_number {
            let art = el.article.as_deref().and_then(|k| aml.articles.get(k));
            let entry = bom_map.entry(pn.clone()).or_insert_with(|| BomItem {
                part_number: pn.clone(),
                manufacturer: art.and_then(|a| a.manufacturer.clone()),
                description: art
                    .and_then(|a| a.description.as_ref())
                    .and_then(|m| m.values().next().cloned()),
                gtin: art.and_then(|a| a.gtin.clone()),
                datasheet: art.and_then(|a| a.links.first().map(|l| l.url.clone())),
                quantity: 0,
            });
            entry.quantity += 1;
        }

        let plate_name = aml.plate_of(idx).map(|pi| aml.elements[pi].name.clone());
        if let (Some(plate), Some(frame)) = (&plate_name, &el.frame) {
            mounting.push(MountingItem {
                designation: el.name.clone(),
                plate: plate.clone(),
                role: el.role.clone(),
                part_number: el.part_number.clone(),
                x: frame.x,
                y: frame.y,
                z: frame.z,
            });
        }

        if let Some(role) = &el.role
            && (role == "Wire duct" || role == "Mounting rail")
        {
            cuts.push(CutItem {
                designation: el.name.clone(),
                plate: plate_name.clone(),
                role: role.clone(),
                part_number: el.part_number.clone(),
                length: el.dimensions.length,
                width: el.dimensions.width,
                height: el.dimensions.height,
            });
        }

        if let Some(role) = &el.role
            && (role == "Drill hole" || role == "Threaded hole")
        {
            let plate = plate_name.unwrap_or_else(|| "sin_placa".into());
            let (x, y) = el.frame.as_ref().map_or((0.0, 0.0), |f| (f.x, f.y));
            let label = el
                .dimensions
                .thread
                .clone()
                .or_else(|| el.dimensions.diameter.map(|d| format!("Ø{d:.1}")))
                .unwrap_or_else(|| role.clone());
            let r = el.dimensions.diameter.unwrap_or(5.0) * 0.5;
            holes_by_plate.entry(plate).or_default().push((
                el.name.clone(),
                x,
                y,
                format!("{label}|{r:.2}"),
            ));
        }
    }

    // Ordenar lista de montaje por placa, luego Y (carril) y X (izquierda a derecha).
    mounting.sort_by(|a, b| {
        a.plate
            .cmp(&b.plate)
            .then_with(|| a.y.total_cmp(&b.y))
            .then_with(|| a.x.total_cmp(&b.x))
    });

    let bom: Vec<BomItem> = bom_map.into_values().collect();
    if let Ok(b) = serde_json::to_vec(&bom) {
        let _ = std::fs::write(rev_cache.join("bom.json"), b);
    }
    if let Ok(b) = serde_json::to_vec(&mounting) {
        let _ = std::fs::write(rev_cache.join("mounting.json"), b);
    }
    if let Ok(b) = serde_json::to_vec(&cuts) {
        let _ = std::fs::write(rev_cache.join("cuts.json"), b);
    }

    let drill_dir = rev_cache.join("drilling");
    let _ = std::fs::create_dir_all(&drill_dir);
    let mut all_holes = Vec::new();
    for (plate, holes) in &holes_by_plate {
        all_holes.extend(holes.iter().cloned());
        let svg = render_drilling_svg(plate, holes);
        let _ = std::fs::write(drill_dir.join(format!("{}.svg", sanitize_slug(plate))), svg);
    }
    let _ = std::fs::write(
        drill_dir.join("all.svg"),
        render_drilling_svg("Todas las placas", &all_holes),
    );
}

fn render_drilling_svg(title: &str, holes: &[(String, f64, f64, String)]) -> String {
    use std::fmt::Write;
    if holes.is_empty() {
        return r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"></svg>"#.into();
    }
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (_, x, y, _) in holes {
        min_x = min_x.min(*x);
        min_y = min_y.min(-*y);
        max_x = max_x.max(*x);
        max_y = max_y.max(-*y);
    }
    let vx = min_x - 20.0;
    let vy = min_y - 20.0;
    let vw = (max_x - min_x + 40.0).max(40.0);
    let vh = (max_y - min_y + 40.0).max(40.0);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx:.1} {vy:.1} {vw:.1} {vh:.1}" width="{vw:.1}mm" height="{vh:.1}mm">"#,
    );
    let _ = write!(svg, "<title>{title}</title>");
    for (name, x, y, meta) in holes {
        let (label, r_str) = meta.split_once('|').unwrap_or((meta.as_str(), "2.5"));
        let r: f64 = r_str.parse().unwrap_or(2.5);
        let sy = -*y;
        let _ = write!(
            svg,
            r##"<g data-hole="{name}"><circle cx="{x:.1}" cy="{sy:.1}" r="{r:.1}" fill="none" stroke="#b91c1c" stroke-width="0.6"/><text x="{:.1}" y="{:.1}" font-size="4" fill="#0f172a">{label} ({x:.0},{y:.0})</text></g>"##,
            x + r + 1.0,
            sy
        );
    }
    svg.push_str("</svg>");
    svg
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
