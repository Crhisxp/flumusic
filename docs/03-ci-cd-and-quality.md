---
id: SPEC-CICD-01
title: Especificación de CI/CD, Calidad y Cierre de Hitos
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-001
  - ADR-002
  - ADR-003
  - ADR-004
  - SPEC-CONTRACT-01
impacts:
  - GRAPH-00
---

# SPEC-CICD-01: Especificación de CI/CD, Calidad y Cierre de Hitos

## 1. Resumen de entregables (R1)

Este documento especifica las puertas de calidad, automatización CI/CD y criterios de cierre de hitos de **Flumusic**:

1. Especificación exacta del workflow de Integración Continua (`.github/workflows/ci.yml`), incluyendo cobertura obligatoria `>= 95%` en `flumusic-core` con `cargo llvm-cov`.
2. Especificación exacta del workflow de Entrega Continua (`.github/workflows/release.yml`) para compilar, firmar y publicar APKs en **GitHub Releases** por tag semántico.
3. Convención de commits (*Conventional Commits*) y versionado semántico.
4. Definición formal de cierre de hitos con evidencia verificable (R10).

---

## 2. Criterios de calidad y automatización (R4)

- **Primer criterio**: Ningún cambio entra a `main` sin pasar formato, lints estrictos (`-D warnings`), auditoría de vulnerabilidades (`cargo audit`), cobertura `>= 95%` en `flumusic-core` y pruebas de contrato FFI/UI.
- **Segundo criterio**: Todo artefacto distribuido al usuario (APK firmado en GitHub Releases) debe ser construido exclusivamente en CI/CD desde un tag inmutable, nunca desde máquinas locales.
- **Tercer criterio**: Un hito solo se considera cerrado cuando existe evidencia objetiva y reproducible (salidas de comandos, reportes de cobertura, verificación criptográfica de firma APK).

---

## 3. Conventional Commits y estrategia de ramas

- Rama principal protegida: `main` (requiere PR y todos los checks de CI en verde).
- Formato obligatorio de mensajes de commit (**Conventional Commits 1.0.0**):
  - `<tipo>(<alcance>): <descripción breve en imperativo>`
  - Tipos permitidos: `feat`, `fix`, `docs`, `refactor`, `test`, `perf`, `ci`, `build`, `chore`.
  - Alcances recomendados: `core`, `audio`, `providers`, `ffi`, `android`, `ui`, `docs`, `ci`.
  - Ejemplo válido: `feat(audio): add lock-free ring buffer for gapless preload`.
- Versionado: **SemVer** (`vMAJOR.MINOR.PATCH`, por ejemplo `v1.0.0`). Solo tags que cumplan `^v[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.]+)?$` disparan el pipeline CD.

---

## 4. Workflow de Integración Continua (`.github/workflows/ci.yml`)

**Disparadores**: `pull_request` hacia `main` y `push` a `main`.  
**Runner base**: `ubuntu-latest`.

### 4.1 Jobs obligatorios

| Job | Comandos obligatorios | Condición de fallo |
| --- | --- | --- |
| `rust-lint-audit` | `cargo fmt --all -- --check`<br>`cargo clippy --workspace --all-targets -- -D warnings`<br>`cargo audit` | Cualquier diferencia de formato, cualquier warning de clippy (incluyendo lints `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` de `SPEC-CONTRACT-01`) o vulnerabilidad sin mitigación documentada. |
| `rust-coverage` | `cargo llvm-cov --package flumusic-core --all-features --fail-under-lines 95 --lcov --output-path lcov.info` | Cobertura de líneas en `flumusic-core` estrictamente menor a `95.0%` o cualquier test fallido. Publica `lcov.info` como artefacto de CI. |
| `ffi-contract-tests` | `cargo test --package flumusic-ffi`<br>Verificación de que los bindings generados por FRB no tienen *diff* pendiente (`git diff --exit-code`) `[verificar]` comando exacto de `flutter_rust_bridge_codegen` según versión adoptada. | Fallo en pruebas de *round-trip* de `SPEC-CONTRACT-01` o bindings desincronizados. |
| `flutter-ui-tests` | `flutter pub get`<br>`flutter analyze --fatal-infos`<br>`flutter test --coverage` | Cualquier advertencia de análisis estático o fallo en pruebas de los 4 estados obligatorios (`carga`, `vacío`, `error`, `activo`) definidos en `SPEC-PRODUCT-01`. |
| `android-debug-build` | Compilación de librerías nativas para `aarch64-linux-android` y `armeabi-v7a` vía `cargo-ndk` `[verificar]` versión NDK compatible con `minSdk 29`, seguida de `flutter build apk --debug`. | Error de enlazado JNI/FRB, error de Gradle o incompatibilidad con `minSdk 29` (`ADR-001`). |

---

## 5. Workflow de Entrega Continua (`.github/workflows/release.yml`)

**Disparador**: `push` de tag `v*.*.*`.

### 5.1 Secuencia de pasos

1. **Gate de calidad**: ejecuta el workflow completo de CI (`ci.yml`) antes de compilar artefactos de release.
2. **Compilación nativa Rust (`--release`)**:
   - Objetivos Android: `aarch64-linux-android` (arm64-v8a) y `armeabi-v7a` `[verificar]` soporte de símbolos de depuración separados (`strip`).
   - Verifica tamaño de binarios `.so` y ausencia de dependencias dinámicas prohibidas.
