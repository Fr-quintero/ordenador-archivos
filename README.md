# Ordenador de Archivos

Aplicación nativa para Windows (Rust + `egui`) que organiza de forma segura, auditable y reversible las carpetas **Descargas** y **Documentos**, además de ofrecer vigilancia en tiempo real para descargas nuevas.

## Características de seguridad y funcionamiento

- **Simulación primero (`--modo simular`)**: la vista previa lista los movimientos planeados sin tocar archivos en disco.
- **Confirmación explícita en CLI (`--si`)**: ningún movimiento real ni reversión en disco se ejecuta sin `--target` y `--si` cuando se invoca por línea de comandos.
- **Movimientos atómicos sin sobrescritura**: usa `MoveFileExW` sin reemplazo y sufi­jos automáticos (`_v2`, `_v3`, …). En copias entre volúmenes verifica tamaño exacto y hash MD5 antes de borrar el origen, bloqueando carpetas con *reparse points* (junctions/symlinks).
- **Cuarentena reversible en lugar de borrado**: archivos temporales/basura elegibles se trasladan a `.ordenador/cuarentena/YYYY-MM-DD/` tras superar la antigüedad configurada (`antiguedad_basura_minutos`).
- **Bitácora CSV incremental y reversión verificada**: registra tamaño y MD5 antes de mover y valida confinamiento dentro de la raíz, tamaño e integridad al revertir. Para bitácoras legacy sin hash se requiere confirmación explícita (`--confirmar-sin-hash`).
- **Detección de duplicados verificada byte a byte**: tamaño + MD5 + comparación secuencial de contenido antes de mover copias exactas a `_Duplicados_exactos`.
- **Vigilancia en 2 pasadas (`--modo vigilar`)**: espera a que tamaño y fecha de modificación permanezcan estables durante `vigilar_debounce_seg` y a que el archivo no esté bloqueado ni con extensión temporal (`.crdownload`, `.part`, `.tmp`).

## Requisitos y compilación (Windows)

- Rust toolchain estable (1.80+ recomendada).

```powershell
cargo test
cargo clippy -- -D warnings
cargo build --release
```

El ejecutable queda en `target\release\ordenador-archivos.exe`. Si se ejecuta sin argumentos, abre la interfaz gráfica.

## Uso por línea de comandos (CLI)

Prueba siempre primero en modo simulación sobre una carpeta de prueba:

```powershell
# 1. Simular ordenación de Descargas (solo lectura, no mueve archivos)
.\ordenador-archivos.exe --target descargas --modo simular --root "C:\Ruta\De\Prueba"

# 2. Ordenar Descargas aplicando cambios (requiere --si)
.\ordenador-archivos.exe --target descargas --modo ordenar --si --root "C:\Ruta\De\Prueba"

# 3. Revertir la última bitácora registrada
.\ordenador-archivos.exe --target descargas --modo revertir --si --root "C:\Ruta\De\Prueba"

# 4. Simular organización de Documentos
.\ordenador-archivos.exe --target documentos --modo simular --root "C:\Ruta\Documentos\Prueba"

# 5. Vigilar una carpeta en tiempo real
.\ordenador-archivos.exe --target descargas --modo vigilar --si --root "C:\Ruta\De\Prueba"
```

Opciones útiles:
- `--sin-drive`: evita pausar/reabrir Google Drive durante la ejecución.
- `--notificar`: muestra notificación toast al finalizar (pensado para tareas programadas).
- `--config <ruta>`: ruta alternativa a `config.json`.
- `--confirmar-sin-hash`: autoriza revertir filas de bitácoras legacy que no tienen hash MD5.

## Configuración personalizada (`config.json`)

La aplicación lee su configuración desde:

```text
%LOCALAPPDATA%\OrdenadorArchivos\config.json
```

Si ese archivo no existe, usa la taxonomía genérica integrada. Puedes partir de [`config.example.json`](config.example.json), copiarlo a esa ruta y adaptarlo con tus carpetas protegidas (`no_tocar`), categorías (`categorias`), mapeos fijos (`plan_fijo`) y expresiones regulares (`reglas_nombre`). Si `config.json` tiene sintaxis inválida, regex rota o rutas fuera de la raíz, la aplicación bloquea las acciones y muestra el error en lugar de aplicar reglas por defecto silenciosamente.

## Licencia

Este repositorio no incluye actualmente un archivo `LICENSE`. Mientras el autor no seleccione y agregue una licencia explícita, todos los derechos quedan reservados.
