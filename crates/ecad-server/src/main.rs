//! `ecad-server`: binario único con Axum, SQLite, API JSON y Leptos SSR + WASM.
//!
//! Subcomandos:
//!   ecad-server [--config ecad.toml]
//!   ecad-server create-admin [--config ecad.toml] --user <nombre> --password <clave> [--role supervisor|oficina|taller]
//!   ecad-server backup [--config ecad.toml] <destino.db>

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use axum::Router;
use axum::extract::{Extension, Path as UrlPath};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ecad_core::{Epdz, svg};
use ecad_server::api::{self, ApiState};
use ecad_server::auth::{hash_password, parse_role};
use ecad_server::config::Config;
use ecad_server::db::{Db, Role};
use ecad_ui::store::{Project, ProjectStore, StoredPage};
use ecad_ui::{App, shell};
use leptos::prelude::*;
use leptos_axum::{LeptosRoutes, generate_route_list};
use tower_http::compression::CompressionLayer;
use tracing_subscriber::EnvFilter;

/// Prefijo con el que se sirven las imágenes que enlazan las páginas del visor rápido.
const ASSETS: &str = "/datos/recursos/";

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = run_cli(&args).await;
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ecad-server: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run_cli(args: &[String]) -> Result<(), String> {
    let (config_path, rest) = extract_config_flag(args)?;
    let config = Config::load(&config_path).map_err(|e| e.to_string())?;
    let rest_str: Vec<&str> = rest.iter().map(String::as_str).collect();

    match rest_str.as_slice() {
        [] | ["serve"] => serve(config).await,
        ["create-admin", tail @ ..] => create_admin(&config, tail),
        ["backup", dest] => backup(&config, Path::new(dest)),
        _ => Err(
            "uso: ecad-server [--config ecad.toml] [serve | create-admin --user U --password P [--role R] | backup DEST]"
                .into(),
        ),
    }
}

fn extract_config_flag(args: &[String]) -> Result<(PathBuf, Vec<String>), String> {
    let mut config = PathBuf::from("ecad.toml");
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--config" {
            let v = it.next().ok_or("falta la ruta tras --config")?;
            config = PathBuf::from(v);
        } else {
            rest.push(a.clone());
        }
    }
    Ok((config, rest))
}

fn create_admin(config: &Config, args: &[&str]) -> Result<(), String> {
    let (mut user, mut pass, mut role) = (None, None, Role::Supervisor);
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        match a {
            "--user" => user = it.next().copied(),
            "--password" => pass = it.next().copied(),
            "--role" => {
                let r = it.next().copied().ok_or("falta el valor de --role")?;
                role = parse_role(r).ok_or("rol inválido (oficina | taller | supervisor)")?;
            }
            _ => return Err(format!("opción desconocida: {a}")),
        }
    }
    let user = user.ok_or("falta --user")?;
    let pass = pass.ok_or("falta --password")?;
    let db = Db::open(&config.db_path()).map_err(|e| e.to_string())?;
    let hash = hash_password(pass).map_err(|e| e.to_string())?;
    let created = db
        .create_user(user, role, &hash)
        .map_err(|e| e.to_string())?;
    println!(
        "Usuario creado: {} ({})",
        created.nombre,
        created.rol.as_str()
    );
    Ok(())
}

fn backup(config: &Config, dest: &Path) -> Result<(), String> {
    let db = Db::open(&config.db_path()).map_err(|e| e.to_string())?;
    db.backup_to(dest).map_err(|e| e.to_string())?;
    println!("Copia guardada en {}", dest.display());
    Ok(())
}

