//! API JSON y subida de ficheros `.epdz`.

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, Multipart, Path as UrlPath, State};
use axum::http::header::{CONTENT_TYPE, SET_COOKIE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};

use crate::auth::{
    AuthUser, OfficeUser, SESSION_TTL_SECS, check_csrf, clear_session_cookie, hash_password,
    random_token, session_cookie_header, verify_password,
};
use crate::config::Config;
use crate::db::{Db, RevisionState, Role};
use crate::worker;

#[derive(Clone)]
pub struct ApiState {
    pub db: Db,
    pub config: Config,
}

pub fn router(state: ApiState) -> Router {
    let max_bytes = state.config.max_upload_bytes();
    Router::new()
        .route("/health", get(health))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/users", post(create_user))
        .route("/projects", get(list_projects).post(create_project))
        .route(
            "/projects/{id}/revisions",
            get(list_revisions).post(upload_revision),
        )
        .route("/jobs/{id}", get(get_job))
        .route("/revisions/{id}/publish", post(publish_revision))
        .route("/revisions/{id}/obsolete", post(obsolete_revision))
        .route("/revisions/{id}/project", get(revision_project))
        .route("/revisions/{id}/pages/{n}", get(revision_page))
        .route("/revisions/{id}/assets/{name}", get(revision_asset))
        .route("/revisions/{id}/plates/{space}", get(revision_plate))
        .route("/orders", get(list_orders).post(create_order))
        .route("/orders/{id}", get(get_order))
        .route("/events", get(list_events))
        .layer(DefaultBodyLimit::max(max_bytes))
        .layer(Extension(state.db.clone()))
        .with_state(state)
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

fn json_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, axum::Json(ErrorBody { error: msg.into() })).into_response()
}

async fn health() -> impl IntoResponse {
    axum::Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct LoginReq {
    nombre: String,
    clave: String,
}

async fn login(State(state): State<ApiState>, axum::Json(req): axum::Json<LoginReq>) -> Response {
    let Ok(Some(auth)) = state.db.find_user_by_name(&req.nombre) else {
        return json_err(StatusCode::UNAUTHORIZED, "usuario o clave incorrectos");
    };
    if !auth.user.activo || !verify_password(&req.clave, &auth.hash_clave) {
        return json_err(StatusCode::UNAUTHORIZED, "usuario o clave incorrectos");
    }
    let token = random_token();
    let csrf_token = random_token();
    if let Err(e) = state
        .db
        .create_session(&token, auth.user.id, &csrf_token, SESSION_TTL_SECS)
    {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    let cookie = session_cookie_header(&token, SESSION_TTL_SECS, state.config.tls.is_some());
    (
        [(SET_COOKIE, cookie)],
        axum::Json(serde_json::json!({
            "user": auth.user,
            "csrf_token": csrf_token,
        })),
    )
        .into_response()
}

async fn logout(State(state): State<ApiState>, headers: HeaderMap, auth: AuthUser) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    let _ = state.db.delete_session(&auth.session_token);
    (
        clear_session_cookie(),
        axum::Json(serde_json::json!({ "ok": true })),
    )
        .into_response()
}

async fn me(auth: AuthUser) -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "user": auth.user,
        "csrf_token": auth.csrf_token,
    }))
}

#[derive(Deserialize)]
struct CreateUserReq {
    nombre: String,
    clave: String,
    rol: Role,
}

