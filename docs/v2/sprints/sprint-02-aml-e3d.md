# Sprint 2: AML y E3D

**Objetivo:** leer el AutomationML (piezas, montaje, fabricante) y el E3D, y
tener el conversor E3D → STL.

## Entregables

- Lector AML en streaming: artículos, posiciones (`Frame`), superficies de
  montaje, dimensiones, taladros, puntos de fijación, conectores, textos
  multilingües. Enlazado con las funciones del manifest.
- Lector E3D v1–v4 en Rust (`ecad_core::e3d`).
- `ecad-cli e3d2stl <entrada.e3d|.epdz> [--pieza <id>] [-o salida.stl]`:
  STL binario por pieza o por espacio de instalación, en milímetros.
- Proyección frontal mínima en `ecad-front`: siluetas de las piezas de una placa
  vistas de frente, exportadas a SVG (se completa en el sprint 5).

## Tareas

- [x] Portar `aml.ts` a `quick-xml` sin cargar el fichero entero (31 MB).
- [x] Extraer `Part number`, fabricante, `GTIN`, peso, descripción, enlace a ficha.
- [x] Extraer posición y superficie de montaje; calcular la placa a la que
      pertenece cada pieza.
- [x] Extraer taladros (`Hole, diameter`) y puntos de fijación.
- [x] Portar `reader.ts` (E3D) y comparar resultados con la v1 en los 7 E3D del ejemplo.
- [x] Aplicar lo observado en `docs/formats.md` ("Observed semantics"):
  - [x] Tratar `viewTransform` como cámara inicial; no aplicarlo a la geometría.
  - [x] Guardar `viewParams` y `Elements.center` en bruto, sin darles significado.
  - [x] Clasificar piezas por `typeId` (cable, dispositivo, canaleta, carril,
        embarrado, superficie de montaje, desconocido) y enlazarlas con el
        manifest por `typeId/objectId`.
  - [x] Calcular normales en las mallas que no las traen.
  - [x] Límites de tamaño en arrays y buffers (un archivo corrupto no puede
        agotar la memoria).
- [x] Identificar los `typeId` 176, 185, 187 y 238 cruzándolos con el AML.
- [ ] Conseguir un E3D de versión > 4 (EPLAN 2025/2026) y documentarlo
      analizando el archivo.
- [x] El conversor STL exporta por defecto solo piezas físicas (sin superficies
      de montaje ni piezas sin identificar), con opción de incluirlas.
- [x] Escritor STL binario aplicando las transformaciones de cada pieza; normales
      recalculadas; eje Z hacia arriba.
- [x] Tests: el STL generado abre en un visor estándar y sus dimensiones coinciden
      con las del AML.

## Criterios de aceptación

- Leer el AML del ejemplo usa menos de 200 MB de memoria y tarda menos de 5 s.
- Cada pieza con artículo en el AML queda enlazada a su dispositivo del manifest.
- `e3d2stl` genera un STL válido de cada espacio de instalación del ejemplo.

## Dependencias

Sprint 1.
