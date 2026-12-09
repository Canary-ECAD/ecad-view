# ECAD View v2

Herramienta propia para el **taller de fabricación de cuadros eléctricos**,
escrita en **Rust** de punta a punta. Abre exportaciones `.epdz` de EPLAN en un
servidor interno de la empresa para cablear, montar, mecanizar, verificar y
seguir órdenes de fabricación sin nube ni dependencias externas.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://github.com/Canary-ECAD/ecad-view/actions/workflows/rust.yml/badge.svg)](https://github.com/Canary-ECAD/ecad-view/actions/workflows/rust.yml)

> **Aviso:** proyecto independiente sin afiliación ni soporte de EPLAN GmbH & Co. KG.
> La versión v1 (visor TypeScript/React solo cliente) queda archivada en la rama `v1`.

## Arquitectura del workspace

```text
crates/
  ecad-core/     Lectura de .epdz (7z), manifest.db, AML en streaming y E3D; conversor E3D -> STL
  ecad-front/    Proyección frontal 2D (E3D -> SVG) con cantos, designaciones y recorridos
  ecad-server/   Servidor Axum + SQLite + Leptos SSR: usuarios, revisiones, órdenes, SSE, PDF y sync offline
  ecad-ui/       Interfaz web en Leptos (SSR + WASM): visor, oficina, cableado, montaje y seguimiento
  ecad-cli/      CLI `ecad`: ls, extract, inspect [--json], e3d2stl
```

## Capacidades principales

- **Oficina técnica (`/oficina`)**: subida de `.epdz` con procesado en segundo plano, publicación de revisiones, comparación entre revisiones y migración transaccional de órdenes sin perder trabajo no afectado.
- **Lista de cableado 1080p (`/orden/:id`)**: estados por extremo (`origen`/`destino`), actualización en vivo por SSE, filtros, deshacer, etiquetas CSV y vista dividida con placa frontal 2D.
- **Montaje y material (`/orden/:id/montaje`)**: BOM agrupada con lector de códigos GTIN, orden de montaje por carril, lista de cortes, planos de taladros SVG y descarga STL.
- **Seguimiento (`/seguimiento`)**: avance por orden y operario, tiempo activo, comentarios resueltos e informe de cierre en PDF.
- **Trabajo sin red**: paquete offline por orden, Service Worker (`/sw.js`) y sincronización idempotente (`POST /api/sync`).

## Arranque rápido

Requiere Rust `1.100.0` (definido en `rust-toolchain.toml` con `wasm32-unknown-unknown`).

```bash
# Ejecutar tests del workspace
cargo test --workspace --locked

# CLI sobre el proyecto de ejemplo
cargo run -p ecad-cli -- inspect samples/ejemplo.epdz
cargo run -p ecad-cli -- e3d2stl samples/ejemplo.epdz -o /tmp/stl

# Servidor web (desarrollo con cargo-leptos)
cargo install cargo-leptos --locked
cargo leptos watch
```

## Documentación

- [Alcance y arquitectura v2](docs/v2/README.md)
- [Modelo de datos](docs/v2/modelo-datos.md)
- [API del servidor](docs/v2/api.md)
- [Guía de instalación, systemd, Windows y Docker](docs/v2/instalacion.md)
- [Decisiones técnicas](docs/v2/decisiones.md)
- [Showroom estático](showroom/index.html)
