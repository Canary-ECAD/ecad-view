# Guía de instalación, actualización y copias de seguridad (v2)

## Requisitos

- Red local de la empresa (sin acceso a Internet necesario en tiempo de ejecución).
- Binario `ecad-server` + carpeta `site/` (o imagen Docker).

## Instalación en Windows (servicio)

1. Copia `ecad-server.exe` y la carpeta `site/` a `C:\Program Files\ECADView\`.
2. Abre PowerShell como Administrador y ejecuta:
   ```powershell
   .\deploy\install-windows.ps1
   ```
3. Crea el primer usuario supervisor:
   ```powershell
   & "C:\Program Files\ECADView\ecad-server.exe" --config "C:\Program Files\ECADView\ecad.toml" create-admin --user admin --password TU_CLAVE --role supervisor
   ```
4. Abre `http://localhost:3000/login` en el navegador.

## Instalación en Linux (systemd)

1. Copia `ecad-server` a `/usr/local/bin/ecad-server` y `site/` a `/opt/ecad-view/site/`.
2. Copia `ecad.toml.example` a `/etc/ecad/ecad.toml` y ajusta `data_dir`.
3. Instala la unidad [`deploy/ecad-server.service`](../../deploy/ecad-server.service):
   ```bash
   sudo cp deploy/ecad-server.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now ecad-server
   ```

## Instalación con Docker

```bash
docker build -t ecad-view:v2 .
docker run -d --name ecad-server -p 3000:3000 -v ecad_data:/data ecad-view:v2
docker exec -it ecad-server ecad-server --config /app/ecad.toml create-admin --user admin --password TU_CLAVE --role supervisor
```

## Copias de seguridad y actualización

- Copia en caliente de `ecad.db` sin detener el servicio:
  ```bash
  ecad-server --config /etc/ecad/ecad.toml backup /backups/ecad-$(date +%F).db
  ```
- Además de `ecad.db`, respalda la carpeta `revisions/` dentro de `data_dir` (contiene los `.epdz` originales).
- Las migraciones de SQLite se aplican automáticamente al arrancar la nueva versión de `ecad-server`.
