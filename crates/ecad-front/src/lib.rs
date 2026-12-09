//! Proyección frontal 2D de placas y armarios: de la escena E3D a un SVG
//! acotado en milímetros.
//!
//! Incluye siluetas (envolvente convexa 2D), cantos (`mesh.edges`), orden de
//! profundidad, etiquetas de designación y proyección de recorridos de cable.

use std::collections::HashMap;
use std::fmt::Write;

use ecad_core::e3d::{Part, PartKind, Primitive, Scene, Vec3, dot, transform_point};

/// Dirección de proyección ortográfica (ejes ortonormales en coordenadas del
/// mundo: `right` hacia la derecha del SVG, `up` hacia arriba, `depth` hacia el
/// observador).
#[derive(Debug, Clone, Copy)]
pub struct ViewPlane {
    pub right: Vec3,
    pub up: Vec3,
    pub depth: Vec3,
}

impl Default for ViewPlane {
    /// Vista frontal estándar en EPLAN: X a la derecha, Z arriba, Y hacia el fondo.
    fn default() -> Self {
        Self {
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            depth: [0.0, -1.0, 0.0],
        }
    }
}

impl ViewPlane {
    pub fn project_2d(self, p: Vec3) -> [f64; 2] {
        [f64::from(dot(p, self.right)), -f64::from(dot(p, self.up))]
    }
}

/// Metadatos opcionales por pieza (`typeId/objectId`) para enriquecer el SVG.
#[derive(Debug, Clone, Default)]
pub struct PartMeta {
    pub designation: String,
    pub part_number: Option<String>,
}

/// Proyecta las piezas dadas de `scene` a un SVG en milímetros usando `plane`.
pub fn project_svg<'a>(
    scene: &Scene,
    parts: impl IntoIterator<Item = &'a Part>,
    plane: ViewPlane,
) -> String {
    project_svg_with_meta(scene, parts, plane, &HashMap::new())
}

