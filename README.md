# Flumusic

Reproductor de música de código abierto para **Android 10+ (`minSdk 29`)** diseñado con énfasis en calidad de audio, bajo consumo y fluidez visual.

Versión actual: **`v0.1.0`** · Licencia: **GNU GPL-3.0**

---

## Arquitectura

Flumusic separa el procesamiento crítico, la interfaz gráfica y la integración con el sistema operativo en tres capas claras:

- **Núcleo en Rust (`crates/flumusic-core`)**: motor de reproducción y *buffer* *gapless*, decodificación pure-Rust con **Symphonia**, salida de audio nativa **AAudio** (baja latencia), cliente HTTP sobre `rustls` con *keep-alive* pooling y filtrado `ForceIpv4`, proveedores desacoplados (YouTube InnerTube y LRCLIB) y persistencia local en **SQLite (modo WAL)**.
- **Puente FFI (`crates/flumusic-ffi`)**: capa de exposición generada con **Flutter Rust Bridge (FRB)** que conecta de forma segura el núcleo Rust con Dart sin copias innecesarias ni bloqueos en el hilo de UI.
- **Interfaz Flutter (`app/lib`)**: diseño *Obsidian Glass* con paleta dinámica derivada de la portada del álbum en reproducción y letras sincronizadas fluidas estilo Apple Music (con soporte **Enhanced LRC** palabra a palabra).
- **Servicio nativo mínimo en Kotlin (`app/android`)**: `ForegroundService`, `MediaSession`, gestión de foco de audio y respuesta a eventos Bluetooth / desconexión de auriculares (`ACTION_AUDIO_BECOMING_NOISY`).

---

## Características principales (`v0.1.0`)

- Reproducción en *streaming* con decodificación pure-Rust (`Symphonia`) y salida **AAudio**.
- Cola de reproducción *gapless* con precarga, salto, *seek*, repetición y aleatorio.
- Búsqueda y resolución de audio mediante cascada resiliente de clientes YouTube InnerTube con renovación ante expiración (`403` / `StreamExpired`).
- Letras sincronizadas en vivo mediante **LRCLIB**, con desplazamiento suave y soporte **Enhanced LRC**.
- Biblioteca local persistente en **SQLite (WAL)**: pistas favoritas, historial y listas de reproducción.
- Interfaz adaptativa con **paleta dinámica** extraída de cada portada y soporte para los 4 estados de vista (carga, vacío, error y activo).
- Reproducción en segundo plano con notificación multimedia nativa, controles Bluetooth y foco de audio.
- Cero telemetría ni rastreadores; redacción estricta de credenciales, cookies, `visitorData` y URLs firmadas en logs.

---

## Descarga e instalación

Descarga los APKs firmados desde [GitHub Releases](https://github.com/Crhisxp/flumusic/releases):

| Archivo | Arquitectura | Dispositivos recomendados |
| --- | --- | --- |
| `flumusic-0.1.0-arm64-v8a.apk` | 64-bit (`arm64-v8a`) | **La mayoría de teléfonos Android modernos** (recomendado). |
| `flumusic-0.1.0-armeabi-v7a.apk` | 32-bit (`armeabi-v7a`) | Dispositivos Android más antiguos o de 32-bit. |
| `SHA256SUMS.txt` | Hashes SHA-256 | Verificación de integridad de los APKs descargados. |

### Verificar integridad (opcional, recomendado)

Tras descargar el APK correspondiente y `SHA256SUMS.txt` en la misma carpeta:

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
```

Todos los artefactos oficiales se compilan y firman exclusivamente en GitHub Actions mediante [`.github/workflows/release.yml`](.github/workflows/release.yml).

---

## Compilación local

### Requisitos previos

- **Rust** estable con targets Android:
  ```bash
  rustup target add aarch64-linux-android armv7-linux-androideabi
  ```
- **[`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk)**:
  ```bash
  cargo install cargo-ndk
  ```
- **Android SDK y NDK** (`ANDROID_HOME` y `ANDROID_NDK_HOME` configurados) con Java 17 (Temurin recomendado).
- **Flutter** estable (`>= 3.4.0` Dart SDK).

### Pasos

1. **Clonar el repositorio:**
   ```bash
   git clone https://github.com/Crhisxp/flumusic.git
   cd flumusic
   ```

2. **Compilar librerías nativas Rust (`.so`):**
   ```bash
   cargo ndk -t arm64-v8a -t armeabi-v7a \
     -o app/android/app/src/main/jniLibs \
     build --release -p flumusic-ffi
   ```

3. **Instalar dependencias y compilar el APK:**
   ```bash
   cd app
   flutter pub get
   flutter build apk --release --split-per-abi --target-platform android-arm64,android-arm
   ```
   Los APKs resultantes se generarán en `app/build/app/outputs/flutter-apk/`.

### Firma de release local (opcional)

Por defecto, en entorno local sin credenciales configuradas, Gradle usa la clave `debug` e imprime un aviso en consola (`[Flumusic] Release signing not configured; falling back to debug keystore for local build.`). En CI (`CI=true`), cualquier build release sin credenciales falla explícitamente.

Para firmar localmente un release, crea `app/android/key.properties` (archivo ignorado por Git):

```properties
storeFile=/ruta/absoluta/o/relativa/a/app-android/flumusic-release.jks
storePassword=TU_PASSWORD
keyAlias=tu_alias
keyPassword=TU_KEY_PASSWORD
```

También puedes proporcionar las variables de entorno `ANDROID_KEYSTORE_PATH`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` y `ANDROID_KEY_PASSWORD`.

### Verificaciones de calidad

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo llvm-cov --package flumusic-core --all-features --fail-under-lines 95
cd app && flutter analyze --fatal-infos && flutter test
```

---

## Estructura y documentación

```text
flumusic/
├── .github/workflows/          # Pipelines CI (ci.yml) y Release firmado (release.yml)
├── app/                        # Aplicación Flutter + servicio nativo mínimo Kotlin (app/android/)
├── crates/
│   ├── flumusic-core/          # Motor de audio, proveedores y dominio en Rust (cobertura >= 95%)
│   └── flumusic-ffi/           # Puente Flutter Rust Bridge sobre flumusic-core
├── docs/                       # Especificaciones normativas, grafo de dependencias y ADRs
├── CHANGELOG.md                # Registro de cambios (Keep a Changelog)
├── SECURITY.md                 # Política de seguridad y reporte de vulnerabilidades
└── LICENSE                     # GNU General Public License v3.0
```

Consulta la documentación arquitectónica completa en [`/docs`](docs/GRAPH.md):
- [docs/GRAPH.md](docs/GRAPH.md) — Grafo de dependencias (`GRAPH-00`).
- [docs/01-product-scope.md](docs/01-product-scope.md) — Alcance de producto y pantallas (`SPEC-PRODUCT-01`).
- [docs/02-domain-contract.md](docs/02-domain-contract.md) — Contrato de dominio Rust/FFI (`SPEC-CONTRACT-01`).
- [docs/03-ci-cd-and-quality.md](docs/03-ci-cd-and-quality.md) — CI/CD y puertas de calidad (`SPEC-CICD-01`).
- ADRs: [ADR-001](docs/adr/001-ui-stack-and-ffi.md), [ADR-002](docs/adr/002-audio-engine-gapless.md), [ADR-003](docs/adr/003-providers-and-sync.md), [ADR-004](docs/adr/004-distribution-and-licensing.md).

---

## Licencia

Distribuido bajo la licencia **GNU General Public License v3.0 (GPL-3.0)**. Consulta [LICENSE](LICENSE) para más detalles.
