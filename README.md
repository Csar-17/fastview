# FastView

Visor de imágenes instantáneo y ligero para Windows escrito en Rust.

## Uso en Windows

FastView abre PNG, JPEG, GIF, WebP y BMP. Arrastra una imagen a la ventana, pulsa **Abrir** o pasa la ruta como primer argumento.

```powershell
.\target\release\fastview.exe "C:\Fotos\Mi imagen.jpg"
```

FastView respeta la orientación EXIF. En archivos animados muestra el primer fotograma. Si la imagen supera el límite de textura de la GPU, reduce solo la vista previa. Al copiar conserva la resolución completa y aplica el giro visible. El archivo original queda intacto.

Las flechas recorren en orden natural las imágenes de la misma carpeta y vuelven al inicio después de la última. El visor precarga las dos vecinas con un presupuesto conjunto de 128 MiB. No vigila carpetas ni guarda preferencias entre sesiones.

El renderer es el predeterminado de eframe (wgpu). En Windows se prioriza OpenGL si está disponible para reducir el uso de CPU en reposo. Si defines `WGPU_BACKEND` antes de iniciar el visor, wgpu respeta esa selección.

## Modo portable y visor predeterminado (opcional)

Por defecto FastView funciona en **modo portable**: no escribe en el registro de Windows al iniciarse ni al abrir imágenes.

Si deseas agrupar `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp` y `.bmp` bajo **fastview** en *Aplicaciones predeterminadas* de Windows:

1. Copia `fastview.exe` a una carpeta fija (por ejemplo `C:\Apps\fastview\` o `E:\Apps\fastview\`) para que los accesos no dependan de `target\release\`.
2. En el menú **Más** (`⋯`), elige **Establecer como visor predeterminado...** y confirma **Registrar y abrir Configuración** (también disponible por línea de comandos con `fastview.exe --register`).
3. El registro escribe únicamente en `HKCU` (sin permisos de administrador) y abre la configuración de Windows para que elijas **fastview** en las extensiones que prefieras.

Para volver al estado portable limpio, usa **Quitar registro de Windows** en el menú **Más** o ejecuta `fastview.exe --unregister`.

## Modo edición (v0.2.0)

Pulsa **Editar** o `E` para abrir el panel inferior de edición sin salir del visor (100 % offline y basado en una pila ligera de operaciones):

- **Recorte y aspecto:** recorte interactivo con proporciones `Libre`, `Original`, `1:1`, `16:9`, `9:16`, `4:3`, `3:4`, `3:2`, `2:3` y desplegable `Más` (`4:5`, `2:1`, `16:10`).
- **Transformar:** rotación de 90°, volteo horizontal/vertical y control de **Enderezar** (`-45°` a `+45°` con interpolación bilineal y fondo transparente en PNG/WebP u oscuro en JPG/BMP).
- **Anotar:** `Rectángulo`, `Flecha` y `Pixelar` (promedio rápido por bloques), con 5 colores rápidos y 3 grosores/tamaños de bloque.
- **Guardado atómico:** `Guardar` (`Ctrl+S`) solicita confirmación y escribe mediante archivo temporal antes de reemplazar; `Guardar como...` (`Ctrl+Shift+S`) permite exportar a PNG, JPEG (calidad 92), WebP sin pérdida o BMP. Si hay cambios sin guardar al salir, cambiar de imagen o cerrar la ventana, FastView pregunta si deseas guardar, descartar o seguir editando.

## Controles

| Acción | Teclas o ratón |
|---|---|
| Abrir | `Ctrl+O` |
| Anterior o siguiente | `←` o `→` |
| Zoom en el cursor | Rueda, `+` o `-` |
| Desplazar | Arrastrar la imagen (en edición: botón central o `Espacio` + arrastrar) |
| Ajustar a ventana o ver a 1:1 | `0` o `1` |
| Girar a la derecha o izquierda | `R` o `Shift+R` |
| Entrar o salir de edición | `E` / `Esc` |
| Deshacer o rehacer (edición) | `Ctrl+Z` / `Ctrl+Y` o `Ctrl+Shift+Z` |
| Guardar o Guardar como (edición) | `Ctrl+S` / `Ctrl+Shift+S` |
| Copiar imagen o ruta | `Ctrl+C` o `Ctrl+Shift+C` |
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

La carpeta `assets/` contiene por ahora un marcador `.gitkeep`. Los recursos gráficos finales (`icon.ico`, `demo.gif`, capturas) se añadirán en iteraciones posteriores.
