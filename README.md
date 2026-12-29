# FastView

Visor de imágenes instantáneo y ligero para Windows escrito en Rust (`v0.3.0`).

## Uso en Windows

> **Nota sobre Windows SmartScreen:** los ejecutables de *Releases* no incluyen firma digital comercial, por lo que Windows puede mostrar una advertencia al abrirlos por primera vez (*Más información → Ejecutar de todas formas*). El código fuente completo está disponible en este repositorio si prefieres compilarlo tú mismo.

FastView abre PNG, JPEG, GIF, WebP y BMP. Arrastra una imagen a la ventana, pulsa **Abrir** o pasa la ruta como primer argumento.

```powershell
.\target\release\fastview.exe "C:\Fotos\Mi imagen.jpg"

# Abrir directamente en modo edición (en cualquier orden)
.\target\release\fastview.exe --edit "C:\Fotos\Mi imagen.jpg"
.\target\release\fastview.exe "C:\Fotos\Mi imagen.jpg" --edit
```

FastView respeta la orientación EXIF. En archivos GIF/WebP animados muestra inicialmente el primer fotograma con `0 ms` de CPU en reposo y permite reproducir o pausar bajo demanda con el botón de la barra de estado o `P` (decodificando en hilo secundario con presupuesto acotado de memoria). Si la imagen supera el límite de textura de la GPU, reduce solo la vista previa. Al copiar conserva la resolución completa y aplica el giro visible (o todas las ediciones activas en modo edición). El archivo original queda intacto.

La navegación recorre las imágenes de la misma carpeta ordenadas por **Nombre (natural)** o **Fecha de modificación (más recientes primero)**, conservando la selección actual al cambiar de orden, con precarga de las dos vecinas (presupuesto conjunto de 128 MiB).

El renderer es **`glow`** (OpenGL directo a través de `eframe`), seleccionado tras medir menor tamaño de binario y menor consumo de memoria que `wgpu`, manteniendo `0 ms` de CPU en reposo para imágenes estáticas y animaciones pausadas.

## Modo portable, configuración opcional y visor predeterminado

Por defecto FastView funciona en **modo portable limpio**: no escribe en el registro de Windows ni crea archivos de configuración al iniciarse.

Solo si modificas alguna de estas preferencias (`alpha_grid`, `show_toolbar`, `sort_mode`, `last_annotation_color`, `last_stroke_size`), se guarda un archivo TOML minimalista de forma atómica:

- Si existe un archivo llamado `portable` junto a `fastview.exe`, guarda en `./config.toml` junto al ejecutable.
- En caso contrario, guarda en `%APPDATA%\fastview\config.toml`.

Si deseas agrupar `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp` y `.bmp` bajo **fastview** en *Aplicaciones predeterminadas* de Windows:

1. Copia `fastview.exe` a una carpeta fija (por ejemplo `C:\Apps\fastview\` o `E:\Apps\fastview\`) para que los accesos no dependan de `target\release\`.
2. En el menú **Más** (`⋯`), elige **Establecer como visor predeterminado...** y confirma **Registrar y abrir Configuración** (también disponible por línea de comandos con `fastview.exe --register`).
3. El registro escribe únicamente en `HKCU` (sin permisos de administrador) y abre la configuración de Windows para que elijas **fastview** en las extensiones que prefieras.

Para volver al estado portable limpio, usa **Quitar registro de Windows** en el menú **Más** o ejecuta `fastview.exe --unregister`.

## Protección de Papelera (Windows)

Al pulsar `Supr` o elegir **Mover a la Papelera**, FastView valida previamente el volumen y su configuración (`BitBucket\Volume\{GUID}\NukeOnDelete`, `MaxCapacity` y políticas de Explorador) para impedir la eliminación permanente silenciosa si el archivo supera la cuota máxima o si la Papelera está desactivada en esa unidad. Además, invoca `SHFileOperationW` con `FOF_WANTNUKEWARNING` sin `FOF_NOERRORUI` ni recurrir jamás a `std::fs::remove_file`.

## Modo edición

Pulsa **Editar**, `E` o lanza con `--edit` para abrir el panel inferior de edición (100 % offline y basado en una pila ligera de operaciones):

- **Zoom y paneo en edición:** rueda del ratón o `Ctrl + rueda` (y `+` / `-` / `0` / `1`) para hacer zoom, y botón central o `Espacio + arrastrar` para desplazar manteniendo coordenadas exactas sobre los píxeles reales.
- **Recorte y aspecto:** recorte interactivo con proporciones `Libre`, `Original`, `1:1`, `16:9`, `9:16`, `4:3`, `3:4`, `3:2`, `2:3` y desplegable `Más` (`4:5`, `2:1`, `16:10`).
- **Transformar:** rotación de 90°, volteo horizontal/vertical y control de **Enderezar** (`-45°` a `+45°` con interpolación bilineal y fondo transparente en PNG/WebP u oscuro en JPG/BMP).
- **Anotar:** `Rectángulo`, `Flecha` y `Pixelar` (promedio rápido por bloques), con 5 colores rápidos y 3 grosores/tamaños de bloque.
- **Copiar resultado:** `Ctrl+C` dentro del modo edición copia al portapapeles la imagen con las ediciones aplicadas.
- **Guardado atómico:** `Guardar` (`Ctrl+S`) solicita confirmación y escribe mediante archivo temporal antes de reemplazar; `Guardar como...` (`Ctrl+Shift+S`) permite exportar a PNG, JPEG (calidad 92), WebP sin pérdida o BMP. Si hay cambios sin guardar al salir, cambiar de imagen o cerrar la ventana, FastView pregunta si deseas guardar, descartar o seguir editando.

## Controles

| Acción | Teclas o ratón |
|---|---|
| Abrir | `Ctrl+O` |
| Anterior o siguiente | `←` / `Backspace` / `PageUp` o `→` / `Espacio` / `PageDown` |
| Reproducir o pausar GIF/WebP animado | `P` o botón en barra de estado |
| Ordenar por nombre o fecha reciente | Botón junto a flechas, menú `⋯` o menú contextual |
| Zoom en el cursor | Rueda, `Ctrl+Rueda`, `+` o `-` |
| Desplazar | Arrastrar la imagen (en edición: botón central o `Espacio` + arrastrar) |
| Ajustar a ventana o ver a 1:1 | `0` o `1` |
| Girar a la derecha o izquierda | `R` o `Shift+R` |
| Entrar o salir de edición | `E` / `Esc` |
| Deshacer o rehacer (edición) | `Ctrl+Z` / `Ctrl+Y` o `Ctrl+Shift+Z` |
| Guardar o Guardar como (edición) | `Ctrl+S` / `Ctrl+Shift+S` |
| Copiar imagen (original o editada) / ruta | `Ctrl+C` / `Ctrl+Shift+C` |
| Mover imagen a la Papelera | `Supr` |
| Mostrar u ocultar la barra superior | `T` |
| Alternar cuadrícula de transparencia | `G` |
| Alternar pantalla completa | `F11` |
| Salir de edición, pantalla completa o cerrar | `Esc` |

## Compilación con Cargo

```powershell
# Verificación local
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# Compilación optimizada (LTO, codegen-units = 1, strip)
cargo build --release
```

## Assets pendientes

La carpeta `assets/` contiene por ahora `icon.ico` y un marcador `.gitkeep`. Los recursos gráficos adicionales (`demo.gif`, capturas) se añadirán en iteraciones posteriores.

## Otras herramientas de la suite

- [`fastshot`](https://github.com/Csar-17/fastshot) — capturas nativas Win32 con *Pin to screen*.
- [`cleanboot`](https://github.com/Csar-17/cleanboot) — gestor reversible de inicio, tareas y servicios.
- [`linkpull`](https://github.com/Csar-17/linkpull) — descargador de vídeo/audio sobre `yt-dlp` y `ffmpeg`.
- [`logpeek`](https://github.com/Csar-17/logpeek) — visor de logs pesados *(en pausa en `v0.1.0`)*.