async fn create_user(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    axum::Json(req): axum::Json<CreateUserReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    if auth.user.rol != Role::Supervisor {
        return json_err(
            StatusCode::FORBIDDEN,
            "solo supervisor puede crear usuarios",
        );
    }
    let Ok(hash) = hash_password(&req.clave) else {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "error al cifrar clave");
    };
    match state.db.create_user(&req.nombre, req.rol, &hash) {
        Ok(u) => (StatusCode::CREATED, axum::Json(u)).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn list_projects(State(state): State<ApiState>, _auth: AuthUser) -> Response {
    match state.db.list_projects() {
        Ok(rows) => axum::Json(rows).into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateProjectReq {
    numero: String,
    nombre: String,
    #[serde(default)]
    cliente: String,
}

async fn create_project(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    axum::Json(req): axum::Json<CreateProjectReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    if req.nombre.trim().is_empty() {
        return json_err(StatusCode::BAD_REQUEST, "el nombre es obligatorio");
    }
    match state
        .db
        .create_project(&req.numero, &req.nombre, &req.cliente, auth.user.id)
    {
        Ok(p) => (StatusCode::CREATED, axum::Json(p)).into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_revisions(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(project_id): UrlPath<i64>,
) -> Response {
    match state.db.list_revisions(project_id) {
        Ok(mut rows) => {
            if !auth.user.rol.can_manage_projects() {
                rows.retain(|r| r.estado == RevisionState::Publicada);
            }
            axum::Json(rows).into_response()
        }
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn upload_revision(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    UrlPath(project_id): UrlPath<i64>,
    mut multipart: Multipart,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    match state.db.get_project(project_id) {
        Ok(Some(_)) => {}
        Ok(None) => return json_err(StatusCode::NOT_FOUND, "proyecto no encontrado"),
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }

    let mut notas = String::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name() {
            Some("notas") => {
                if let Ok(t) = field.text().await {
                    notas = t;
                }
            }
            Some("file") | Some("epdz") => match field.bytes().await {
                Ok(b) => file_bytes = Some(b.to_vec()),
                Err(e) => return json_err(StatusCode::BAD_REQUEST, format!("lectura: {e}")),
            },
            _ => {}
        }
    }
    let Some(bytes) = file_bytes else {
        return json_err(StatusCode::BAD_REQUEST, "falta el campo `file` (.epdz)");
    };

    let rev_dir = state.config.revisions_dir();
    if let Err(e) = std::fs::create_dir_all(&rev_dir) {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    let rel = format!("p{project_id}_{}.epdz", random_token());
    let dest = rev_dir.join(&rel);
    if let Err(e) = tokio::fs::write(&dest, &bytes).await {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }

    let job = match state.db.create_upload_job(project_id) {
        Ok(j) => j,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    let db = state.db.clone();
    let config = state.config.clone();
    let job_id = job.id;
    let user_id = auth.user.id;
    tokio::spawn(async move {
        worker::process_upload(
            db,
            config,
            worker::UploadJobInput {
                job_id,
                proyecto_id: project_id,
                usuario_id: user_id,
                epdz_rel: rel,
                epdz_path: dest,
                notas,
            },
        )
        .await;
    });

    (StatusCode::ACCEPTED, axum::Json(job)).into_response()
}

async fn get_job(
    State(state): State<ApiState>,
    _auth: AuthUser,
    UrlPath(job_id): UrlPath<i64>,
) -> Response {
    match state.db.get_upload_job(job_id) {
        Ok(Some(job)) => axum::Json(job).into_response(),
        Ok(None) => json_err(StatusCode::NOT_FOUND, "trabajo no encontrado"),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn publish_revision(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    UrlPath(rev_id): UrlPath<i64>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    match state
        .db
        .set_revision_state(rev_id, RevisionState::Publicada, auth.user.id)
    {
        Ok(r) => axum::Json(r).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn obsolete_revision(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    UrlPath(rev_id): UrlPath<i64>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    match state
        .db
        .set_revision_state(rev_id, RevisionState::Obsoleta, auth.user.id)
    {
        Ok(r) => axum::Json(r).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn revision_project(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(rev_id): UrlPath<i64>,
) -> Response {
    let Ok(Some(rev)) = state.db.get_revision(rev_id) else {
        return json_err(StatusCode::NOT_FOUND, "revisión no encontrada");
    };
    if !auth.user.rol.can_manage_projects() && rev.estado != RevisionState::Publicada {
        return json_err(StatusCode::FORBIDDEN, "revisión no publicada");
    }
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{rev_id}"))
        .join("project.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "caché no disponible"),
    }
}

async fn revision_page(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath((rev_id, n)): UrlPath<(i64, usize)>,
) -> Response {
    let Ok(Some(rev)) = state.db.get_revision(rev_id) else {
        return json_err(StatusCode::NOT_FOUND, "revisión no encontrada");
    };
    if !auth.user.rol.can_manage_projects() && rev.estado != RevisionState::Publicada {
        return json_err(StatusCode::FORBIDDEN, "revisión no publicada");
    }
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{rev_id}"))
        .join("pages")
        .join(format!("{n}.svg"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "image/svg+xml; charset=utf-8")], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "página no encontrada"),
    }
}

async fn revision_asset(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath((rev_id, name)): UrlPath<(i64, String)>,
) -> Response {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return json_err(StatusCode::BAD_REQUEST, "nombre no válido");
    }
    let Ok(Some(rev)) = state.db.get_revision(rev_id) else {
        return json_err(StatusCode::NOT_FOUND, "revisión no encontrada");
    };
    if !auth.user.rol.can_manage_projects() && rev.estado != RevisionState::Publicada {
        return json_err(StatusCode::FORBIDDEN, "revisión no publicada");
    }
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{rev_id}"))
        .join("assets")
        .join(&name);
    let ct = content_type(&name).unwrap_or("application/octet-stream");
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, ct)], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "recurso no encontrado"),
    }
}

async fn revision_plate(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath((rev_id, space)): UrlPath<(i64, String)>,
) -> Response {
    let Ok(Some(rev)) = state.db.get_revision(rev_id) else {
        return json_err(StatusCode::NOT_FOUND, "revisión no encontrada");
    };
    if !auth.user.rol.can_manage_projects() && rev.estado != RevisionState::Publicada {
        return json_err(StatusCode::FORBIDDEN, "revisión no publicada");
    }
    let safe = worker::sanitize_slug(&space);
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{rev_id}"))
        .join("plates")
        .join(format!("{safe}.svg"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "image/svg+xml; charset=utf-8")], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "placa no encontrada"),
    }
}

async fn list_orders(State(state): State<ApiState>, auth: AuthUser) -> Response {
    match state.db.list_orders(auth.user.rol.can_manage_projects()) {
        Ok(rows) => axum::Json(rows).into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateOrderReq {
    revision_id: i64,
    espacio_instalacion: String,
}

async fn create_order(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    axum::Json(req): axum::Json<CreateOrderReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    match state
        .db
        .create_order(req.revision_id, &req.espacio_instalacion, auth.user.id)
    {
        Ok(o) => (StatusCode::CREATED, axum::Json(o)).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn get_order(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let Ok(Some(order)) = state.db.get_order(id) else {
        return json_err(StatusCode::NOT_FOUND, "orden no encontrada");
    };
    if !auth.user.rol.can_manage_projects() {
        let Ok(Some(rev)) = state.db.get_revision(order.revision_id) else {
            return json_err(StatusCode::NOT_FOUND, "revisión no encontrada");
        };
        if rev.estado != RevisionState::Publicada {
            return json_err(StatusCode::FORBIDDEN, "revisión no publicada");
        }
    }
    axum::Json(order).into_response()
}

async fn list_events(State(state): State<ApiState>, OfficeUser(_auth): OfficeUser) -> Response {
    match state.db.list_events(200) {
        Ok(rows) => axum::Json(rows).into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn content_type(name: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(name)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}
