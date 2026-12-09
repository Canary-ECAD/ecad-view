//! Base de datos SQLite del servidor (`ecad.db`) y migraciones.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("error de SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no se pudo crear el directorio de datos: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Rule(String),
}

pub type Result<T> = std::result::Result<T, DbError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Oficina,
    Taller,
    Supervisor,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Oficina => "oficina",
            Self::Taller => "taller",
            Self::Supervisor => "supervisor",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "oficina" => Some(Self::Oficina),
            "taller" => Some(Self::Taller),
            "supervisor" => Some(Self::Supervisor),
            _ => None,
        }
    }

    pub fn can_manage_projects(self) -> bool {
        matches!(self, Self::Oficina | Self::Supervisor)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RevisionState {
    Borrador,
    Publicada,
    Obsoleta,
}

impl RevisionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Borrador => "borrador",
            Self::Publicada => "publicada",
            Self::Obsoleta => "obsoleta",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "borrador" => Some(Self::Borrador),
            "publicada" => Some(Self::Publicada),
            "obsoleta" => Some(Self::Obsoleta),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub nombre: String,
    pub rol: Role,
    pub activo: bool,
}

#[derive(Debug, Clone)]
pub struct UserAuth {
    pub user: User,
    pub hash_clave: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub user: User,
    pub csrf_token: String,
    pub expira_en: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectRow {
    pub id: i64,
    pub numero: String,
    pub nombre: String,
    pub cliente: String,
    pub creado_en: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RevisionRow {
    pub id: i64,
    pub proyecto_id: i64,
    pub n: i64,
    pub fichero_epdz: String,
    pub subida_por: i64,
    pub subida_en: i64,
    pub estado: RevisionState,
    pub notas: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderRow {
    pub id: i64,
    pub revision_id: i64,
    pub espacio_instalacion: String,
    pub creada_en: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadJobRow {
    pub id: i64,
    pub proyecto_id: i64,
    pub estado: String,
    pub progreso: i64,
    pub error: Option<String>,
    pub revision_id: Option<i64>,
    pub creado_en: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireEnd {
    Origen,
    Destino,
}

impl WireEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Origen => "origen",
            Self::Destino => "destino",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireState {
    Pendiente,
    Hecho,
    Comprobado,
    Desmontar,
    Retirado,
}

impl WireState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pendiente => "pendiente",
            Self::Hecho => "hecho",
            Self::Comprobado => "comprobado",
            Self::Desmontar => "desmontar",
            Self::Retirado => "retirado",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pendiente" => Some(Self::Pendiente),
            "hecho" => Some(Self::Hecho),
            "comprobado" => Some(Self::Comprobado),
            "desmontar" => Some(Self::Desmontar),
            "retirado" => Some(Self::Retirado),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WireEndStateRow {
    pub orden_id: i64,
    pub conexion_clave: String,
    pub extremo: WireEnd,
    pub estado: WireState,
    pub usuario_id: i64,
    pub cuando: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartStateRow {
    pub orden_id: i64,
    pub pieza_clave: String,
    pub estado: WireState,
    pub usuario_id: i64,
    pub cuando: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRow {
    pub id: i64,
    pub orden_id: Option<i64>,
    pub usuario_id: Option<i64>,
    pub tipo: String,
    pub datos_json: String,
    pub cuando: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommentRow {
    pub id: i64,
    pub orden_id: i64,
    pub objeto_clave: String,
    pub usuario_id: i64,
    pub texto: String,
    pub cuando: i64,
    pub resuelto: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OperatorStats {
    pub usuario_id: i64,
    pub nombre: String,
    pub cambios: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderSummary {
    pub orden_id: i64,
    pub revision_id: i64,
    pub espacio_instalacion: String,
    pub creada_en: i64,
    pub ultima_actividad: i64,
    pub tiempo_trabajo_seg: i64,
    pub extremos_hechos: usize,
    pub extremos_comprobados: usize,
    pub piezas_marcadas: usize,
    pub comentarios_abiertos: usize,
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

const MIGRATION_1: &str = "
CREATE TABLE IF NOT EXISTS usuario (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    nombre      TEXT NOT NULL UNIQUE,
    rol         TEXT NOT NULL CHECK (rol IN ('oficina', 'taller', 'supervisor')),
    activo      INTEGER NOT NULL DEFAULT 1,
    hash_clave  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sesion (
    token       TEXT PRIMARY KEY,
    usuario_id  INTEGER NOT NULL REFERENCES usuario(id) ON DELETE CASCADE,
    csrf_token  TEXT NOT NULL,
    expira_en   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sesion_usuario ON sesion(usuario_id);

CREATE TABLE IF NOT EXISTS proyecto (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    numero      TEXT NOT NULL,
    nombre      TEXT NOT NULL,
    cliente     TEXT NOT NULL DEFAULT '',
    creado_en   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS revision (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    proyecto_id   INTEGER NOT NULL REFERENCES proyecto(id) ON DELETE CASCADE,
    n             INTEGER NOT NULL,
    fichero_epdz  TEXT NOT NULL,
    subida_por    INTEGER NOT NULL REFERENCES usuario(id),
    subida_en     INTEGER NOT NULL,
    estado        TEXT NOT NULL CHECK (estado IN ('borrador', 'publicada', 'obsoleta')),
    notas         TEXT NOT NULL DEFAULT '',
    UNIQUE(proyecto_id, n)
);

CREATE TABLE IF NOT EXISTS orden (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    revision_id          INTEGER NOT NULL REFERENCES revision(id) ON DELETE CASCADE,
    espacio_instalacion  TEXT NOT NULL,
    creada_en            INTEGER NOT NULL,
    UNIQUE(revision_id, espacio_instalacion)
);

CREATE TABLE IF NOT EXISTS estado_extremo (
    orden_id        INTEGER NOT NULL REFERENCES orden(id) ON DELETE CASCADE,
    conexion_clave  TEXT NOT NULL,
    extremo         TEXT NOT NULL CHECK (extremo IN ('origen', 'destino')),
    estado          TEXT NOT NULL CHECK (estado IN ('pendiente', 'hecho', 'comprobado', 'desmontar', 'retirado')),
    usuario_id      INTEGER NOT NULL REFERENCES usuario(id),
    cuando          INTEGER NOT NULL,
    PRIMARY KEY (orden_id, conexion_clave, extremo)
);

CREATE TABLE IF NOT EXISTS estado_pieza (
    orden_id     INTEGER NOT NULL REFERENCES orden(id) ON DELETE CASCADE,
    pieza_clave  TEXT NOT NULL,
    estado       TEXT NOT NULL CHECK (estado IN ('pendiente', 'hecho', 'comprobado', 'desmontar', 'retirado')),
    usuario_id   INTEGER NOT NULL REFERENCES usuario(id),
    cuando       INTEGER NOT NULL,
    PRIMARY KEY (orden_id, pieza_clave)
);

CREATE TABLE IF NOT EXISTS comentario (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    orden_id      INTEGER NOT NULL REFERENCES orden(id) ON DELETE CASCADE,
    objeto_clave  TEXT NOT NULL,
    usuario_id    INTEGER NOT NULL REFERENCES usuario(id),
    texto         TEXT NOT NULL,
    cuando        INTEGER NOT NULL,
    resuelto      INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS evento (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    orden_id    INTEGER REFERENCES orden(id) ON DELETE SET NULL,
    usuario_id  INTEGER REFERENCES usuario(id) ON DELETE SET NULL,
    tipo        TEXT NOT NULL,
    datos_json  TEXT NOT NULL,
    cuando      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS trabajo_subida (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    proyecto_id  INTEGER NOT NULL REFERENCES proyecto(id) ON DELETE CASCADE,
    estado       TEXT NOT NULL CHECK (estado IN ('pendiente', 'procesando', 'completado', 'error')),
    progreso     INTEGER NOT NULL DEFAULT 0,
    error        TEXT,
    revision_id  INTEGER REFERENCES revision(id) ON DELETE SET NULL,
    creado_en    INTEGER NOT NULL
);
";

const MIGRATION_2: &str = "
CREATE TABLE IF NOT EXISTS preferencia_usuario (
    usuario_id  INTEGER NOT NULL REFERENCES usuario(id) ON DELETE CASCADE,
    clave       TEXT NOT NULL,
    valor_json  TEXT NOT NULL,
    PRIMARY KEY (usuario_id, clave)
);
";

const MIGRATION_3: &str = "
ALTER TABLE estado_extremo ADD COLUMN necesita_revision INTEGER NOT NULL DEFAULT 0;
";

const MIGRATION_4: &str = "
CREATE TABLE IF NOT EXISTS sync_evento (
    client_event_id  TEXT PRIMARY KEY,
    usuario_id       INTEGER NOT NULL REFERENCES usuario(id),
    aplicado_en      INTEGER NOT NULL
);
";

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);",
        )?;
        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if applied.is_none() {
            conn.execute_batch(MIGRATION_1)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![now_unix()],
            )?;
        }
        let applied_2: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 2",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if applied_2.is_none() {
            conn.execute_batch(MIGRATION_2)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                params![now_unix()],
            )?;
        }
        let applied_3: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 3",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if applied_3.is_none() {
            conn.execute_batch(MIGRATION_3)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
                params![now_unix()],
            )?;
        }
        let applied_4: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 4",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if applied_4.is_none() {
            conn.execute_batch(MIGRATION_4)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
                params![now_unix()],
            )?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("mutex de SQLite envenenado")
    }

    /// Copia de seguridad en caliente con la API de backup de SQLite.
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let src = self.lock();
        let mut dst = Connection::open(dest)?;
        let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
        backup.run_to_completion(100, std::time::Duration::from_millis(10), None)?;
        Ok(())
    }

    pub fn create_user(&self, nombre: &str, rol: Role, hash_clave: &str) -> Result<User> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO usuario (nombre, rol, activo, hash_clave) VALUES (?1, ?2, 1, ?3)",
            params![nombre, rol.as_str(), hash_clave],
        )?;
        let id = conn.last_insert_rowid();
        Ok(User {
            id,
            nombre: nombre.to_owned(),
            rol,
            activo: true,
        })
    }

    pub fn find_user_by_name(&self, nombre: &str) -> Result<Option<UserAuth>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, nombre, rol, activo, hash_clave FROM usuario WHERE nombre = ?1",
            params![nombre],
            |r| {
                let rol_str: String = r.get(2)?;
                Ok(UserAuth {
                    user: User {
                        id: r.get(0)?,
                        nombre: r.get(1)?,
                        rol: Role::parse(&rol_str).unwrap_or(Role::Taller),
                        activo: r.get::<_, i64>(3)? != 0,
                    },
                    hash_clave: r.get(4)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn create_session(
        &self,
        token: &str,
        usuario_id: i64,
        csrf_token: &str,
        ttl_secs: i64,
    ) -> Result<i64> {
        let expira_en = now_unix() + ttl_secs;
        let conn = self.lock();
        conn.execute(
            "INSERT INTO sesion (token, usuario_id, csrf_token, expira_en) VALUES (?1, ?2, ?3, ?4)",
            params![token, usuario_id, csrf_token, expira_en],
        )?;
        Ok(expira_en)
    }

    pub fn get_session(&self, token: &str) -> Result<Option<SessionInfo>> {
        let now = now_unix();
        let conn = self.lock();
        conn.query_row(
            "SELECT u.id, u.nombre, u.rol, u.activo, s.csrf_token, s.expira_en
             FROM sesion s
             JOIN usuario u ON u.id = s.usuario_id
             WHERE s.token = ?1 AND s.expira_en > ?2 AND u.activo = 1",
            params![token, now],
            |r| {
                let rol_str: String = r.get(2)?;
                Ok(SessionInfo {
                    user: User {
                        id: r.get(0)?,
                        nombre: r.get(1)?,
                        rol: Role::parse(&rol_str).unwrap_or(Role::Taller),
                        activo: r.get::<_, i64>(3)? != 0,
                    },
                    csrf_token: r.get(4)?,
                    expira_en: r.get(5)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_session(&self, token: &str) -> Result<()> {
        self.lock()
            .execute("DELETE FROM sesion WHERE token = ?1", params![token])?;
        Ok(())
    }

    pub fn create_project(
        &self,
        numero: &str,
        nombre: &str,
        cliente: &str,
        usuario_id: i64,
    ) -> Result<ProjectRow> {
        let creado_en = now_unix();
        let conn = self.lock();
        conn.execute(
            "INSERT INTO proyecto (numero, nombre, cliente, creado_en) VALUES (?1, ?2, ?3, ?4)",
            params![numero, nombre, cliente, creado_en],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.log_event(
            None,
            Some(usuario_id),
            "proyecto.creado",
            &serde_json::json!({ "proyecto_id": id, "numero": numero, "nombre": nombre }),
        )?;
        Ok(ProjectRow {
            id,
            numero: numero.to_owned(),
            nombre: nombre.to_owned(),
            cliente: cliente.to_owned(),
            creado_en,
        })
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, numero, nombre, cliente, creado_en FROM proyecto ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ProjectRow {
                id: r.get(0)?,
                numero: r.get(1)?,
                nombre: r.get(2)?,
                cliente: r.get(3)?,
                creado_en: r.get(4)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_project(&self, id: i64) -> Result<Option<ProjectRow>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, numero, nombre, cliente, creado_en FROM proyecto WHERE id = ?1",
            params![id],
            |r| {
                Ok(ProjectRow {
                    id: r.get(0)?,
                    numero: r.get(1)?,
                    nombre: r.get(2)?,
                    cliente: r.get(3)?,
                    creado_en: r.get(4)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn create_upload_job(&self, proyecto_id: i64) -> Result<UploadJobRow> {
        let creado_en = now_unix();
        let conn = self.lock();
        conn.execute(
            "INSERT INTO trabajo_subida (proyecto_id, estado, progreso, creado_en) VALUES (?1, 'pendiente', 0, ?2)",
            params![proyecto_id, creado_en],
        )?;
        let id = conn.last_insert_rowid();
        Ok(UploadJobRow {
            id,
            proyecto_id,
            estado: "pendiente".into(),
            progreso: 0,
            error: None,
            revision_id: None,
            creado_en,
        })
    }

    pub fn update_upload_job(
        &self,
        job_id: i64,
        estado: &str,
        progreso: i64,
        error: Option<&str>,
        revision_id: Option<i64>,
    ) -> Result<()> {
        self.lock().execute(
            "UPDATE trabajo_subida SET estado = ?1, progreso = ?2, error = ?3, revision_id = ?4 WHERE id = ?5",
            params![estado, progreso, error, revision_id, job_id],
        )?;
        Ok(())
    }

    pub fn get_upload_job(&self, job_id: i64) -> Result<Option<UploadJobRow>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, proyecto_id, estado, progreso, error, revision_id, creado_en FROM trabajo_subida WHERE id = ?1",
            params![job_id],
            |r| {
                Ok(UploadJobRow {
                    id: r.get(0)?,
                    proyecto_id: r.get(1)?,
                    estado: r.get(2)?,
                    progreso: r.get(3)?,
                    error: r.get(4)?,
                    revision_id: r.get(5)?,
                    creado_en: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn insert_revision(
        &self,
        proyecto_id: i64,
        fichero_epdz: &str,
        subida_por: i64,
        notas: &str,
    ) -> Result<RevisionRow> {
        let subida_en = now_unix();
        let conn = self.lock();
        let next_n: i64 = conn.query_row(
            "SELECT COALESCE(MAX(n), 0) + 1 FROM revision WHERE proyecto_id = ?1",
            params![proyecto_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO revision (proyecto_id, n, fichero_epdz, subida_por, subida_en, estado, notas)
             VALUES (?1, ?2, ?3, ?4, ?5, 'borrador', ?6)",
            params![proyecto_id, next_n, fichero_epdz, subida_por, subida_en, notas],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.log_event(
            None,
            Some(subida_por),
            "revision.subida",
            &serde_json::json!({ "proyecto_id": proyecto_id, "revision_id": id, "n": next_n }),
        )?;
        Ok(RevisionRow {
            id,
            proyecto_id,
            n: next_n,
            fichero_epdz: fichero_epdz.to_owned(),
            subida_por,
            subida_en,
            estado: RevisionState::Borrador,
            notas: notas.to_owned(),
        })
    }

    pub fn list_revisions(&self, proyecto_id: i64) -> Result<Vec<RevisionRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, proyecto_id, n, fichero_epdz, subida_por, subida_en, estado, notas
             FROM revision WHERE proyecto_id = ?1 ORDER BY n DESC",
        )?;
        let rows = stmt.query_map(params![proyecto_id], Self::map_revision)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_revision(&self, id: i64) -> Result<Option<RevisionRow>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, proyecto_id, n, fichero_epdz, subida_por, subida_en, estado, notas
             FROM revision WHERE id = ?1",
            params![id],
            Self::map_revision,
        )
        .optional()
        .map_err(Into::into)
    }

    fn map_revision(r: &rusqlite::Row<'_>) -> rusqlite::Result<RevisionRow> {
        let estado_str: String = r.get(6)?;
        Ok(RevisionRow {
            id: r.get(0)?,
            proyecto_id: r.get(1)?,
            n: r.get(2)?,
            fichero_epdz: r.get(3)?,
            subida_por: r.get(4)?,
            subida_en: r.get(5)?,
            estado: RevisionState::parse(&estado_str).unwrap_or(RevisionState::Borrador),
            notas: r.get(7)?,
        })
    }

    pub fn set_revision_state(
        &self,
        revision_id: i64,
        estado: RevisionState,
        usuario_id: i64,
    ) -> Result<RevisionRow> {
        let conn = self.lock();
        let changed = conn.execute(
            "UPDATE revision SET estado = ?1 WHERE id = ?2",
            params![estado.as_str(), revision_id],
        )?;
        if changed == 0 {
            return Err(DbError::Rule("revisión no encontrada".into()));
        }
        drop(conn);
        self.log_event(
            None,
            Some(usuario_id),
            &format!("revision.{}", estado.as_str()),
            &serde_json::json!({ "revision_id": revision_id }),
        )?;
        self.get_revision(revision_id)?
            .ok_or_else(|| DbError::Rule("revisión no encontrada".into()))
    }

    pub fn create_order(
        &self,
        revision_id: i64,
        espacio_instalacion: &str,
        usuario_id: i64,
    ) -> Result<OrderRow> {
        let rev = self
            .get_revision(revision_id)?
            .ok_or_else(|| DbError::Rule("revisión no encontrada".into()))?;
        if rev.estado != RevisionState::Publicada {
            return Err(DbError::Rule(
                "solo se pueden crear órdenes sobre una revisión publicada".into(),
            ));
        }
        let creada_en = now_unix();
        let conn = self.lock();
        conn.execute(
            "INSERT INTO orden (revision_id, espacio_instalacion, creada_en) VALUES (?1, ?2, ?3)",
            params![revision_id, espacio_instalacion, creada_en],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.log_event(
            Some(id),
            Some(usuario_id),
            "orden.creada",
            &serde_json::json!({ "revision_id": revision_id, "espacio": espacio_instalacion }),
        )?;
        Ok(OrderRow {
            id,
            revision_id,
            espacio_instalacion: espacio_instalacion.to_owned(),
            creada_en,
        })
    }

    pub fn list_orders(&self, include_non_published: bool) -> Result<Vec<OrderRow>> {
        let conn = self.lock();
        let sql = if include_non_published {
            "SELECT o.id, o.revision_id, o.espacio_instalacion, o.creada_en
             FROM orden o ORDER BY o.id DESC"
        } else {
            "SELECT o.id, o.revision_id, o.espacio_instalacion, o.creada_en
             FROM orden o
             JOIN revision r ON r.id = o.revision_id
             WHERE r.estado = 'publicada'
             ORDER BY o.id DESC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(OrderRow {
                id: r.get(0)?,
                revision_id: r.get(1)?,
                espacio_instalacion: r.get(2)?,
                creada_en: r.get(3)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_order(&self, id: i64) -> Result<Option<OrderRow>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, revision_id, espacio_instalacion, creada_en FROM orden WHERE id = ?1",
            params![id],
            |r| {
                Ok(OrderRow {
                    id: r.get(0)?,
                    revision_id: r.get(1)?,
                    espacio_instalacion: r.get(2)?,
                    creada_en: r.get(3)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn log_event(
        &self,
        orden_id: Option<i64>,
        usuario_id: Option<i64>,
        tipo: &str,
        datos: &serde_json::Value,
    ) -> Result<()> {
        let cuando = now_unix();
        let json = serde_json::to_string(datos).unwrap_or_else(|_| "{}".into());
        self.lock().execute(
            "INSERT INTO evento (orden_id, usuario_id, tipo, datos_json, cuando) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![orden_id, usuario_id, tipo, json, cuando],
        )?;
        Ok(())
    }

    pub fn list_events(&self, limit: usize) -> Result<Vec<EventRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, orden_id, usuario_id, tipo, datos_json, cuando FROM evento ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![i64::try_from(limit).unwrap_or(100)], |r| {
            Ok(EventRow {
                id: r.get(0)?,
                orden_id: r.get(1)?,
                usuario_id: r.get(2)?,
                tipo: r.get(3)?,
                datos_json: r.get(4)?,
                cuando: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Cambia el estado de un extremo de cable en una orden, registra evento
    /// inmutable y devuelve el estado anterior (para deshacer).
    pub fn set_wire_end_state(
        &self,
        orden_id: i64,
        conexion_clave: &str,
        extremo: WireEnd,
        estado: WireState,
        usuario_id: i64,
    ) -> Result<(WireEndStateRow, WireState)> {
        let cuando = now_unix();
        let conn = self.lock();
        let prev_str: Option<String> = conn
            .query_row(
                "SELECT estado FROM estado_extremo WHERE orden_id = ?1 AND conexion_clave = ?2 AND extremo = ?3",
                params![orden_id, conexion_clave, extremo.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let prev = prev_str
            .as_deref()
            .and_then(WireState::parse)
            .unwrap_or(WireState::Pendiente);

        conn.execute(
            "INSERT INTO estado_extremo (orden_id, conexion_clave, extremo, estado, usuario_id, cuando)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(orden_id, conexion_clave, extremo) DO UPDATE SET
               estado = excluded.estado,
               usuario_id = excluded.usuario_id,
               cuando = excluded.cuando",
            params![
                orden_id,
                conexion_clave,
                extremo.as_str(),
                estado.as_str(),
                usuario_id,
                cuando
            ],
        )?;
        drop(conn);

        self.log_event(
            Some(orden_id),
            Some(usuario_id),
            "cable.estado",
            &serde_json::json!({
                "conexion_clave": conexion_clave,
                "extremo": extremo.as_str(),
                "anterior": prev.as_str(),
                "estado": estado.as_str(),
            }),
        )?;

        Ok((
            WireEndStateRow {
                orden_id,
                conexion_clave: conexion_clave.to_owned(),
                extremo,
                estado,
                usuario_id,
                cuando,
            },
            prev,
        ))
    }

    pub fn list_wire_states(&self, orden_id: i64) -> Result<Vec<WireEndStateRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT orden_id, conexion_clave, extremo, estado, usuario_id, cuando
             FROM estado_extremo WHERE orden_id = ?1",
        )?;
        let rows = stmt.query_map(params![orden_id], |r| {
            let ext_s: String = r.get(2)?;
            let est_s: String = r.get(3)?;
            Ok(WireEndStateRow {
                orden_id: r.get(0)?,
                conexion_clave: r.get(1)?,
                extremo: if ext_s == "destino" {
                    WireEnd::Destino
                } else {
                    WireEnd::Origen
                },
                estado: WireState::parse(&est_s).unwrap_or(WireState::Pendiente),
                usuario_id: r.get(4)?,
                cuando: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn save_user_prefs(&self, usuario_id: i64, clave: &str, valor_json: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO preferencia_usuario (usuario_id, clave, valor_json)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(usuario_id, clave) DO UPDATE SET valor_json = excluded.valor_json",
            params![usuario_id, clave, valor_json],
        )?;
        Ok(())
    }

    pub fn get_user_prefs(&self, usuario_id: i64, clave: &str) -> Result<Option<String>> {
        self.lock()
            .query_row(
                "SELECT valor_json FROM preferencia_usuario WHERE usuario_id = ?1 AND clave = ?2",
                params![usuario_id, clave],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set_part_state(
        &self,
        orden_id: i64,
        pieza_clave: &str,
        estado: WireState,
        usuario_id: i64,
    ) -> Result<PartStateRow> {
        let cuando = now_unix();
        self.lock().execute(
            "INSERT INTO estado_pieza (orden_id, pieza_clave, estado, usuario_id, cuando)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(orden_id, pieza_clave) DO UPDATE SET
               estado = excluded.estado,
               usuario_id = excluded.usuario_id,
               cuando = excluded.cuando",
            params![orden_id, pieza_clave, estado.as_str(), usuario_id, cuando],
        )?;
        self.log_event(
            Some(orden_id),
            Some(usuario_id),
            "pieza.estado",
            &serde_json::json!({ "pieza_clave": pieza_clave, "estado": estado.as_str() }),
        )?;
        Ok(PartStateRow {
            orden_id,
            pieza_clave: pieza_clave.to_owned(),
            estado,
            usuario_id,
            cuando,
        })
    }

    pub fn list_part_states(&self, orden_id: i64) -> Result<Vec<PartStateRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT orden_id, pieza_clave, estado, usuario_id, cuando
             FROM estado_pieza WHERE orden_id = ?1",
        )?;
        let rows = stmt.query_map(params![orden_id], |r| {
            let est_s: String = r.get(2)?;
            Ok(PartStateRow {
                orden_id: r.get(0)?,
                pieza_clave: r.get(1)?,
                estado: WireState::parse(&est_s).unwrap_or(WireState::Pendiente),
                usuario_id: r.get(3)?,
                cuando: r.get(4)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Migra una orden a `new_revision_id` en una transacción:
    /// - Lo no afectado conserva su estado.
    /// - Lo modificado que estaba hecho/comprobado queda marcado para revisar.
    /// - Lo eliminado que estaba hecho/comprobado pasa a `desmontar`.
    pub fn apply_revision_to_order(
        &self,
        orden_id: i64,
        new_revision_id: i64,
        modified_keys: &[String],
        removed_keys: &[String],
        usuario_id: i64,
    ) -> Result<OrderRow> {
        let cuando = now_unix();
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        tx.execute(
            "UPDATE orden SET revision_id = ?1 WHERE id = ?2",
            params![new_revision_id, orden_id],
        )?;

        for k in modified_keys {
            tx.execute(
                "UPDATE estado_extremo
                 SET necesita_revision = 1, cuando = ?1
                 WHERE orden_id = ?2 AND conexion_clave = ?3 AND estado IN ('hecho', 'comprobado')",
                params![cuando, orden_id, k],
            )?;
        }
        for k in removed_keys {
            tx.execute(
                "UPDATE estado_extremo
                 SET estado = 'desmontar', cuando = ?1
                 WHERE orden_id = ?2 AND conexion_clave = ?3 AND estado IN ('hecho', 'comprobado')",
                params![cuando, orden_id, k],
            )?;
        }

        let json = serde_json::json!({
            "new_revision_id": new_revision_id,
            "modified": modified_keys.len(),
            "removed": removed_keys.len(),
        })
        .to_string();
        tx.execute(
            "INSERT INTO evento (orden_id, usuario_id, tipo, datos_json, cuando)
             VALUES (?1, ?2, 'orden.revision_aplicada', ?3, ?4)",
            params![orden_id, usuario_id, json, cuando],
        )?;
        tx.commit()?;
        drop(conn);

        self.get_order(orden_id)?
            .ok_or_else(|| DbError::Rule("orden no encontrada".into()))
    }

    pub fn add_comment(
        &self,
        orden_id: i64,
        objeto_clave: &str,
        usuario_id: i64,
        texto: &str,
    ) -> Result<CommentRow> {
        let cuando = now_unix();
        let conn = self.lock();
        conn.execute(
            "INSERT INTO comentario (orden_id, objeto_clave, usuario_id, texto, cuando, resuelto)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params![orden_id, objeto_clave, usuario_id, texto, cuando],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.log_event(
            Some(orden_id),
            Some(usuario_id),
            "comentario.creado",
            &serde_json::json!({ "comentario_id": id, "objeto_clave": objeto_clave }),
        )?;
        Ok(CommentRow {
            id,
            orden_id,
            objeto_clave: objeto_clave.to_owned(),
            usuario_id,
            texto: texto.to_owned(),
            cuando,
            resuelto: false,
        })
    }

    pub fn resolve_comment(&self, comment_id: i64, usuario_id: i64) -> Result<()> {
        let conn = self.lock();
        let orden_id: Option<i64> = conn
            .query_row(
                "SELECT orden_id FROM comentario WHERE id = ?1",
                params![comment_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(orden_id) = orden_id else {
            return Err(DbError::Rule("comentario no encontrado".into()));
        };
        conn.execute(
            "UPDATE comentario SET resuelto = 1 WHERE id = ?1",
            params![comment_id],
        )?;
        drop(conn);
        self.log_event(
            Some(orden_id),
            Some(usuario_id),
            "comentario.resuelto",
            &serde_json::json!({ "comentario_id": comment_id }),
        )?;
        Ok(())
    }

    pub fn list_comments(&self, orden_id: i64) -> Result<Vec<CommentRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, orden_id, objeto_clave, usuario_id, texto, cuando, resuelto
             FROM comentario WHERE orden_id = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![orden_id], |r| {
            Ok(CommentRow {
                id: r.get(0)?,
                orden_id: r.get(1)?,
                objeto_clave: r.get(2)?,
                usuario_id: r.get(3)?,
                texto: r.get(4)?,
                cuando: r.get(5)?,
                resuelto: r.get::<_, i64>(6)? != 0,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn list_order_events(&self, orden_id: i64, limit: usize) -> Result<Vec<EventRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, orden_id, usuario_id, tipo, datos_json, cuando
             FROM evento WHERE orden_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![orden_id, i64::try_from(limit).unwrap_or(200)],
            |r| {
                Ok(EventRow {
                    id: r.get(0)?,
                    orden_id: r.get(1)?,
                    usuario_id: r.get(2)?,
                    tipo: r.get(3)?,
                    datos_json: r.get(4)?,
                    cuando: r.get(5)?,
                })
            },
        )?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn order_operator_stats(&self, orden_id: i64) -> Result<Vec<OperatorStats>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT u.id, u.nombre, COUNT(e.id)
             FROM evento e
             JOIN usuario u ON u.id = e.usuario_id
             WHERE e.orden_id = ?1
             GROUP BY u.id, u.nombre
             ORDER BY COUNT(e.id) DESC",
        )?;
        let rows = stmt.query_map(params![orden_id], |r| {
            Ok(OperatorStats {
                usuario_id: r.get(0)?,
                nombre: r.get(1)?,
                cambios: usize::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn order_summary(&self, order: &OrderRow) -> Result<OrderSummary> {
        let conn = self.lock();
        let extremos_hechos: i64 = conn.query_row(
            "SELECT COUNT(*) FROM estado_extremo WHERE orden_id = ?1 AND estado IN ('hecho', 'comprobado')",
            params![order.id],
            |r| r.get(0),
        )?;
        let extremos_comprobados: i64 = conn.query_row(
            "SELECT COUNT(*) FROM estado_extremo WHERE orden_id = ?1 AND estado = 'comprobado'",
            params![order.id],
            |r| r.get(0),
        )?;
        let piezas_marcadas: i64 = conn.query_row(
            "SELECT COUNT(*) FROM estado_pieza WHERE orden_id = ?1 AND estado IN ('hecho', 'comprobado')",
            params![order.id],
            |r| r.get(0),
        )?;
        let comentarios_abiertos: i64 = conn.query_row(
            "SELECT COUNT(*) FROM comentario WHERE orden_id = ?1 AND resuelto = 0",
            params![order.id],
            |r| r.get(0),
        )?;
        let mut stmt =
            conn.prepare("SELECT cuando FROM evento WHERE orden_id = ?1 ORDER BY cuando ASC")?;
        let times: Vec<i64> = stmt
            .query_map(params![order.id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let ultima_actividad = times.last().copied().unwrap_or(order.creada_en);
        // Tiempo de trabajo: suma intervalos entre eventos de la misma sesión (<= 15 min).
        let mut tiempo_trabajo_seg = 0i64;
        for w in times.windows(2) {
            let gap = w[1] - w[0];
            if gap > 0 && gap <= 900 {
                tiempo_trabajo_seg += gap;
            }
        }
        Ok(OrderSummary {
            orden_id: order.id,
            revision_id: order.revision_id,
            espacio_instalacion: order.espacio_instalacion.clone(),
            creada_en: order.creada_en,
            ultima_actividad,
            tiempo_trabajo_seg,
            extremos_hechos: usize::try_from(extremos_hechos).unwrap_or(0),
            extremos_comprobados: usize::try_from(extremos_comprobados).unwrap_or(0),
            piezas_marcadas: usize::try_from(piezas_marcadas).unwrap_or(0),
            comentarios_abiertos: usize::try_from(comentarios_abiertos).unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncEventInput {
    pub client_event_id: String,
    pub orden_id: i64,
    pub conexion_clave: Option<String>,
    pub extremo: Option<WireEnd>,
    pub pieza_clave: Option<String>,
    pub estado: WireState,
    pub cuando: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncResult {
    pub applied: usize,
    pub skipped: usize,
}

impl Db {
    /// Aplica una tanda de eventos offline de forma idempotente por
    /// `client_event_id`, conservando la marca temporal original (`cuando`).
    pub fn apply_sync_events(
        &self,
        usuario_id: i64,
        events: &[SyncEventInput],
    ) -> Result<SyncResult> {
        let now = now_unix();
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut applied = 0usize;
        let mut skipped = 0usize;

        for ev in events {
            let exists: Option<String> = tx
                .query_row(
                    "SELECT client_event_id FROM sync_evento WHERE client_event_id = ?1",
                    params![ev.client_event_id],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                skipped += 1;
                continue;
            }
            if let (Some(clave), Some(ext)) = (&ev.conexion_clave, ev.extremo) {
                tx.execute(
                    "INSERT INTO estado_extremo (orden_id, conexion_clave, extremo, estado, usuario_id, cuando)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(orden_id, conexion_clave, extremo) DO UPDATE SET
                       estado = excluded.estado,
                       usuario_id = excluded.usuario_id,
                       cuando = excluded.cuando",
                    params![
                        ev.orden_id,
                        clave,
                        ext.as_str(),
                        ev.estado.as_str(),
                        usuario_id,
                        ev.cuando
                    ],
                )?;
                let data = serde_json::json!({
                    "conexion_clave": clave,
                    "extremo": ext.as_str(),
                    "estado": ev.estado.as_str(),
                    "offline": true,
                })
                .to_string();
                tx.execute(
                    "INSERT INTO evento (orden_id, usuario_id, tipo, datos_json, cuando)
                     VALUES (?1, ?2, 'cable.estado', ?3, ?4)",
                    params![ev.orden_id, usuario_id, data, ev.cuando],
                )?;
            } else if let Some(pieza) = &ev.pieza_clave {
                tx.execute(
                    "INSERT INTO estado_pieza (orden_id, pieza_clave, estado, usuario_id, cuando)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(orden_id, pieza_clave) DO UPDATE SET
                       estado = excluded.estado,
                       usuario_id = excluded.usuario_id,
                       cuando = excluded.cuando",
                    params![
                        ev.orden_id,
                        pieza,
                        ev.estado.as_str(),
                        usuario_id,
                        ev.cuando
                    ],
                )?;
                let data = serde_json::json!({
                    "pieza_clave": pieza,
                    "estado": ev.estado.as_str(),
                    "offline": true,
                })
                .to_string();
                tx.execute(
                    "INSERT INTO evento (orden_id, usuario_id, tipo, datos_json, cuando)
                     VALUES (?1, ?2, 'pieza.estado', ?3, ?4)",
                    params![ev.orden_id, usuario_id, data, ev.cuando],
                )?;
            }
            tx.execute(
                "INSERT INTO sync_evento (client_event_id, usuario_id, aplicado_en) VALUES (?1, ?2, ?3)",
                params![ev.client_event_id, usuario_id, now],
            )?;
            applied += 1;
        }
        tx.commit()?;
        Ok(SyncResult { applied, skipped })
    }
}
