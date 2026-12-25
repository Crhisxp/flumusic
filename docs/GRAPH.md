---
id: GRAPH-00
title: Grafo de Dependencias, Matriz de Lectura Mínima y Orden de Implementación
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-001
  - ADR-002
  - ADR-003
  - ADR-004
  - SPEC-CONTRACT-01
  - SPEC-CICD-01
impacts: []
---

# GRAPH-00: Grafo de Dependencias, Matriz de Lectura Mínima y Orden de Implementación

## 1. Resumen de entregables (R1)

Este documento es el punto de entrada de orquestación (**Neon**) para el repositorio **Flumusic**:

1. Inventario exacto de los 8 nodos normativos en `/docs` con sus relaciones `depends_on` e `impacts`.
2. Grafo dirigido acíclico (DAG) en formato **Mermaid** de todas las dependencias documentales.
3. Matriz de lectura mínima estricta para agentes implementadores (**Hydrogen** / **Helium**) por módulo.
4. Orden secuencial de implementación por módulos alineado con los hitos `M0`–`M5` de `SPEC-CICD-01`.
5. Reglas de verificación de integridad del grafo (R7, R9, R10).

---

## 2. Criterios de orquestación multi-agente (R4)

- **Primer criterio**: Contexto mínimo suficiente — los agentes implementadores (`Hydrogen` / `Helium`) nunca leen todo `/docs`; reciben exclusivamente los nodos listados en la matriz de la Sección 5 para el módulo asignado.
- **Segundo criterio**: Consistencia bidireccional — si el nodo `B` declara `depends_on: [A]`, entonces el nodo `A` debe declarar `B` en `impacts`. Ningún documento puede referenciar un ID inexistente.
- **Tercer criterio**: Orden de ejecución guiado por el DAG — ningún módulo dependiente inicia código antes de que el hito previo cumpla sus criterios de cierre con evidencia (`SPEC-CICD-01`).

---

## 3. Catálogo de nodos normativos

| ID | Ruta relativa | Estado | `depends_on` | `impacts` |
| --- | --- | --- | --- | --- |
| `GRAPH-00` | `docs/GRAPH.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-001`, `ADR-002`, `ADR-003`, `ADR-004`, `SPEC-CONTRACT-01`, `SPEC-CICD-01` | *(ninguno — índice raíz)* |
| `SPEC-PRODUCT-01` | `docs/01-product-scope.md` | `approved` | *(ninguno)* | `ADR-001`, `ADR-002`, `ADR-003`, `ADR-004`, `SPEC-CONTRACT-01`, `SPEC-CICD-01`, `GRAPH-00` |
| `ADR-001` | `docs/adr/001-ui-stack-and-ffi.md` | `approved` | `SPEC-PRODUCT-01` | `ADR-002`, `SPEC-CONTRACT-01`, `SPEC-CICD-01`, `GRAPH-00` |
| `ADR-002` | `docs/adr/002-audio-engine-gapless.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-001` | `ADR-003`, `SPEC-CONTRACT-01`, `SPEC-CICD-01`, `GRAPH-00` |
| `ADR-003` | `docs/adr/003-providers-and-sync.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-002` | `ADR-004`, `SPEC-CONTRACT-01`, `SPEC-CICD-01`, `GRAPH-00` |
| `ADR-004` | `docs/adr/004-distribution-and-licensing.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-003` | `SPEC-CICD-01`, `GRAPH-00` |
| `SPEC-CONTRACT-01` | `docs/02-domain-contract.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-001`, `ADR-002`, `ADR-003` | `SPEC-CICD-01`, `GRAPH-00` |
| `SPEC-CICD-01` | `docs/03-ci-cd-and-quality.md` | `approved` | `SPEC-PRODUCT-01`, `ADR-001`, `ADR-002`, `ADR-003`, `ADR-004`, `SPEC-CONTRACT-01` | `GRAPH-00` |

---

## 4. Grafo de dependencias (Mermaid)

