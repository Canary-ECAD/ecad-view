//! Proyección frontal 2D de placas y armarios: de la escena E3D a un SVG
//! acotado en milímetros.
//!
//! Implementación mínima del sprint 2 (siluetas de las piezas vistas de
//! frente). En el sprint 5 se completará con cantos, orden de profundidad fino,
//! textos de designación, recorridos de cable e interacción.

use std::fmt::Write;

use ecad_core::e3d::{Part, PartKind, Scene, Vec3, dot, transform_point};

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

/// Proyecta las piezas dadas de `scene` a un SVG en milímetros usando `plane`.
///
/// Cada pieza se dibuja como la envolvente convexa 2D de sus vértices
/// proyectados, ordenada de atrás hacia delante por profundidad media.
pub fn project_svg<'a>(
    scene: &Scene,
    parts: impl IntoIterator<Item = &'a Part>,
    plane: ViewPlane,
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
        let mut depth_sum = 0.0f64;
        for i in 0..mesh.vertex_count() {
            let p = transform_point(&part.transform, mesh.position(i));
            let x = f64::from(dot(p, plane.right));
            let y = -f64::from(dot(p, plane.up));
            let z = f64::from(dot(p, plane.depth));
            g_min_x = g_min_x.min(x);
            g_min_y = g_min_y.min(y);
            g_max_x = g_max_x.max(x);
            g_max_y = g_max_y.max(y);
            depth_sum += z;
            pts.push([x, y]);
        }
        let hull = convex_hull(pts);
        if hull.len() < 3 {
            continue;
        }
        items.push(ProjectedPart {
            key: part.key(),
            kind: part.kind(),
            depth: depth_sum / mesh.vertex_count() as f64,
            hull,
        });
    }

    if items.is_empty() {
        return r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 0"></svg>"#.into();
    }

    // Ordenar de menor profundidad (fondo) a mayor profundidad (frente).
    items.sort_by(|a, b| a.depth.total_cmp(&b.depth));

    let margin = 10.0;
    let vx = g_min_x - margin;
    let vy = g_min_y - margin;
    let vw = (g_max_x - g_min_x + 2.0 * margin).max(1.0);
    let vh = (g_max_y - g_min_y + 2.0 * margin).max(1.0);

    let mut svg = String::with_capacity(items.len() * 128 + 256);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx:.2} {vy:.2} {vw:.2} {vh:.2}" width="{vw:.2}mm" height="{vh:.2}mm">"#,
    );
    let _ = writeln!(
        svg,
        r##"  <style>polygon{{stroke:#1e293b;stroke-width:0.6;vector-effect:non-scaling-stroke;fill:#e2e8f0;fill-opacity:0.85}}polygon[data-kind="MountingSurface"]{{fill:#cbd5e1;fill-opacity:0.5}}polygon[data-kind="WireDuct"]{{fill:#bfdbfe}}polygon[data-kind="MountingRail"]{{fill:#fde68a}}polygon[data-kind="Busbar"]{{fill:#fecaca}}</style>"##,
    );
    for item in items {
        svg.push_str("  <polygon");
        if let Some(key) = &item.key {
            let _ = write!(svg, r#" data-key="{key}""#);
        }
        let _ = write!(svg, r#" data-kind="{:?}" points=""#, item.kind);
        for (idx, [x, y]) in item.hull.iter().enumerate() {
            if idx > 0 {
                svg.push(' ');
            }
            let _ = write!(svg, "{x:.2},{y:.2}");
        }
        svg.push_str("\"/>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

struct ProjectedPart {
    key: Option<String>,
    kind: PartKind,
    depth: f64,
    hull: Vec<[f64; 2]>,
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
    fn projects_sample_scene_to_svg() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/ejemplo.epdz");
        let epdz = Epdz::open(path).unwrap();
        let first = epdz.models().next().unwrap();
        let scene = Scene::parse(&first.data).unwrap();
        let parts = scene.parts.iter().filter(|p| p.kind().is_physical());
        let svg = project_svg(&scene, parts, ViewPlane::default());
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("<polygon "));
        assert!(svg.contains("mm\""));
        assert!(svg.ends_with("</svg>\n"));
    }
}
