//! API JSON y subida de ficheros `.epdz`.

use std::collections::HashMap;
use std::convert::Infallible;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, Multipart, Path as UrlPath, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, SET_COOKIE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::auth::{
    AuthUser, OfficeUser, SESSION_TTL_SECS, check_csrf, clear_session_cookie, hash_password,
    random_token, session_cookie_header, verify_password,
};
use crate::config::Config;
use crate::db::{Db, OrderRow, RevisionRow, RevisionState, Role, WireEnd, WireState};
use crate::worker;

#[derive(Debug, Clone, Serialize)]
pub struct LiveWireEvent {
    pub orden_id: i64,
    pub conexion_clave: String,
    pub extremo: WireEnd,
    pub estado: WireState,
    pub usuario_id: i64,
}

#[derive(Clone)]
pub struct ApiState {
    pub db: Db,
    pub config: Config,
    pub live: broadcast::Sender<LiveWireEvent>,
}

impl ApiState {
    pub fn new(db: Db, config: Config) -> Self {
        let (live, _) = broadcast::channel(256);
        Self { db, config, live }
    }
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
        .route("/revisions/{old_id}/diff/{new_id}", get(diff_revisions_ep))
        .route("/revisions/{id}/project", get(revision_project))
        .route("/revisions/{id}/devices", get(revision_devices))
        .route("/revisions/{id}/pages/{n}", get(revision_page))
        .route("/revisions/{id}/assets/{name}", get(revision_asset))
        .route("/revisions/{id}/plates/{space}", get(revision_plate))
        .route("/orders", get(list_orders).post(create_order))
        .route("/orders/{id}", get(get_order))
        .route("/orders/{id}/apply-revision", post(apply_revision_to_order))
        .route("/orders/{id}/plate", get(order_plate))
        .route("/orders/{id}/wire-paths", get(order_wire_paths))
        .route("/orders/{id}/bom", get(order_bom))
        .route("/orders/{id}/mounting", get(order_mounting))
        .route("/orders/{id}/cuts", get(order_cuts))
        .route("/orders/{id}/parts/state", post(set_order_part_state))
        .route("/orders/{id}/parts/labels.csv", get(order_part_labels_csv))
        .route("/orders/{id}/drilling/{plate}", get(order_drilling))
        .route("/orders/{id}/stl", get(order_stl))
        .route("/orders/{id}/wires", get(order_wires))
        .route("/orders/{id}/wires/state", post(set_order_wire_state))
        .route("/orders/{id}/wires/labels.csv", get(order_labels_csv))
        .route("/orders/{id}/events/stream", get(order_events_stream))
        .route("/prefs/{key}", get(get_pref).put(put_pref))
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

/// Carga y verifica el acceso a una orden y su `project.json` en caché.
async fn load_order_project(
    state: &ApiState,
    auth: &AuthUser,
    order_id: i64,
) -> Result<(OrderRow, serde_json::Value), (StatusCode, String)> {
    let Ok(Some(order)) = state.db.get_order(order_id) else {
        return Err((StatusCode::NOT_FOUND, "orden no encontrada".into()));
    };
    if !auth.user.rol.can_manage_projects() {
        let Ok(Some(rev)) = state.db.get_revision(order.revision_id) else {
            return Err((StatusCode::NOT_FOUND, "revisión no encontrada".into()));
        };
        if rev.estado != RevisionState::Publicada {
            return Err((StatusCode::FORBIDDEN, "revisión no publicada".into()));
        }
    }
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("project.json");
    let bytes = tokio::fs::read(&path).await.map_err(|_| {
        (
            StatusCode::NOT_FOUND,
            "caché de proyecto no disponible".into(),
        )
    })?;
    let project: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok((order, project))
}

/// Clave estable de conexión para estado por extremo (origen -> destino).
pub fn connection_key(c: &serde_json::Value) -> String {
    let src = c["source"]["designation"]["full"].as_str().unwrap_or("");
    let dst = c["target"]["designation"]["full"].as_str().unwrap_or("");
    format!("{src}->{dst}")
}

#[derive(Serialize)]
struct OrderWire {
    n: usize,
    clave: String,
    connection: serde_json::Value,
    origen_estado: WireState,
    destino_estado: WireState,
}

async fn order_wires(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, project) = match load_order_project(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let states = match state.db.list_wire_states(order.id) {
        Ok(s) => s,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let mut map: HashMap<(String, bool), WireState> = HashMap::new();
    for s in states {
        map.insert((s.conexion_clave, s.extremo == WireEnd::Destino), s.estado);
    }
    let conns = project["connections"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let wires: Vec<OrderWire> = conns
        .into_iter()
        .enumerate()
        .map(|(idx, c)| {
            let clave = connection_key(&c);
            let origen_estado = map
                .get(&(clave.clone(), false))
                .copied()
                .unwrap_or(WireState::Pendiente);
            let destino_estado = map
                .get(&(clave.clone(), true))
                .copied()
                .unwrap_or(WireState::Pendiente);
            OrderWire {
                n: idx + 1,
                clave,
                connection: c,
                origen_estado,
                destino_estado,
            }
        })
        .collect();
    axum::Json(serde_json::json!({
        "order": order,
        "wires": wires,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SetWireStateReq {
    conexion_clave: String,
    extremo: WireEnd,
    estado: WireState,
}

async fn set_order_wire_state(
    State(state): State<ApiState>,
    headers: HeaderMap,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
    axum::Json(req): axum::Json<SetWireStateReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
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
    match state.db.set_wire_end_state(
        id,
        &req.conexion_clave,
        req.extremo,
        req.estado,
        auth.user.id,
    ) {
        Ok((row, prev)) => {
            let _ = state.live.send(LiveWireEvent {
                orden_id: id,
                conexion_clave: row.conexion_clave.clone(),
                extremo: row.extremo,
                estado: row.estado,
                usuario_id: auth.user.id,
            });
            axum::Json(serde_json::json!({
                "row": row,
                "anterior": prev,
            }))
            .into_response()
        }
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn order_events_stream(
    State(state): State<ApiState>,
    _auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.live.subscribe();
    let stream = futures_util::stream::unfold((rx, id), |(mut rx, order_id)| async move {
        loop {
            match rx.recv().await {
                Ok(ev) if ev.orden_id == order_id => {
                    let data = serde_json::to_string(&ev).unwrap_or_default();
                    return Some((
                        Ok(Event::default().event("wire").data(data)),
                        (rx, order_id),
                    ));
                }
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn order_labels_csv(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, project) = match load_order_project(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let mut csv = String::from("n;origen;destino;seccion;color;longitud;tipo;potencial\n");
    if let Some(conns) = project["connections"].as_array() {
        for (idx, c) in conns.iter().enumerate() {
            use std::fmt::Write;
            let _ = writeln!(
                csv,
                "{};{};{};{};{};{};{};{}",
                idx + 1,
                csv_cell(c["source"]["designation"]["full"].as_str().unwrap_or("")),
                csv_cell(c["target"]["designation"]["full"].as_str().unwrap_or("")),
                csv_cell(c["cross_section"].as_str().unwrap_or("")),
                csv_cell(c["color"].as_str().unwrap_or("")),
                csv_cell(c["length"].as_str().unwrap_or("")),
                csv_cell(c["conductor_type"].as_str().unwrap_or("")),
                csv_cell(c["potential"].as_str().unwrap_or("")),
            );
        }
    }
    let disp = format!("attachment; filename=\"etiquetas-orden-{}.csv\"", order.id);
    (
        [
            (CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (CONTENT_DISPOSITION, disp),
        ],
        csv,
    )
        .into_response()
}

fn csv_cell(s: &str) -> String {
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

async fn revision_devices(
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
        .join("devices.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(_) => json_err(
            StatusCode::NOT_FOUND,
            "índice de dispositivos no disponible",
        ),
    }
}

async fn order_plate(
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
    let safe = worker::sanitize_slug(&order.espacio_instalacion);
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("plates")
        .join(format!("{safe}.svg"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "image/svg+xml; charset=utf-8")], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "placa no encontrada"),
    }
}

async fn order_wire_paths(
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
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("wire_paths.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(_) => ([(CONTENT_TYPE, "application/json")], b"{}".to_vec()).into_response(),
    }
}

async fn authorize_order(
    state: &ApiState,
    auth: &AuthUser,
    order_id: i64,
) -> Result<(OrderRow, RevisionRow), (StatusCode, String)> {
    let Ok(Some(order)) = state.db.get_order(order_id) else {
        return Err((StatusCode::NOT_FOUND, "orden no encontrada".into()));
    };
    let Ok(Some(rev)) = state.db.get_revision(order.revision_id) else {
        return Err((StatusCode::NOT_FOUND, "revisión no encontrada".into()));
    };
    if !auth.user.rol.can_manage_projects() && rev.estado != RevisionState::Publicada {
        return Err((StatusCode::FORBIDDEN, "revisión no publicada".into()));
    }
    Ok((order, rev))
}

async fn order_bom(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("bom.json");
    let bytes = tokio::fs::read(&path)
        .await
        .unwrap_or_else(|_| b"[]".to_vec());
    let mut items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    let states = state.db.list_part_states(order.id).unwrap_or_default();
    let state_map: HashMap<String, WireState> = states
        .into_iter()
        .map(|s| (s.pieza_clave, s.estado))
        .collect();
    for item in &mut items {
        if let Some(pn) = item["part_number"].as_str() {
            let st = state_map.get(pn).copied().unwrap_or(WireState::Pendiente);
            item["estado"] = serde_json::json!(st);
        }
    }
    axum::Json(items).into_response()
}

async fn order_mounting(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("mounting.json");
    let bytes = tokio::fs::read(&path)
        .await
        .unwrap_or_else(|_| b"[]".to_vec());
    let mut items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    let states = state.db.list_part_states(order.id).unwrap_or_default();
    let state_map: HashMap<String, WireState> = states
        .into_iter()
        .map(|s| (s.pieza_clave, s.estado))
        .collect();
    for item in &mut items {
        if let Some(des) = item["designation"].as_str() {
            let st = state_map.get(des).copied().unwrap_or(WireState::Pendiente);
            item["estado"] = serde_json::json!(st);
        }
    }
    axum::Json(items).into_response()
}

async fn order_cuts(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("cuts.json");
    let bytes = tokio::fs::read(&path)
        .await
        .unwrap_or_else(|_| b"[]".to_vec());
    ([(CONTENT_TYPE, "application/json")], bytes).into_response()
}

#[derive(Deserialize)]
struct SetPartStateReq {
    pieza_clave: Option<String>,
    gtin: Option<String>,
    estado: WireState,
}

async fn set_order_part_state(
    State(state): State<ApiState>,
    headers: HeaderMap,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
    axum::Json(req): axum::Json<SetPartStateReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let mut key = req.pieza_clave.unwrap_or_default();
    if key.is_empty()
        && let Some(gtin) = req.gtin.as_deref()
    {
        let bom_path = state
            .config
            .cache_dir()
            .join(format!("rev_{}", order.revision_id))
            .join("bom.json");
        if let Ok(bytes) = tokio::fs::read(&bom_path).await
            && let Ok(items) = serde_json::from_slice::<Vec<serde_json::Value>>(&bytes)
            && let Some(found) = items.iter().find(|i| i["gtin"].as_str() == Some(gtin))
            && let Some(pn) = found["part_number"].as_str()
        {
            key = pn.to_owned();
        }
    }
    if key.is_empty() {
        return json_err(StatusCode::NOT_FOUND, "pieza o GTIN no encontrado");
    }
    match state.db.set_part_state(id, &key, req.estado, auth.user.id) {
        Ok(row) => axum::Json(row).into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn order_drilling(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath((id, plate)): UrlPath<(i64, String)>,
) -> Response {
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let safe = worker::sanitize_slug(&plate);
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("drilling")
        .join(format!("{safe}.svg"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(CONTENT_TYPE, "image/svg+xml; charset=utf-8")], bytes).into_response(),
        Err(_) => json_err(StatusCode::NOT_FOUND, "plano de mecanizado no encontrado"),
    }
}

async fn order_stl(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, rev) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let epdz_path = state.config.revisions_dir().join(&rev.fichero_epdz);
    let space_target = order.espacio_instalacion.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let epdz = ecad_core::Epdz::open(&epdz_path).map_err(|e| e.to_string())?;
        let project = epdz.project();
        let space = project
            .installation_spaces
            .iter()
            .find(|s| {
                s.code.as_deref() == Some(space_target.as_str())
                    || s.name == space_target
                    || worker::sanitize_slug(s.code.as_deref().unwrap_or(&s.name))
                        == worker::sanitize_slug(&space_target)
            })
            .ok_or_else(|| "espacio de instalación no encontrado".to_owned())?;
        let file = space
            .file
            .as_deref()
            .ok_or_else(|| "espacio sin modelo E3D".to_owned())?;
        let scene = epdz.scene(file).map_err(|e| e.to_string())?;
        let parts = scene.parts.iter().filter(|p| p.kind().is_physical());
        let (stl, _) = ecad_core::stl::to_stl(&scene, parts);
        Ok(stl)
    })
    .await;

    match res {
        Ok(Ok(stl)) => {
            let disp = format!(
                "attachment; filename=\"{}.stl\"",
                worker::sanitize_slug(&order.espacio_instalacion)
            );
            (
                [
                    (CONTENT_TYPE, "model/stl".to_owned()),
                    (CONTENT_DISPOSITION, disp),
                ],
                stl,
            )
                .into_response()
        }
        Ok(Err(e)) => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn order_part_labels_csv(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> Response {
    let (order, _) = match authorize_order(&state, &auth, id).await {
        Ok(v) => v,
        Err((s, m)) => return json_err(s, m),
    };
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{}", order.revision_id))
        .join("devices.json");
    let bytes = tokio::fs::read(&path)
        .await
        .unwrap_or_else(|_| b"[]".to_vec());
    let devs: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    let mut csv = String::from("designacion;articulo\n");
    for d in devs {
        use std::fmt::Write;
        let _ = writeln!(
            csv,
            "{};{}",
            csv_cell(d["designation"].as_str().unwrap_or("")),
            csv_cell(d["part_number"].as_str().unwrap_or("")),
        );
    }
    let disp = format!("attachment; filename=\"etiquetas-piezas-{}.csv\"", order.id);
    (
        [
            (CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (CONTENT_DISPOSITION, disp),
        ],
        csv,
    )
        .into_response()
}

async fn load_rev_json(state: &ApiState, rev_id: i64, file: &str) -> Option<serde_json::Value> {
    let path = state
        .config
        .cache_dir()
        .join(format!("rev_{rev_id}"))
        .join(file);
    let bytes = tokio::fs::read(&path).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn diff_revisions_ep(
    State(state): State<ApiState>,
    _auth: AuthUser,
    UrlPath((old_id, new_id)): UrlPath<(i64, i64)>,
) -> Response {
    let Some(old_p) = load_rev_json(&state, old_id, "project.json").await else {
        return json_err(StatusCode::NOT_FOUND, "revisión origen no encontrada");
    };
    let Some(new_p) = load_rev_json(&state, new_id, "project.json").await else {
        return json_err(StatusCode::NOT_FOUND, "revisión destino no encontrada");
    };
    let old_m = load_rev_json(&state, old_id, "mounting.json")
        .await
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let new_m = load_rev_json(&state, new_id, "mounting.json")
        .await
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let d = crate::diff::diff_revisions(&old_p, &new_p, &old_m, &new_m);
    axum::Json(d).into_response()
}

#[derive(Deserialize)]
struct ApplyRevisionReq {
    revision_id: i64,
}

async fn apply_revision_to_order(
    State(state): State<ApiState>,
    headers: HeaderMap,
    OfficeUser(auth): OfficeUser,
    UrlPath(order_id): UrlPath<i64>,
    axum::Json(req): axum::Json<ApplyRevisionReq>,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    let Ok(Some(order)) = state.db.get_order(order_id) else {
        return json_err(StatusCode::NOT_FOUND, "orden no encontrada");
    };
    let Ok(Some(new_rev)) = state.db.get_revision(req.revision_id) else {
        return json_err(StatusCode::NOT_FOUND, "revisión nueva no encontrada");
    };
    if new_rev.estado != RevisionState::Publicada {
        return json_err(
            StatusCode::BAD_REQUEST,
            "la revisión nueva debe estar publicada",
        );
    }

    let old_p = load_rev_json(&state, order.revision_id, "project.json")
        .await
        .unwrap_or_default();
    let new_p = load_rev_json(&state, new_rev.id, "project.json")
        .await
        .unwrap_or_default();
    let d = crate::diff::diff_revisions(&old_p, &new_p, &[], &[]);
    let modified: Vec<String> = d.modified_wires.into_iter().map(|m| m.clave).collect();

    let old_rev_id = order.revision_id;
    match state.db.apply_revision_to_order(
        order_id,
        new_rev.id,
        &modified,
        &d.removed_wires,
        auth.user.id,
    ) {
        Ok(updated) => {
            let _ = state
                .db
                .set_revision_state(old_rev_id, RevisionState::Obsoleta, auth.user.id);
            axum::Json(updated).into_response()
        }
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn get_pref(
    State(state): State<ApiState>,
    auth: AuthUser,
    UrlPath(key): UrlPath<String>,
) -> Response {
    match state.db.get_user_prefs(auth.user.id, &key) {
        Ok(Some(json)) => ([(CONTENT_TYPE, "application/json")], json).into_response(),
        Ok(None) => ([(CONTENT_TYPE, "application/json")], "{}").into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn put_pref(
    State(state): State<ApiState>,
    headers: HeaderMap,
    auth: AuthUser,
    UrlPath(key): UrlPath<String>,
    body: String,
) -> Response {
    if let Err((s, m)) = check_csrf(&headers, &auth) {
        return json_err(s, m);
    }
    if serde_json::from_str::<serde_json::Value>(&body).is_err() {
        return json_err(StatusCode::BAD_REQUEST, "JSON no válido");
    }
    match state.db.save_user_prefs(auth.user.id, &key, &body) {
        Ok(()) => axum::Json(serde_json::json!({ "ok": true })).into_response(),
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