/// Igual que [`project_svg`], añadiendo designación y artículo cuando se conocen.
pub fn project_svg_with_meta<'a>(
    scene: &Scene,
    parts: impl IntoIterator<Item = &'a Part>,
    plane: ViewPlane,
    meta: &HashMap<String, PartMeta>,
) -> String {
    let mut items: Vec<ProjectedPart> = Vec::new();
    let (mut g_min_x, mut g_min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut g_max_x, mut g_max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);

    for part in parts {
        let mesh = scene.mesh_of(part);
        if !mesh.has_positions || mesh.vertex_count() == 0 {
            continue;
        }
        let mut pts = Vec::with_capacity(mesh.vertex_count());
        let (mut p_min_x, mut p_min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut p_max_x, mut p_max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut depth_sum = 0.0f64;

        let world_verts: Vec<Vec3> = (0..mesh.vertex_count())
            .map(|i| transform_point(&part.transform, mesh.position(i)))
            .collect();

        for &p in &world_verts {
            let [x, y] = plane.project_2d(p);
            let z = f64::from(dot(p, plane.depth));
            g_min_x = g_min_x.min(x);
            g_min_y = g_min_y.min(y);
            g_max_x = g_max_x.max(x);
            g_max_y = g_max_y.max(y);
            p_min_x = p_min_x.min(x);
            p_min_y = p_min_y.min(y);
            p_max_x = p_max_x.max(x);
            p_max_y = p_max_y.max(y);
            depth_sum += z;
            pts.push([x, y]);
        }

        let hull = convex_hull(pts);
        if hull.len() < 3 {
            continue;
        }

        // Cantos (aristas `Lines`) proyectados a 2D para que la placa sea reconocible.
        let mut edges = Vec::new();
        for eg in &mesh.edges {
            if eg.elements.mode != Primitive::Lines {
                continue;
            }
            for seg in eg.elements.indices.as_chunks::<2>().0 {
                let (a, b) = (usize::from(seg[0]), usize::from(seg[1]));
                if a < world_verts.len() && b < world_verts.len() {
                    edges.push([
                        plane.project_2d(world_verts[a]),
                        plane.project_2d(world_verts[b]),
                    ]);
                }
            }
        }

        items.push(ProjectedPart {
            key: part.key(),
            kind: part.kind(),
            depth: depth_sum / world_verts.len() as f64,
            center: [(p_min_x + p_max_x) * 0.5, (p_min_y + p_max_y) * 0.5],
            width: p_max_x - p_min_x,
            hull,
            edges,
        });
    }

    if items.is_empty() {
        return r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 0"></svg>"#.into();
    }

    items.sort_by(|a, b| a.depth.total_cmp(&b.depth));

    let margin = 10.0;
    let vx = g_min_x - margin;
    let vy = g_min_y - margin;
    let vw = (g_max_x - g_min_x + 2.0 * margin).max(1.0);
    let vh = (g_max_y - g_min_y + 2.0 * margin).max(1.0);

    let mut svg = String::with_capacity(items.len() * 256 + 512);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx:.2} {vy:.2} {vw:.2} {vh:.2}" width="{vw:.2}mm" height="{vh:.2}mm">"#,
    );
    let _ = writeln!(
        svg,
        r##"  <style>polygon{{stroke:#1e293b;stroke-width:0.6;vector-effect:non-scaling-stroke;fill:#e2e8f0;fill-opacity:0.85}}polygon[data-kind="MountingSurface"]{{fill:#cbd5e1;fill-opacity:0.5}}polygon[data-kind="WireDuct"]{{fill:#bfdbfe}}polygon[data-kind="MountingRail"]{{fill:#fde68a}}polygon[data-kind="Busbar"]{{fill:#fecaca}}path.edges{{fill:none;stroke:#475569;stroke-width:0.35;vector-effect:non-scaling-stroke}}text.label{{font:5px sans-serif;fill:#0f172a;text-anchor:middle;dominant-baseline:central;pointer-events:none}}</style>"##,
    );

    for item in items {
        let info = item.key.as_ref().and_then(|k| meta.get(k));
        svg.push_str("  <g");
        if let Some(key) = &item.key {
            let _ = write!(svg, r#" data-key="{}""#, esc_attr(key));
        }
        if let Some(m) = info {
            if !m.designation.is_empty() {
                let _ = write!(svg, r#" data-designation="{}""#, esc_attr(&m.designation));
            }
            if let Some(pn) = &m.part_number {
                let _ = write!(svg, r#" data-part="{}""#, esc_attr(pn));
            }
        }
        svg.push_str(">\n    <polygon");
        if let Some(key) = &item.key {
            let _ = write!(svg, r#" data-key="{}""#, esc_attr(key));
        }
        let _ = write!(svg, r#" data-kind="{:?}" points=""#, item.kind);
        for (idx, [x, y]) in item.hull.iter().enumerate() {
            if idx > 0 {
                svg.push(' ');
            }
            let _ = write!(svg, "{x:.2},{y:.2}");
        }
        svg.push_str("\"/>\n");

        if !item.edges.is_empty() {
            svg.push_str("    <path class=\"edges\" d=\"");
            for [a, b] in item.edges.iter().take(400) {
                let _ = write!(svg, "M{:.1},{:.1}L{:.1},{:.1}", a[0], a[1], b[0], b[1]);
            }
            svg.push_str("\"/>\n");
        }

        if let Some(m) = info
            && !m.designation.is_empty()
            && item.width >= 12.0
        {
            let _ = writeln!(
                svg,
                r#"    <text class="label" x="{:.2}" y="{:.2}">{}</text>"#,
                item.center[0],
                item.center[1],
                esc_text(&m.designation),
            );
        }
        svg.push_str("  </g>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

/// Recorrido 2D de un cable para superponerlo en la vista de placa:
/// usa la geometría `connection3did` (`wire_3d_key`) si existe en `scene`;
/// si no, une `source_xyz` y `target_xyz` en línea recta.
pub fn project_wire_path(
    scene: Option<&Scene>,
    wire_3d_key: Option<&str>,
    source_xyz: Option<Vec3>,
    target_xyz: Option<Vec3>,
    plane: ViewPlane,
) -> Vec<[f64; 2]> {
    if let (Some(sc), Some(key)) = (scene, wire_3d_key)
        && let Some(part) = sc.parts.iter().find(|p| p.key().as_deref() == Some(key))
    {
        let mesh = sc.mesh_of(part);
        if mesh.has_positions && mesh.vertex_count() >= 2 {
            // Muestrear vértices a lo largo de la malla del hilo en orden.
            let step = (mesh.vertex_count() / 24).max(1);
            let mut pts: Vec<[f64; 2]> = (0..mesh.vertex_count())
                .step_by(step)
                .map(|i| plane.project_2d(transform_point(&part.transform, mesh.position(i))))
                .collect();
            if let Some(last) = (mesh.vertex_count() > 1).then(|| {
                plane.project_2d(transform_point(
                    &part.transform,
                    mesh.position(mesh.vertex_count() - 1),
                ))
            }) && pts.last() != Some(&last)
            {
                pts.push(last);
            }
            return pts;
        }
    }
    match (source_xyz, target_xyz) {
        (Some(a), Some(b)) => vec![plane.project_2d(a), plane.project_2d(b)],
        _ => Vec::new(),
    }
}

fn esc_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

fn esc_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

struct ProjectedPart {
    key: Option<String>,
    kind: PartKind,
    depth: f64,
    center: [f64; 2],
    width: f64,
    hull: Vec<[f64; 2]>,
    edges: Vec<[[f64; 2]; 2]>,
}

/// Envolvente convexa 2D (algoritmo de Andrew).
fn convex_hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use ecad_core::Epdz;

    #[test]
    fn projects_sample_scene_with_edges_and_labels() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/ejemplo.epdz");
        let epdz = Epdz::open(path).unwrap();
        let first = epdz.models().next().unwrap();
        let scene = Scene::parse(&first.data).unwrap();
        let mut meta = HashMap::new();
        if let Some(k) = scene.parts.iter().find_map(Part::key) {
            meta.insert(
                k,
                PartMeta {
                    designation: "+A1-K1".into(),
                    part_number: Some("ABC-123".into()),
                },
            );
        }
        let parts = scene.parts.iter().filter(|p| p.kind().is_physical());
        let svg = project_svg_with_meta(&scene, parts, ViewPlane::default(), &meta);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("<polygon "));
        assert!(svg.contains("class=\"edges\""));
        assert!(svg.contains("data-designation=\"+A1-K1\""));
        assert!(svg.ends_with("</svg>\n"));
    }

    #[test]
    fn wire_path_uses_e3d_or_straight_line() {
        let fallback = project_wire_path(
            None,
            None,
            Some([0.0, 0.0, 10.0]),
            Some([100.0, 0.0, 50.0]),
            ViewPlane::default(),
        );
        assert_eq!(fallback, vec![[0.0, -10.0], [100.0, -50.0]]);
    }
}