async fn serve(config: Config) -> Result<(), String> {
    let db = Db::open(&config.db_path()).map_err(|e| e.to_string())?;

    let epdz = std::env::var_os("ECAD_EPDZ")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("samples/ejemplo.epdz"));
    let store = if epdz.exists() {
        let p = epdz.clone();
        tokio::task::spawn_blocking(move || load(&p))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
    } else {
        ProjectStore(std::sync::Arc::new(Project {
            name: "Sin proyecto".into(),
            pages: Vec::new(),
            assets: Default::default(),
        }))
    };

    let conf = get_configuration(None).map_err(|e| e.to_string())?;
    let options = conf.leptos_options;
    let addr = config.bind;
    let routes = generate_route_list(App);

    let app = Router::new()
        .route("/sw.js", get(service_worker))
        .route("/datos/paginas/{n}", get(page_svg))
        .route("/datos/recursos/{name}", get(asset))
        .leptos_routes_with_context(
            &options,
            routes,
            {
                let store = store.clone();
                move || provide_context(store.clone())
            },
            {
                let options = options.clone();
                move || shell(options.clone())
            },
        )
        .fallback(leptos_axum::file_and_error_handler_with_context(
            {
                let store = store.clone();
                move || provide_context(store.clone())
            },
            shell,
        ))
        .with_state(options)
        .nest("/api", api::router(ApiState::new(db, config.clone())))
        .layer(Extension(store))
        .layer(CompressionLayer::new());

    if let Some(tls) = &config.tls {
        let tls_cfg = axum_server::tls_rustls::RustlsConfig::from_pem_file(&tls.cert, &tls.key)
            .await
            .map_err(|e| format!("TLS: {e}"))?;
        tracing::info!("escuchando en https://{addr}");
        axum_server::bind_rustls(addr, tls_cfg)
            .serve(app.into_make_service())
            .await
            .map_err(|e| e.to_string())?;
    } else {
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| e.to_string())?;
        tracing::info!("escuchando en http://{addr}");
        axum::serve(listener, app.into_make_service())
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Abre el `.epdz` y prepara las páginas saneadas, en el orden del proyecto.
fn load(path: &Path) -> Result<ProjectStore, ecad_core::Error> {
    let t = Instant::now();
    let epdz = Epdz::open(path)?;
    let project = epdz.project();
    let mut pages = Vec::new();
    for page in &project.pages {
        let Some(data) = page.file.as_deref().and_then(|f| epdz.get(f)) else {
            tracing::warn!("{}: sin SVG en el archivo", page.name);
            continue;
        };
        let text = String::from_utf8_lossy(data);
        let title = match (page.designation.full.as_str(), &page.description) {
            ("", None) => svg::title(&text).unwrap_or_else(|| page.name.clone()),
            ("", Some(d)) => d.clone(),
            (designation, None) => designation.to_owned(),
            (designation, Some(d)) => format!("{designation} {d}"),
        };
        pages.push(StoredPage {
            title,
            svg: svg::sanitize_with(&text, Some(ASSETS))?,
        });
    }
    let assets = epdz
        .images()
        .filter(|e| e.name.contains("/pagesvg/") && content_type(&e.name).is_some())
        .filter_map(|e| Some((e.name.rsplit('/').next()?.to_owned(), e.data.clone())))
        .collect();

    let name = project.header.name.clone().unwrap_or_else(|| {
        path.file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    });
    tracing::info!(
        "{name}: {} páginas, {} conexiones en {:?}",
        pages.len(),
        project.connections.len(),
        t.elapsed()
    );
    Ok(ProjectStore(std::sync::Arc::new(Project {
        name,
        pages,
        assets,
    })))
}

async fn service_worker() -> Response {
    const SW: &str = r#"const CACHE = 'ecad-v2-offline-1';
self.addEventListener('install', (e) => { self.skipWaiting(); });
self.addEventListener('activate', (e) => { e.waitUntil(self.clients.claim()); });
self.addEventListener('fetch', (e) => {
  if (e.request.method !== 'GET') return;
  const url = new URL(e.request.url);
  if (url.pathname.startsWith('/pkg/') || url.pathname.endsWith('/bundle') || url.pathname.includes('/pages/')) {
    e.respondWith(
      fetch(e.request).then((r) => {
        const copy = r.clone();
        caches.open(CACHE).then((c) => c.put(e.request, copy));
        return r;
      }).catch(() => caches.match(e.request))
    );
  }
});
"#;
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        SW,
    )
        .into_response()
}

async fn page_svg(
    Extension(store): Extension<ProjectStore>,
    UrlPath(n): UrlPath<usize>,
) -> Response {
    match store.page(n) {
        Some(page) => (
            [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
            page.svg.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn asset(
    Extension(store): Extension<ProjectStore>,
    UrlPath(name): UrlPath<String>,
) -> Response {
    match (store.0.assets.get(&name), content_type(&name)) {
        (Some(data), Some(ct)) => ([(header::CONTENT_TYPE, ct)], data.clone()).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn content_type(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}