3. **Compilación y firma de APK**:
   - Decodificación efímera del keystore desde GitHub Secrets (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`) en directorio temporal eliminado al finalizar el job (`if: always()`).
   - `flutter build apk --release --split-per-abi` (genera `arm64-v8a` y `armeabi-v7a`) y `flutter build apk --release` (APK universal de respaldo).
   - Verificación criptográfica obligatoria: `apksigner verify --verbose --print-certs <apk>` para confirmar firma v2/v3 válida en Android 10+ (`ADR-004`).
4. **Integridad y publicación en GitHub Releases**:
   - Genera `SHA256SUMS.txt` con hashes de todos los APK.
   - Publica Release en GitHub adjuntando los APK firmados, `SHA256SUMS.txt`, notas de cambio generadas a partir de Conventional Commits y referencia a la licencia **GPL-3.0** (`ADR-004`).

---

## 6. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Cobertura `>= 95%` en `flumusic-core` garantiza alta confiabilidad del motor y dominio. | Tests frágiles o artificiales escritos solo para inflar porcentaje. | Exigir pruebas basadas en invariantes (`AudioQueue`, máquina de estados de `PlaybackState`, expiración de `StreamSource`) y revisión humana en PR. |
| `cargo audit` bloquea dependencias Rust vulnerables automáticamente. | Falsos positivos o avisos en crates transitivos sin parche inmediato bloquean merges urgentes. | Permitir lista de exclusión temporal en `audit.toml` solo con fecha de expiración (`<= 14 días`) y justificación técnica en PR. |
| Firma de APK en GitHub Actions elimina errores manuales y asegura trazabilidad. | Compromiso o pérdida del keystore en secretos de CI. | Mantener copia cifrada offline del keystore fuera de GitHub, usar *Environment Protection Rules* en `release` y rotar credenciales de acceso (`ADR-004`). |
| Compilación cruzada Rust + Flutter en cada PR detecta roturas Android temprano. | Tiempo de ejecución alto en runners gratuitos de GitHub Actions (`> 15 min` `[verificar]`). | Activar caché de Cargo (`Swatinem/rust-cache`), Gradle y pub-cache; ejecutar `android-debug-build` en paralelo a los tests unitarios. |

---

## 7. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-CI-01` | Cobertura de líneas en `flumusic-core` | `>= 95.0%` | Salida de `cargo llvm-cov --fail-under-lines 95` |
| `AC-CI-02` | Advertencias de compilación/lint (Rust + Dart) | `0` warnings | `cargo clippy -- -D warnings` y `flutter analyze --fatal-infos` |
| `AC-CI-03` | Vulnerabilidades críticas/altas sin mitigación | `0` advisories abiertos | `cargo audit` en CI |
| `AC-CI-04` | Verificación de firma de APK de release | `100%` de APKs publicados pasan `apksigner verify` (v2/v3) | Log del job `release` en GitHub Actions |
| `AC-CI-05` | Tiempo total de ejecución de CI en PR con caché caliente | `<= 12 min` `[verificar]` en `ubuntu-latest` | Métrica de duración en GitHub Actions |

---

## 8. Definición de cierre de hitos con evidencia (R10)

Ningún hito se declara cerrado sin adjuntar la evidencia exacta listada en la tabla:

| Hito | Alcance | Evidencia obligatoria de cierre |
| --- | --- | --- |
| **M0 — Especificación** | Estructura base + 8 documentos en `/docs` sin código de aplicación. | Árbol de archivos completo, frontmatter válido en todos los `/docs`, `0` enlaces rotos entre IDs en `GRAPH-00`, cumplimiento auditado de R1–R10. |
| **M1 — Dominio y Motor Audio** | `flumusic-core`: tipos de `SPEC-CONTRACT-01`, `AudioQueue`, máquina de estados y motor *gapless* (`ADR-002`). | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo audit`, `cargo llvm-cov --package flumusic-core --fail-under-lines 95` en verde; test automatizado de transición *gapless* `<= 5 ms`. |
| **M2 — Proveedores y Persistencia** | `AudioSourceProvider` (YouTube), `MetadataSyncProvider` (SQLite) y `LyricsProvider` (LRCLIB) (`ADR-003`). | Cobertura `>= 95%` en `flumusic-core` con mocks deterministas, pruebas de renovación ante `StreamExpired`, `cargo audit` limpio y pruebas de integración contra APIs reales marcadas `[verificar]` ejecutadas manualmente con log. |
| **M3 — Puente FFI y Módulo Android** | `flumusic-ffi` (FRB) + módulo mínimo Kotlin (`ForegroundService`, `MediaSession`, foco de audio, Bluetooth) (`ADR-001`, `ADR-002`). | Tests de contrato FFI en verde, compilación `flutter build apk --debug` para `minSdk 29`, prueba en dispositivo real de Doze mode (`>= 60 min`) y `ACTION_AUDIO_BECOMING_NOISY` (`<= 100 ms`) `[verificar]`. |
| **M4 — UI Flutter (Google Stitch)** | Implementación de `SCR-01` a `SCR-07` + `CMP-01` con tokens, *motion blur* y 4 estados obligatorios (`SPEC-PRODUCT-01`, `ADR-001`). | `flutter analyze --fatal-infos`, `flutter test` con >= 28 tests de los 4 estados, reporte de `dumpsys gfxinfo` (`>= 58 FPS` p95) y `dumpsys meminfo` (`<= 180 MB` primer plano / `<= 75 MB` segundo plano) `[verificar]`. |
| **M5 — Release v1.0.0** | Pipeline CD completo y publicación oficial de `v1.0.0`. | Tag `v1.0.0` ejecutando `release.yml` en verde, `apksigner verify` exitoso, `SHA256SUMS.txt` validado, instalación limpia del APK firmado en dispositivo Android 10+ y verificación de licencia GPL-3.0 visible (`ADR-004`). |