```mermaid
flowchart TD
    PROD["SPEC-PRODUCT-01: Alcance v1 y Pantallas Stitch"]
    ADR1["ADR-001: Flutter + FRB + Kotlin minimo"]
    ADR2["ADR-002: Motor Audio Rust y Gapless"]
    ADR3["ADR-003: Proveedores y Sincronizacion"]
    ADR4["ADR-004: GPL-3.0 y GitHub Releases"]
    CONT["SPEC-CONTRACT-01: Contrato Dominio Rust/FFI"]
    CICD["SPEC-CICD-01: CI/CD, Cobertura >= 95% y R10"]
    GRAPH["GRAPH-00: Orquestacion y Lectura Minima"]

    PROD --> ADR1
    PROD --> ADR2
    PROD --> ADR3
    PROD --> ADR4
    PROD --> CONT
    PROD --> CICD

    ADR1 --> ADR2
    ADR1 --> CONT
    ADR1 --> CICD

    ADR2 --> ADR3
    ADR2 --> CONT
    ADR2 --> CICD

    ADR3 --> ADR4
    ADR3 --> CONT
    ADR3 --> CICD

    ADR4 --> CICD

    CONT --> CICD

    PROD --> GRAPH
    ADR1 --> GRAPH
    ADR2 --> GRAPH
    ADR3 --> GRAPH
    ADR4 --> GRAPH
    CONT --> GRAPH
    CICD --> GRAPH
```

---

## 5. Matriz de lectura mínima para `Hydrogen` / `Helium`

Al delegar una tarea de implementación, **Neon** entrega al agente ejecutor únicamente los nodos indicados en la columna **Nodos obligatorios**:

| Módulo / Tarea | Ruta de destino | Nodos obligatorios para el agente | Hito (`SPEC-CICD-01`) |
| --- | --- | --- | --- |
| 1. Dominio y cola (`Track`, `AudioQueue`, `PlaybackState`, `PlaybackError`) | `crates/flumusic-core/src/domain/` | `SPEC-CONTRACT-01`, `SPEC-CICD-01` | `M1` |
| 2. Motor de audio *gapless*, *ring buffer* y `DspProcessor` | `crates/flumusic-core/src/audio/` | `SPEC-CONTRACT-01`, `ADR-002`, `SPEC-CICD-01` | `M1` |
| 3. `MetadataSyncProvider` (SQLite local WAL) | `crates/flumusic-core/src/storage/` | `SPEC-CONTRACT-01`, `ADR-003`, `SPEC-CICD-01` | `M2` |
| 4. `AudioSourceProvider` (YouTube + expiración/reintentos) | `crates/flumusic-core/src/providers/youtube/` | `SPEC-CONTRACT-01`, `ADR-003`, `SPEC-CICD-01` | `M2` |
| 5. `LyricsProvider` (LRCLIB + parser LRC + caché) | `crates/flumusic-core/src/providers/lyrics/` | `SPEC-CONTRACT-01`, `ADR-003`, `SPEC-CICD-01` | `M2` |
| 6. Capa FFI con Flutter Rust Bridge (`flumusic-ffi`) | `crates/flumusic-ffi/` | `SPEC-CONTRACT-01`, `ADR-001`, `SPEC-CICD-01` | `M3` |
| 7. Módulo nativo mínimo Kotlin (`ForegroundService`, `MediaSession`, foco, Bluetooth) | `app/android/` | `ADR-001`, `ADR-002`, `SPEC-CONTRACT-01` | `M3` |
| 8. Sistema de tokens, *motion blur* y pantallas Stitch (`SCR-01`–`SCR-07`, `CMP-01`) | `app/lib/` | `SPEC-PRODUCT-01`, `ADR-001`, `SPEC-CONTRACT-01`, `SPEC-CICD-01` | `M4` |
| 9. Workflows GitHub Actions (`ci.yml` y `release.yml`) | `.github/workflows/` | `SPEC-CICD-01`, `ADR-004` | `M1` (CI) / `M5` (CD) |

