//! Tests de integración del servidor (criterios de aceptación del sprint 3).

use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use ecad_server::auth::hash_password;
use ecad_server::build_api_app;
use ecad_server::config::Config;
use ecad_server::db::{Db, Role};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ecad-server-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn login(app: &Router, nombre: &str, clave: &str) -> (String, String) {
    let req = Request::builder()
        .method("POST")
        .uri("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "nombre": nombre, "clave": clave }).to_string(),
        ))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let json = body_json(resp).await;
    let csrf = json["csrf_token"].as_str().unwrap().to_owned();
    (cookie, csrf)
}

#[tokio::test]
async fn office_uploads_publishes_and_workshop_reads_only() {
    let dir = temp_dir("workflow");
    let cfg = Config {
        data_dir: dir.clone(),
        ..Config::default()
    };
    let db = Db::open(&cfg.db_path()).unwrap();
    db.create_user("ana", Role::Oficina, &hash_password("secreto1").unwrap())
        .unwrap();
    db.create_user("luis", Role::Taller, &hash_password("secreto2").unwrap())
        .unwrap();

    let app = build_api_app(db.clone(), cfg.clone());

    let (ana_cookie, ana_csrf) = login(&app, "ana", "secreto1").await;
    let (luis_cookie, luis_csrf) = login(&app, "luis", "secreto2").await;

    // Sin token CSRF se rechaza.
    let no_csrf = Request::builder()
        .method("POST")
        .uri("/api/projects")
        .header(header::COOKIE, &ana_cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"numero":"P1","nombre":"Cuadro"}"#))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(no_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Oficina crea proyecto.
    let create_proj = Request::builder()
        .method("POST")
        .uri("/api/projects")
        .header(header::COOKIE, &ana_cookie)
        .header("x-csrf-token", &ana_csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"numero":"P-100","nombre":"Rectificadora","cliente":"ACME"}"#,
        ))
        .unwrap();
    let resp = app.clone().oneshot(create_proj).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let proj_id = body_json(resp).await["id"].as_i64().unwrap();

    // Oficina sube samples/ejemplo.epdz en multipart.
    let epdz_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/ejemplo.epdz");
    let epdz_bytes = std::fs::read(epdz_path).unwrap();
    let boundary = "----ecadtestboundary";
    let mut mp = Vec::new();
    mp.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"notas\"\r\n\r\nInicial\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ejemplo.epdz\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes(),
    );
    mp.extend_from_slice(&epdz_bytes);
    mp.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let upload = Request::builder()
        .method("POST")
        .uri(format!("/api/projects/{proj_id}/revisions"))
        .header(header::COOKIE, &ana_cookie)
        .header("x-csrf-token", &ana_csrf)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(mp))
        .unwrap();
    let resp = app.clone().oneshot(upload).await.unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let job_id = body_json(resp).await["id"].as_i64().unwrap();

    // Esperar a que termine el procesado en segundo plano.
    let mut rev_id = None;
    for _ in 0..300 {
        let req = Request::builder()
            .uri(format!("/api/jobs/{job_id}"))
            .header(header::COOKIE, &ana_cookie)
            .body(Body::empty())
            .unwrap();
        let job = body_json(app.clone().oneshot(req).await.unwrap()).await;
        if job["estado"] == "completado" {
            rev_id = job["revision_id"].as_i64();
            break;
        }
        assert_ne!(job["estado"], "error", "job failed: {job}");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let rev_id = rev_id.expect("el trabajo no completó a tiempo");

    // Oficina publica la revisión y crea una orden.
    let publish = Request::builder()
        .method("POST")
        .uri(format!("/api/revisions/{rev_id}/publish"))
        .header(header::COOKIE, &ana_cookie)
        .header("x-csrf-token", &ana_csrf)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(publish).await.unwrap().status(),
        StatusCode::OK
    );

    let order_req = Request::builder()
        .method("POST")
        .uri("/api/orders")
        .header(header::COOKIE, &ana_cookie)
        .header("x-csrf-token", &ana_csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "revision_id": rev_id, "espacio_instalacion": "A1" }).to_string(),
        ))
        .unwrap();
    let order_resp = app.clone().oneshot(order_req).await.unwrap();
    assert_eq!(order_resp.status(), StatusCode::CREATED);
    let order_id = body_json(order_resp).await["id"].as_i64().unwrap();

    // Taller ve la orden, el SVG de la página 1, la vista de placa A1, el
    // índice de dispositivos y los recorridos de cable.
    for uri in [
        "/api/orders".to_owned(),
        format!("/api/revisions/{rev_id}/pages/1"),
        format!("/api/revisions/{rev_id}/plates/A1"),
        format!("/api/revisions/{rev_id}/devices"),
        format!("/api/orders/{order_id}/plate"),
        format!("/api/orders/{order_id}/wire-paths"),
    ] {
        let req = Request::builder()
            .uri(&uri)
            .header(header::COOKIE, &luis_cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK,
            "{uri}"
        );
    }

    // Sprint 4: taller lista cables, filtra por -XD11, marca ambos extremos y recibe SSE.
    let wires_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/wires"))
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let wires_json = body_json(app.clone().oneshot(wires_req).await.unwrap()).await;
    let wires = wires_json["wires"].as_array().unwrap();
    assert_eq!(wires.len(), 847);
    let xd11 = wires
        .iter()
        .find(|w| {
            w["connection"]["source"]["designation"]["full"]
                .as_str()
                .is_some_and(|s| s.contains("-XD11"))
                || w["connection"]["target"]["designation"]["full"]
                    .as_str()
                    .is_some_and(|s| s.contains("-XD11"))
        })
        .expect("debe haber al menos un cable en -XD11");
    let clave = xd11["clave"].as_str().unwrap().to_owned();

    // Suscribirse al stream SSE antes de marcar.
    let sse_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/events/stream"))
        .header(header::COOKIE, &ana_cookie)
        .body(Body::empty())
        .unwrap();
    let sse_resp = app.clone().oneshot(sse_req).await.unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let mut sse_body = sse_resp.into_body();

    for ext in ["origen", "destino"] {
        let mark = Request::builder()
            .method("POST")
            .uri(format!("/api/orders/{order_id}/wires/state"))
            .header(header::COOKIE, &luis_cookie)
            .header("x-csrf-token", &luis_csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({
                    "conexion_clave": clave,
                    "extremo": ext,
                    "estado": "hecho",
                })
                .to_string(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(mark).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let j = body_json(resp).await;
        assert_eq!(j["anterior"], "pendiente");
    }

    // El otro operario recibe el evento en vivo en < 1 s.
    let frame = tokio::time::timeout(std::time::Duration::from_secs(1), sse_body.frame())
        .await
        .expect("timeout esperando SSE")
        .unwrap()
        .unwrap();
    let chunk = String::from_utf8_lossy(frame.data_ref().unwrap());
    assert!(chunk.contains(&clave), "SSE recibido: {chunk}");

    // Exportación CSV de etiquetas.
    let csv_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/wires/labels.csv"))
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let csv_resp = app.clone().oneshot(csv_req).await.unwrap();
    assert_eq!(csv_resp.status(), StatusCode::OK);
    let csv_bytes = csv_resp.into_body().collect().await.unwrap().to_bytes();
    let csv_text = std::str::from_utf8(&csv_bytes).unwrap();
    assert_eq!(csv_text.lines().count(), 848);

    // Persistencia de preferencias de usuario.
    let put_pref = Request::builder()
        .method("PUT")
        .uri("/api/prefs/wiring")
        .header(header::COOKIE, &luis_cookie)
        .header("x-csrf-token", &luis_csrf)
        .body(Body::from(r#"{"estado":"pendiente"}"#))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(put_pref).await.unwrap().status(),
        StatusCode::OK
    );
    let get_pref = Request::builder()
        .uri("/api/prefs/wiring")
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let pref_json = body_json(app.clone().oneshot(get_pref).await.unwrap()).await;
    assert_eq!(pref_json["estado"], "pendiente");

    // Sprint 6: BOM, picking por GTIN, montaje, cortes, taladros y STL.
    let bom_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/bom"))
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let bom = body_json(app.clone().oneshot(bom_req).await.unwrap()).await;
    let bom_arr = bom.as_array().unwrap();
    assert!(!bom_arr.is_empty());
    let with_gtin = bom_arr
        .iter()
        .find(|b| b["gtin"].as_str().is_some_and(|s| !s.is_empty()))
        .expect("debe haber al menos un artículo con GTIN");
    let gtin = with_gtin["gtin"].as_str().unwrap().to_owned();
    let expected_pn = with_gtin["part_number"].as_str().unwrap().to_owned();

    let scan = Request::builder()
        .method("POST")
        .uri(format!("/api/orders/{order_id}/parts/state"))
        .header(header::COOKIE, &luis_cookie)
        .header("x-csrf-token", &luis_csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "gtin": gtin, "estado": "hecho" }).to_string(),
        ))
        .unwrap();
    let scan_resp = app.clone().oneshot(scan).await.unwrap();
    assert_eq!(scan_resp.status(), StatusCode::OK);
    assert_eq!(body_json(scan_resp).await["pieza_clave"], expected_pn);

    let drill_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/drilling/all"))
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let drill_resp = app.clone().oneshot(drill_req).await.unwrap();
    assert_eq!(drill_resp.status(), StatusCode::OK);
    let drill_svg = String::from_utf8(
        drill_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(drill_svg.contains("data-hole="));

    let stl_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/stl"))
        .header(header::COOKIE, &luis_cookie)
        .body(Body::empty())
        .unwrap();
    let stl_resp = app.clone().oneshot(stl_req).await.unwrap();
    assert_eq!(stl_resp.status(), StatusCode::OK);
    let stl_bytes = stl_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(ecad_core::stl::read_stl(&stl_bytes).is_some());

    for uri in [
        format!("/api/orders/{order_id}/mounting"),
        format!("/api/orders/{order_id}/cuts"),
        format!("/api/orders/{order_id}/parts/labels.csv"),
    ] {
        let req = Request::builder()
            .uri(&uri)
            .header(header::COOKIE, &luis_cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK
        );
    }

    // Sprint 8: comentarios, progreso, historial de eventos e informe PDF.
    let add_c = Request::builder()
        .method("POST")
        .uri(format!("/api/orders/{order_id}/comments"))
        .header(header::COOKIE, &luis_cookie)
        .header("x-csrf-token", &luis_csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "objeto_clave": clave, "texto": "Falta puntera" }).to_string(),
        ))
        .unwrap();
    let c_resp = app.clone().oneshot(add_c).await.unwrap();
    assert_eq!(c_resp.status(), StatusCode::CREATED);
    let comment_id = body_json(c_resp).await["id"].as_i64().unwrap();

    let prog_req = Request::builder()
        .uri("/api/orders/progress")
        .header(header::COOKIE, &ana_cookie)
        .body(Body::empty())
        .unwrap();
    let prog = body_json(app.clone().oneshot(prog_req).await.unwrap()).await;
    assert_eq!(prog[0]["extremos_hechos"], 2);
    assert_eq!(prog[0]["comentarios_abiertos"], 1);

    let res_c = Request::builder()
        .method("POST")
        .uri(format!("/api/comments/{comment_id}/resolve"))
        .header(header::COOKIE, &ana_cookie)
        .header("x-csrf-token", &ana_csrf)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(res_c).await.unwrap().status(),
        StatusCode::OK
    );

    let pdf_req = Request::builder()
        .uri(format!("/api/orders/{order_id}/report.pdf"))
        .header(header::COOKIE, &ana_cookie)
        .body(Body::empty())
        .unwrap();
    let pdf_resp = app.clone().oneshot(pdf_req).await.unwrap();
    assert_eq!(pdf_resp.status(), StatusCode::OK);
    let pdf_bytes = pdf_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));

    // Taller NO puede crear proyectos ni publicar.
    let forbidden_proj = Request::builder()
        .method("POST")
        .uri("/api/projects")
        .header(header::COOKIE, &luis_cookie)
        .header("x-csrf-token", &luis_csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"numero":"P2","nombre":"No"}"#))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(forbidden_proj).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Copia de seguridad en caliente.
    let backup_path = dir.join("backup.db");
    db.backup_to(&backup_path).unwrap();
    let backed = Db::open(&backup_path).unwrap();
    assert_eq!(backed.list_projects().unwrap().len(), 1);
    assert_eq!(backed.list_orders(true).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn revision_diff_and_migration_preserve_unchanged_work() {
    let dir = temp_dir("revdiff");
    let cfg = Config {
        data_dir: dir.clone(),
        ..Config::default()
    };
    let db = Db::open(&cfg.db_path()).unwrap();
    let office = db
        .create_user("ana", Role::Oficina, &hash_password("secreto1").unwrap())
        .unwrap();
    let proj = db
        .create_project("P-2", "Cuadro", "ACME", office.id)
        .unwrap();

    let rev1 = db
        .insert_revision(proj.id, "r1.epdz", office.id, "")
        .unwrap();
    db.set_revision_state(
        rev1.id,
        ecad_server::db::RevisionState::Publicada,
        office.id,
    )
    .unwrap();
    let rev2 = db
        .insert_revision(proj.id, "r2.epdz", office.id, "")
        .unwrap();
    db.set_revision_state(
        rev2.id,
        ecad_server::db::RevisionState::Publicada,
        office.id,
    )
    .unwrap();

    let mk_wire = |n: usize, sec: &str| {
        serde_json::json!({
            "source": { "designation": { "full": format!("+A1-K{n}:1") } },
            "target": { "designation": { "full": format!("+A1-XD1:{n}") } },
            "cross_section": sec,
            "color": "BK",
        })
    };
    let p1 = serde_json::json!({
        "connections": [
            mk_wire(1, "1.5 mm²"),
            mk_wire(2, "1.5 mm²"),
            mk_wire(3, "1.5 mm²"),
            mk_wire(4, "1.5 mm²"),
            mk_wire(5, "1.5 mm²"),
        ]
    });
    let p2 = serde_json::json!({
        "connections": [
            mk_wire(1, "2.5 mm²"),
            mk_wire(2, "2.5 mm²"),
            mk_wire(3, "2.5 mm²"),
            mk_wire(4, "1.5 mm²"),
        ]
    });
    for (rid, p) in [(rev1.id, p1), (rev2.id, p2)] {
        let cdir = cfg.cache_dir().join(format!("rev_{rid}"));
        std::fs::create_dir_all(&cdir).unwrap();
        std::fs::write(cdir.join("project.json"), serde_json::to_vec(&p).unwrap()).unwrap();
    }

    let order = db.create_order(rev1.id, "A1", office.id).unwrap();
    db.set_wire_end_state(
        order.id,
        "+A1-K4:1->+A1-XD1:4",
        ecad_server::db::WireEnd::Origen,
        ecad_server::db::WireState::Hecho,
        office.id,
    )
    .unwrap();
    db.set_wire_end_state(
        order.id,
        "+A1-K5:1->+A1-XD1:5",
        ecad_server::db::WireEnd::Origen,
        ecad_server::db::WireState::Hecho,
        office.id,
    )
    .unwrap();

    let app = build_api_app(db.clone(), cfg.clone());
    let (cookie, csrf) = login(&app, "ana", "secreto1").await;

    let diff_req = Request::builder()
        .uri(format!("/api/revisions/{}/diff/{}", rev1.id, rev2.id))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let diff = body_json(app.clone().oneshot(diff_req).await.unwrap()).await;
    assert_eq!(diff["modified_wires"].as_array().unwrap().len(), 3);
    assert_eq!(diff["removed_wires"].as_array().unwrap().len(), 1);
    assert_eq!(diff["added_wires"].as_array().unwrap().len(), 0);

    let apply_req = Request::builder()
        .method("POST")
        .uri(format!("/api/orders/{}/apply-revision", order.id))
        .header(header::COOKIE, &cookie)
        .header("x-csrf-token", &csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "revision_id": rev2.id }).to_string(),
        ))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(apply_req).await.unwrap().status(),
        StatusCode::OK
    );

    let states = db.list_wire_states(order.id).unwrap();
    let k4 = states
        .iter()
        .find(|s| s.conexion_clave == "+A1-K4:1->+A1-XD1:4")
        .unwrap();
    let k5 = states
        .iter()
        .find(|s| s.conexion_clave == "+A1-K5:1->+A1-XD1:5")
        .unwrap();
    assert_eq!(k4.estado, ecad_server::db::WireState::Hecho);
    assert_eq!(k5.estado, ecad_server::db::WireState::Desmontar);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn offline_bundle_and_idempotent_sync_20_events() {
    let dir = temp_dir("offline");
    let cfg = Config {
        data_dir: dir.clone(),
        ..Config::default()
    };
    let db = Db::open(&cfg.db_path()).unwrap();
    let user = db
        .create_user("pedro", Role::Taller, &hash_password("clave123").unwrap())
        .unwrap();
    let office = db
        .create_user("ana", Role::Oficina, &hash_password("clave123").unwrap())
        .unwrap();
    let proj = db.create_project("P-9", "Obra", "ACME", office.id).unwrap();
    let rev = db
        .insert_revision(proj.id, "r1.epdz", office.id, "")
        .unwrap();
    db.set_revision_state(rev.id, ecad_server::db::RevisionState::Publicada, office.id)
        .unwrap();
    let cdir = cfg.cache_dir().join(format!("rev_{}", rev.id));
    std::fs::create_dir_all(&cdir).unwrap();
    std::fs::write(cdir.join("project.json"), br#"{"connections":[]}"#).unwrap();
    let order = db.create_order(rev.id, "A1", office.id).unwrap();

    let app = build_api_app(db.clone(), cfg.clone());
    let (cookie, csrf) = login(&app, "pedro", "clave123").await;

    // Descargar paquete offline.
    let bundle_req = Request::builder()
        .uri(format!("/api/orders/{}/bundle", order.id))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let bundle_resp = app.clone().oneshot(bundle_req).await.unwrap();
    assert_eq!(bundle_resp.status(), StatusCode::OK);
    let bundle = body_json(bundle_resp).await;
    assert_eq!(bundle["order"]["id"], order.id);

    // 20 cambios marcados offline con timestamp original.
    let events: Vec<Value> = (1..=20)
        .map(|i| {
            serde_json::json!({
                "client_event_id": format!("ev-pedro-{i}"),
                "orden_id": order.id,
                "conexion_clave": format!("+A1-K{i}:1->+A1-XD1:{i}"),
                "extremo": "origen",
                "estado": "hecho",
                "cuando": 1_700_000_000 + i,
            })
        })
        .collect();
    let payload = serde_json::json!({ "events": events }).to_string();

    let sync1 = Request::builder()
        .method("POST")
        .uri("/api/sync")
        .header(header::COOKIE, &cookie)
        .header("x-csrf-token", &csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.clone()))
        .unwrap();
    let res1 = body_json(app.clone().oneshot(sync1).await.unwrap()).await;
    assert_eq!(res1["applied"], 20);
    assert_eq!(res1["skipped"], 0);

    // Reintento tras corte de red: 0 duplicados.
    let sync2 = Request::builder()
        .method("POST")
        .uri("/api/sync")
        .header(header::COOKIE, &cookie)
        .header("x-csrf-token", &csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload))
        .unwrap();
    let res2 = body_json(app.clone().oneshot(sync2).await.unwrap()).await;
    assert_eq!(res2["applied"], 0);
    assert_eq!(res2["skipped"], 20);

    let states = db.list_wire_states(order.id).unwrap();
    assert_eq!(states.len(), 20);
    assert!(states.iter().all(|s| s.usuario_id == user.id));

    let _ = std::fs::remove_dir_all(&dir);
}
