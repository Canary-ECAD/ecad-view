//! Biblioteca interna de `ecad-server` (expuesta para tests de integración).

pub mod api;
pub mod auth;
pub mod config;
pub mod db;
pub mod diff;
pub mod worker;

use axum::Router;
use tower_http::compression::CompressionLayer;

use api::ApiState;
use config::Config;
use db::Db;

/// Construye el router `/api` completo (usado por el binario y por los tests).
pub fn build_api_app(db: Db, config: Config) -> Router {
    Router::new()
        .nest("/api", api::router(ApiState::new(db, config)))
        .layer(CompressionLayer::new())
}
