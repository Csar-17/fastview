# FastView

Visor de imágenes instantáneo y ligero para Windows escrito en Rust.

## Estado actual

**Esqueleto inicial:** el repositorio contiene únicamente la estructura de carpetas, módulos vacíos y configuración base de Cargo y CI/CD. La lógica de decodificación, renderizado e interfaz todavía está pendiente de implementación.

## Compilación con Cargo

```powershell
# Verificación rápida
cargo check

# Compilación de desarrollo
cargo build

# Compilación optimizada (LTO, codegen-units = 1, strip)
cargo build --release
```

## Assets pendientes

La carpeta `assets/` contiene por ahora un marcador `.gitkeep`. Los recursos gráficos finales (`icon.ico`, `demo.gif`, capturas) se añadirán en iteraciones posteriores.
