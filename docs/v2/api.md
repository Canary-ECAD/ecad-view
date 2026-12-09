# API del servidor (`ecad-server`)

Todas las rutas viven bajo `/api`. La autenticación usa una cookie `HttpOnly`
(`ecad_session`) emitida en `/api/login`. Todas las peticiones que modifican
estado (`POST`, `PUT`, `PATCH`, `DELETE`, salvo `/api/login`) exigen la cabecera
`X-CSRF-Token` devuelta por `/api/login` o `/api/me`.

## Autenticación y usuarios

| Método | Ruta | Rol mínimo | Descripción |
| --- | --- | --- | --- |
| `GET` | `/api/health` | Público | Comprobación de vida (`{"ok": true}`). |
| `POST` | `/api/login` | Público | Cuerpo `{"nombre","clave"}`. Emite cookie y devuelve `{user, csrf_token}`. |
| `POST` | `/api/logout` | Autenticado | Cierra la sesión actual y borra la cookie. |
| `GET` | `/api/me` | Autenticado | Devuelve `{user, csrf_token}`. |
| `POST` | `/api/users` | `supervisor` | Crea un usuario (`{"nombre","clave","rol"}`). |

## Proyectos, revisiones y artefactos

| Método | Ruta | Rol mínimo | Descripción |
| --- | --- | --- | --- |
| `GET` | `/api/projects` | Autenticado | Lista proyectos. |
| `POST` | `/api/projects` | `oficina` | Crea proyecto (`{"numero","nombre","cliente"}`). |
| `GET` | `/api/projects/{id}/revisions` | Autenticado | Lista revisiones (`taller` solo ve `publicada`). |
| `POST` | `/api/projects/{id}/revisions` | `oficina` | Multipart con campo `file` (`.epdz`) y opcional `notas`. Devuelve `202` con `UploadJobRow`. |
| `GET` | `/api/jobs/{id}` | Autenticado | Estado y progreso (`0..100`) de una subida en segundo plano. |
| `POST` | `/api/revisions/{id}/publish` | `oficina` | Pasa una revisión a `publicada`. |
| `POST` | `/api/revisions/{id}/obsolete` | `oficina` | Pasa una revisión a `obsoleta`. |
| `GET` | `/api/revisions/{old_id}/diff/{new_id}` | Autenticado | Compara dos revisiones (cables y piezas). |
| `GET` | `/api/revisions/{id}/project` | Autenticado | `project.json` preprocesado de la revisión. |
| `GET` | `/api/revisions/{id}/devices` | Autenticado | Índice de dispositivos (`designation`, `part_number`, `e3d_key`, `svg_id`, `page`). |
| `GET` | `/api/revisions/{id}/pages/{n}` | Autenticado | SVG saneado de la página `n` (1-indexed). |
| `GET` | `/api/revisions/{id}/assets/{name}` | Autenticado | Imagen incrustada de una página de esquema. |
| `GET` | `/api/revisions/{id}/plates/{space}` | Autenticado | SVG frontal 2D generado por `ecad-front`. |

## Órdenes y auditoría

| Método | Ruta | Rol mínimo | Descripción |
| --- | --- | --- | --- |
| `GET` | `/api/orders` | Autenticado | Lista órdenes de fabricación (`taller` solo ve las de revisiones publicadas). |
| `POST` | `/api/orders` | `oficina` | Crea orden (`{"revision_id","espacio_instalacion"}`) sobre una revisión publicada. |
| `GET` | `/api/orders/{id}` | Autenticado | Detalle de una orden. |
| `POST` | `/api/orders/{id}/apply-revision` | `oficina` | Migra una orden a una nueva revisión publicada sin perder trabajo no afectado. |
| `GET` | `/api/orders/{id}/plate` | Autenticado | SVG frontal 2D de la placa correspondiente a la orden. |
| `GET` | `/api/orders/{id}/wire-paths` | Autenticado | Recorridos 2D proyectados por clave de conexión. |
| `GET` | `/api/orders/{id}/bom` | Autenticado | Lista de material agrupada (picking) con estado. |
| `GET` | `/api/orders/{id}/mounting` | Autenticado | Lista de montaje ordenada por placa, carril y X. |
| `GET` | `/api/orders/{id}/cuts` | Autenticado | Lista de corte de carriles DIN y canaletas. |
| `POST` | `/api/orders/{id}/parts/state` | Autenticado | Marca estado de pieza por `pieza_clave` o `gtin`. |
| `GET` | `/api/orders/{id}/parts/labels.csv` | Autenticado | Etiquetas de dispositivos y bornes en CSV. |
| `GET` | `/api/orders/{id}/drilling/{plate}` | Autenticado | Plano de mecanizado en SVG (`all` o placa concreta). |
| `GET` | `/api/orders/{id}/stl` | Autenticado | Descarga el STL binario del espacio de instalación. |
| `GET` | `/api/orders/{id}/wires` | Autenticado | Lista de conexiones con estado de `origen` y `destino`. |
| `POST` | `/api/orders/{id}/wires/state` | Autenticado | Actualiza estado (`conexion_clave`, `extremo`, `estado`), registra evento y emite SSE. |
| `GET` | `/api/orders/{id}/wires/labels.csv` | Autenticado | Exporta etiquetas de cable en CSV (`;`). |
| `GET` | `/api/orders/{id}/events/stream` | Autenticado | Stream SSE (`event: wire`) con cambios en vivo de la orden. |
| `GET` / `PUT` | `/api/prefs/{key}` | Autenticado | Preferencias JSON persistidas por usuario. |
| `GET` | `/api/events` | `oficina` | Últimos 200 eventos del registro inmutable. |
