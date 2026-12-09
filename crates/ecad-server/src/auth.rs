//! Autenticación con Argon2, sesiones por cookie y protección CSRF.

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use rand::RngCore;

use crate::db::{Db, Role, SessionInfo, User};

pub const SESSION_COOKIE: &str = "ecad_session";
pub const CSRF_HEADER: &str = "x-csrf-token";
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;

pub fn hash_password(password: &str) -> Result<String, argon2::password_hash::Error> {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    let salt = SaltString::encode_b64(&bytes)?;
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn session_cookie_header(token: &str, max_age: i64, secure: bool) -> String {
    let sec = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{sec}")
}

pub fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    for raw in headers.get_all(COOKIE) {
        let Ok(s) = raw.to_str() else { continue };
        for part in s.split(';') {
            let part = part.trim();
            if let Some((k, v)) = part.split_once('=')
                && k.trim() == name
            {
                return Some(v.trim());
            }
        }
    }
    None
}

pub fn clear_session_cookie() -> [(axum::http::HeaderName, String); 1] {
    [(SET_COOKIE, session_cookie_header("", 0, false))]
}

/// Usuario autenticado en la petición actual.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: User,
    pub csrf_token: String,
    pub session_token: String,
}

/// Exige usuario con rol `oficina` o `supervisor`.
#[derive(Debug, Clone)]
pub struct OfficeUser(pub AuthUser);

#[derive(Debug)]
pub struct AuthRejection {
    status: StatusCode,
    msg: &'static str,
}

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        (self.status, self.msg).into_response()
    }
}

impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = AuthRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let db = parts
            .extensions
            .get::<Db>()
            .ok_or(AuthRejection {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                msg: "base de datos no disponible",
            })?
            .clone();
        let token = extract_cookie(&parts.headers, SESSION_COOKIE).ok_or(AuthRejection {
            status: StatusCode::UNAUTHORIZED,
            msg: "sesión requerida",
        })?;
        let SessionInfo {
            user, csrf_token, ..
        } = db
            .get_session(token)
            .map_err(|_| AuthRejection {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                msg: "error al leer sesión",
            })?
            .ok_or(AuthRejection {
                status: StatusCode::UNAUTHORIZED,
                msg: "sesión inválida o caducada",
            })?;
        Ok(Self {
            user,
            csrf_token,
            session_token: token.to_owned(),
        })
    }
}

impl<S> FromRequestParts<S> for OfficeUser
where
    S: Send + Sync,
{
    type Rejection = AuthRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = AuthUser::from_request_parts(parts, state).await?;
        if !auth.user.rol.can_manage_projects() {
            return Err(AuthRejection {
                status: StatusCode::FORBIDDEN,
                msg: "requiere rol de oficina o supervisor",
            });
        }
        Ok(Self(auth))
    }
}

/// Comprueba el token CSRF en peticiones que modifican estado.
pub fn check_csrf(headers: &HeaderMap, auth: &AuthUser) -> Result<(), (StatusCode, &'static str)> {
    let provided = headers
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if constant_time_eq(provided.as_bytes(), auth.csrf_token.as_bytes()) {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "token CSRF inválido"))
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn parse_role(s: &str) -> Option<Role> {
    Role::parse(s)
}
