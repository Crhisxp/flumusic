# Flumusic

Reproductor de música para **Android 10+ (`minSdk 29`)** construido con un núcleo de audio y proveedores en **Rust** (`flumusic-core`), interfaz **Flutter** comunicada mediante **Flutter Rust Bridge (FRB)** y un puente nativo mínimo en **Kotlin** para `ForegroundService`, `MediaSession`, foco de audio y eventos Bluetooth. Distribución mediante APK firmado en **GitHub Releases** bajo licencia **GPL-3.0**.

## Estado del repositorio

Fase actual: **Especificación arquitectónica completa (sin código de aplicación)**.  
Toda implementación debe partir de los documentos normativos en `/docs` siguiendo el grafo de dependencias definido en [docs/GRAPH.md](docs/GRAPH.md) (`GRAPH-00`).

## Estructura del proyecto

```text
flumusic/
├── .github/workflows/          # Pipelines CI/CD (ver SPEC-CICD-01)
├── app/                        # Aplicación Flutter + módulo mínimo Kotlin en app/android/ (ver ADR-001)
├── crates/
│   ├── flumusic-core/          # Motor de audio, proveedores y dominio en Rust (cobertura >= 95%)
│   └── flumusic-ffi/           # Capa de exposición FRB sobre flumusic-core (ver SPEC-CONTRACT-01)
├── docs/                       # Especificaciones normativas y ADRs
│   ├── GRAPH.md                # GRAPH-00: Grafo de dependencias y matriz de lectura mínima
│   ├── 01-product-scope.md     # SPEC-PRODUCT-01: Alcance v1, pantallas Stitch y criterios R9
│   ├── 02-domain-contract.md   # SPEC-CONTRACT-01: Contrato único de dominio Rust/FFI
│   ├── 03-ci-cd-and-quality.md # SPEC-CICD-01: CI/CD, cobertura >= 95% y criterios R10
│   └── adr/
│       ├── 001-ui-stack-and-ffi.md         # ADR-001: Flutter + FRB + Kotlin mínimo
│       ├── 002-audio-engine-gapless.md     # ADR-002: Motor Rust, gapless, Android audio
│       ├── 003-providers-and-sync.md       # ADR-003: Proveedores desacoplados y sincronización
│       └── 004-distribution-and-licensing.md # ADR-004: GPL-3.0, firma APK y GitHub Releases
├── .gitignore
├── LICENSE                     # GNU General Public License v3.0
└── README.md
```

## Índice de especificaciones

| ID | Archivo | Propósito |
| --- | --- | --- |
| `GRAPH-00` | [docs/GRAPH.md](docs/GRAPH.md) | Grafo Mermaid, matriz de lectura mínima para agentes (`Hydrogen`/`Helium`) y orden de implementación. |
| `SPEC-PRODUCT-01` | [docs/01-product-scope.md](docs/01-product-scope.md) | Alcance v1, catálogo de pantallas para Google Stitch, extensiones v2+ y criterios medibles (R9). |
| `SPEC-CONTRACT-01` | [docs/02-domain-contract.md](docs/02-domain-contract.md) | Tipos canónicos de dominio en Rust y reflejo FFI sin sinónimos ni `unwrap()`/`expect()`. |
| `SPEC-CICD-01` | [docs/03-ci-cd-and-quality.md](docs/03-ci-cd-and-quality.md) | Workflows GitHub Actions (CI/CD), Conventional Commits y evidencia de cierre de hitos (R10). |
| `ADR-001` | [docs/adr/001-ui-stack-and-ffi.md](docs/adr/001-ui-stack-and-ffi.md) | Decisión de stack UI/FFI y estrategia de *motion blur* en Android 10–11. |
| `ADR-002` | [docs/adr/002-audio-engine-gapless.md](docs/adr/002-audio-engine-gapless.md) | Motor de audio en Rust, *ring buffer*, *gapless*, Doze mode y foco de audio Android. |
| `ADR-003` | [docs/adr/003-providers-and-sync.md](docs/adr/003-providers-and-sync.md) | Contratos de `AudioSourceProvider`, `MetadataSyncProvider` y `LyricsProvider`. |
| `ADR-004` | [docs/adr/004-distribution-and-licensing.md](docs/adr/004-distribution-and-licensing.md) | Licencia GPL-3.0, firma de APK, GitHub Releases y límites frente a YouTube/Google Play. |

## Flujo de trabajo multi-agente

- **Orquestación (`Neon`)**: lee `GRAPH-00` para determinar dependencias, validar coherencia arquitectónica y asignar tareas acotadas.
- **Implementación (`Hydrogen` / `Helium`)**: recibe únicamente los nodos exactos del grafo indicados en la matriz de lectura mínima de `GRAPH-00` para el módulo asignado.

## Licencia

Este proyecto se distribuye bajo la licencia **GNU General Public License v3.0 (GPL-3.0)**. Consulta [LICENSE](LICENSE) y `ADR-004` para detalles de cumplimiento y condición de reversión.