---

## 6. Orden secuencial de implementación por módulos

1. **Fase 0 (`M0` — Actual)**: Congelar `/docs` (`GRAPH-00` + 7 especificaciones) sin código de aplicación.
2. **Fase 1 (`M1` — Núcleo de dominio y CI inicial)**:
   - Configurar workspace Rust (`crates/flumusic-core`, `crates/flumusic-ffi`) y workflow `.github/workflows/ci.yml` (jobs Rust).
   - Implementar `flumusic-core::domain` exactamente según `SPEC-CONTRACT-01` con `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]`.
   - Implementar `flumusic-core::audio` (*ring buffer* SPSC, precarga *gapless*, `NoOpDspProcessor`, backend simulado + Oboe/AAudio `[verificar]`) alcanzando `>= 95%` de cobertura con `cargo llvm-cov`.
3. **Fase 2 (`M2` — Proveedores y persistencia)**:
   - Implementar `MetadataSyncProvider` (SQLite WAL), `LyricsProvider` (LRCLIB + caché 30 días) y `AudioSourceProvider` (YouTube + renovación de `StreamExpired`).
   - Mantener cobertura `>= 95%` en `flumusic-core` con *mocks* deterministas.
4. **Fase 3 (`M3` — Frontera FFI y plataforma Android)**:
   - Exponer API en `crates/flumusic-ffi` vía FRB sin duplicar tipos de `SPEC-CONTRACT-01`.
   - Implementar módulo nativo mínimo Kotlin en `app/android/` (`minSdk 29`) y validar en dispositivo real Doze mode, foco de audio y `ACTION_AUDIO_BECOMING_NOISY` `[verificar]`.
5. **Fase 4 (`M4` — Interfaz Flutter desde Google Stitch)**:
   - Traducir tokens y pantallas `SCR-01` a `SCR-07` + `CMP-01` de `SPEC-PRODUCT-01` aplicando la estrategia de *motion blur* de `ADR-001`.
   - Agregar widget tests para los 4 estados obligatorios por pantalla (mínimo 28 pruebas) y perfilar FPS/RAM en Android 10–11 `[verificar]`.
6. **Fase 5 (`M5` — Distribución v1.0.0)**:
   - Configurar `.github/workflows/release.yml`, secretos de firma y publicar tag `v1.0.0` con APK verificado y `SHA256SUMS.txt` (`ADR-004`, `SPEC-CICD-01`).

---

## 7. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| La matriz de lectura mínima evita sobrecarga de contexto en agentes `Hydrogen`/`Helium`. | Un agente podría desconocer una restricción crítica si cambia un ADR y no se actualiza `GRAPH-00`. | Exigir en PR que cualquier cambio en frontmatter (`depends_on`/`impacts`) actualice `GRAPH-00` en el mismo commit. |
| Orden estricto basado en DAG impide construir UI sobre contratos inestables. | Tentación de adelantar pantallas Flutter antes de cerrar `SPEC-CONTRACT-01` en `M1`. | Bloquear inicio de `M4` hasta que `M1` y `M3` cierren con evidencia según R10 (`SPEC-CICD-01`). |

---

## 8. Criterios de aceptación medibles del grafo (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-GRPH-01` | Enlaces rotos entre IDs en `/docs` | `0` referencias a IDs inexistentes | Validación automática de frontmatter y referencias por ID en todos los archivos de `/docs` |
| `AC-GRPH-02` | Simetría `depends_on` <-> `impacts` | `100%` de pares bidireccionales consistentes y `0` ciclos | Script de validación DAG sobre YAML frontmatter |
| `AC-GRPH-03` | Cobertura de módulos en matriz de lectura mínima | `100%` de módulos de implementación mapeados a nodos exactos y a un hito `M1`–`M5` | Auditoría de Sección 5 frente a `SPEC-CICD-01` |
