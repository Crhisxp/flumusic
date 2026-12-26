# Changelog

Todos los cambios relevantes de **Flumusic** se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y este proyecto utiliza [Versionado Semántico](https://semver.org/lang/es/).

## [0.1.0] - 2026-12-26

Primera versión pública funcional de Flumusic para Android 10+ (`minSdk 29`).

### Añadido

- **Motor de audio en Rust (`flumusic-core`)**:
  - Decodificación pure-Rust mediante **Symphonia** con lector HTTP por rangos (`StreamReader`) y recuperación ante respuestas `403`.
  - Salida de audio nativa de baja latencia mediante **AAudio** (backend Android).
  - Cola de reproducción *gapless* con precarga, control de estado, *seek*, repetición y aleatorio.
  - Cliente HTTP sobre `rustls` con *keep-alive* pooling, filtrado `ForceIpv4` y redacción automática de URLs firmadas.
- **Proveedores y persistencia local**:
  - Resolución y búsqueda de pistas mediante cascada resiliente de clientes YouTube InnerTube (incluyendo prioridad `VISIONOS`).
  - Obtención de letras sincronizadas desde **LRCLIB** con soporte para formato **Enhanced LRC** (sincronización palabra a palabra).
  - Base de datos local **SQLite (modo WAL)** para biblioteca, favoritos, historial y listas de reproducción.
- **Puente FFI y servicio nativo Android**:
  - Exposición tipada y segura de `flumusic-core` hacia Dart mediante **Flutter Rust Bridge (FRB)** (`flumusic-ffi`).
  - Servicio nativo mínimo en **Kotlin** con `ForegroundService`, `MediaSession`, foco de audio y manejo de eventos Bluetooth / `ACTION_AUDIO_BECOMING_NOISY`.
- **Interfaz Flutter (*Obsidian Glass*)**:
  - Pantallas principales (`Home`, `Search`, `Library`, `Now Playing`, `Synced Lyrics`, `Up Next Queue`, `Settings`), mini-reproductor flotante (`CMP-01`) y hoja de acciones de pista.
  - Paleta cromática dinámica extraída automáticamente de la portada del álbum.
  - Letras sincronizadas fluidas estilo Apple Music con resaltado progresivo.
  - Formato claro de errores de reproducción y soporte para los 4 estados de interfaz (carga, vacío, error y activo).
- **Calidad, seguridad y release**:
  - Cobertura de líneas `>= 95%` en `flumusic-core` verificada con `cargo llvm-cov`.
  - Configuración segura de firma release en Android (`key.properties` local o variables de entorno en CI, con bloqueo explícito de firma `debug` en CI para tareas release).
  - Workflows de GitHub Actions: `ci.yml` (`cargo fmt`, `clippy`, `cargo audit`, `cargo test --workspace`, cobertura Rust, `flutter analyze --fatal-infos`, `flutter test`, build debug Android) y `release.yml` (APKs release `split-per-abi` para `arm64-v8a` y `armeabi-v7a`, verificación de firma con `apksigner`, `SHA256SUMS.txt` y publicación en GitHub Releases).
  - Documentación pública (`README.md`, `CHANGELOG.md`, `SECURITY.md`).

[0.1.0]: https://github.com/Crhisxp/flumusic/releases/tag/v0.1.0
