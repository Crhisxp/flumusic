---
id: SPEC-CONTRACT-01
title: Contrato Único de Dominio (Rust y Reflejo FFI)
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-001
  - ADR-002
  - ADR-003
impacts:
  - SPEC-CICD-01
  - GRAPH-00
---

# SPEC-CONTRACT-01: Contrato Único de Dominio (Rust y Reflejo FFI)

## 1. Resumen de entregables (R1)

Este documento define el **contrato único e inmutable de tipos de dominio** en Rust (`flumusic-core`) y su reflejo exacto a través de Flutter Rust Bridge (`flumusic-ffi` -> Dart):

1. Definiciones exactas de `Track`, `StreamSource`, `LyricsLine`, `LyricsWord`, `PlaybackState`, `AudioQueue`, `Playlist`, `SearchResult` y `PlaybackError`, junto a sus tipos auxiliares cerrados.
2. Tabla de mapeo Rust <-> FRB/Dart sin pérdida de semántica ni sinónimos entre módulos.
3. Reglas estrictas de manejo de errores con prohibición absoluta de `unwrap()` y `expect()` en código de producción.
4. Criterios de verificación automática del contrato en CI (`SPEC-CICD-01`).

---

## 2. Criterios normativos del contrato (R4)

- **Primer criterio**: Fuente única de verdad en `flumusic-core::domain`; ningún módulo (proveedores, motor de audio, puente FFI, puente Kotlin ni UI Flutter) puede redefinir ni renombrar tipos del dominio con sinónimos locales.
- **Segundo criterio**: Seguridad total frente a pánicos en el límite FFI; un `panic!` que cruce FFI aborta el proceso Android completo, por lo que `unwrap()`, `expect()`, `panic!()`, `todo!()` y `unimplemented!()` están prohibidos en todo código no-test.
- **Tercer criterio**: Precisión temporal explícita en milisegundos (`u64` para posiciones/duraciones/timestamps, `u32` para latencias de salida) y extensibilidad hacia v2+ sin romper compatibilidad estructural (`LyricsWord`, `ProviderId`).

---

## 3. Regla de cero pánicos y prohibición de sinónimos

### 3.1 Lints obligatorios en el workspace Rust

Los crates `flumusic-core` y `flumusic-ffi` DEBEN declarar en su raíz (`lib.rs`) los siguientes atributos para código de producción (permitidos únicamente bajo `#[cfg(test)]`):

```rust
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
```

Esta configuración mediante `cfg_attr(not(test), ...)` garantiza que `cargo clippy --workspace --all-targets -- -D warnings` (`SPEC-CICD-01`) aplique la prohibición en código de producción sin fallar sobre aserciones o *fixtures* dentro de `#[cfg(test)]`.

Toda operación falible debe devolver `Result<T, PlaybackError>`. En la frontera `flumusic-ffi`, cualquier error se serializa como `PlaybackError` estructurado hacia Dart.

### 3.2 Vocabulario canónico (sinónimos prohibidos)

| Tipo canónico | Nombres prohibidos en cualquier módulo |
| --- | --- |
| `Track` | `Song`, `MediaItem`, `AudioItem`, `MusicTrack` |
| `StreamSource` | `AudioStream`, `MediaUrl`, `StreamInfo`, `PlayableUrl` |
| `LyricsLine` | `LyricRow`, `SyncedLine`, `LrcEntry` |
| `LyricsWord` | `WordToken`, `KaraokeWord`, `LyricSyllable` |
| `PlaybackState` | `PlayerStatus`, `AudioState`, `NowPlayingState` |
| `AudioQueue` | `PlayQueue`, `TrackQueue`, `UpNextList` |
| `Playlist` | `TrackList`, `UserPlaylist`, `LocalPlaylist`, `Collection` |
| `SearchResult` | `SearchResponse`, `QueryResult`, `SearchMatches` |
| `PlaybackError` | `PlayerError`, `AudioError`, `AppError` (en dominio de reproducción) |

---

## 4. Definiciones canónicas en Rust (`flumusic-core::domain`)

### 4.1 Tipos auxiliares cerrados

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProviderId {
    YouTube,
    Qobuz,
    Tidal,
    LocalFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackId {
    pub provider: ProviderId,
    pub external_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Opus,
    Aac,
    Flac,
    Mp3,
    Pcm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioQuality {
    Standard,
    High,
    Lossless,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    One,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsSource {
    Lrclib,
    Embedded,
    None,
}
```

### 4.2 `Track`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: TrackId,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: u64,
    pub artwork_url: Option<String>,
    pub explicit: bool,
}
```

### 4.3 `StreamSource`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSource {
    pub track_id: TrackId,
    pub uri: String,
    pub codec: AudioCodec,
    pub quality: AudioQuality,
    pub bitrate_kbps: u32,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub headers: Vec<(String, String)>,
    pub expires_at_epoch_ms: Option<u64>,
    pub is_local: bool,
}
```

- `expires_at_epoch_ms`: marca de expiración UNIX en milisegundos para streams firmados (ej. YouTube en `ADR-003`). `None` únicamente para fuentes no expirables (archivos locales en v2+).
- `headers`: pares clave-valor ordenados en `Vec<(String, String)>` en lugar de `HashMap` para garantizar determinismo en FFI y tests.

### 4.4 `LyricsWord` y `LyricsLine`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsLine {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub text: String,
    pub words: Option<Vec<LyricsWord>>,
}
```

- En v1, `Lrclib` provee sincronización por línea (`words: None`). El contrato permanece estable en v2 al poblar `words: Some(...)` para karaoke palabra por palabra (`SPEC-PRODUCT-01`, `ADR-003`).

### 4.5 `AudioQueue`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioQueue {
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub shuffle_order: Vec<usize>,
}
```

Invariantes obligatorios de `AudioQueue`:
1. Si `items.is_empty()`, entonces `current_index == None` y `shuffle_order.is_empty()`.
2. Si `current_index == Some(i)`, entonces `i < items.len()`.
3. Cuando `shuffle_enabled == true`, `shuffle_order` es una permutación exacta de `0..items.len()` sin duplicados.

### 4.6 `PlaybackState`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub position_ms: u64,
    pub buffered_ms: u64,
    pub duration_ms: u64,
    pub queue_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub audio_focus_ducked: bool,
    pub output_latency_ms: u32,
    pub active_codec: Option<AudioCodec>,
    pub active_quality: Option<AudioQuality>,
    pub last_error: Option<PlaybackError>,
}
```

- `output_latency_ms`: latencia estimada de la ruta de salida Android (altavoz, cableado o Bluetooth A2DP) reportada desde `ADR-002` para compensar el desplazamiento de letras en `SCR-05` (`SPEC-PRODUCT-01`).
- `audio_focus_ducked`: indica si el motor está atenuado por `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` (`ADR-002`).

### 4.7 `Playlist` y `SearchResult`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub track_ids: Vec<TrackId>,
    pub created_at_epoch_ms: u64,
    pub updated_at_epoch_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub tracks: Vec<Track>,
    pub artists: Vec<String>,
    pub albums: Vec<String>,
}
```

- `Playlist`: representación canónica de listas persistidas por `MetadataSyncProvider` (`ADR-003`) y renderizadas en `SCR-01` y `SCR-03` (`SPEC-PRODUCT-01`).
- `SearchResult`: salida canónica de búsqueda desde `AudioSourceProvider` (`ADR-003`) consumida por `SCR-02` (`SPEC-PRODUCT-01`).

### 4.8 `PlaybackError`

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackError {
    NetworkUnavailable {
        detail: String,
        recoverable: bool,
    },
    StreamExpired {
        track_id: TrackId,
        recoverable: bool,
    },
    SourceResolutionFailed {
        provider: ProviderId,
        detail: String,
        recoverable: bool,
    },
    RateLimited {
        provider: ProviderId,
        retry_after_ms: Option<u64>,
        recoverable: bool,
    },
    DecodeFailed {
        codec: Option<AudioCodec>,
        detail: String,
        recoverable: bool,
    },
    AudioOutputUnavailable {
        detail: String,
        recoverable: bool,
    },
    AudioFocusDenied {
        recoverable: bool,
    },
    InvalidQueueIndex {
        requested: usize,
        queue_len: usize,
        recoverable: bool,
    },
    StorageFailure {
        operation: String,
        detail: String,
        recoverable: bool,
    },
    LyricsUnavailable {
        track_id: TrackId,
        reason: String,
        recoverable: bool,
    },
    InternalInvariantViolation {
        detail: String,
        recoverable: bool,
    },
}
```

---

## 5. Reflejo FFI (Flutter Rust Bridge -> Dart)

La capa `crates/flumusic-ffi` expone estos tipos directamente a Dart mediante generación automática de **Flutter Rust Bridge (FRB)** (`ADR-001`), sin crear structs espejo duplicados a mano.

| Tipo Rust (`flumusic-core`) | Tipo Dart generado vía FRB | Notas de interoperabilidad |
| --- | --- | --- |
| `Track`, `StreamSource`, `LyricsLine`, `LyricsWord`, `AudioQueue`, `Playlist`, `SearchResult`, `PlaybackState` | Clases inmutables Dart con nombres idénticos | Igualdad estructural (`==` / `hashCode`) generada por FRB `[verificar]` configuración `freezed`/equatable en FRB v2 |
| `PlaybackError` | Clase sellada (*sealed class* / unión discriminada) `PlaybackError` | Permite `switch` exhaustivo en Flutter para mapear al estado `Error` de `SPEC-PRODUCT-01` |
| `u64` (`duration_ms`, `position_ms`, `start_ms`, `expires_at_epoch_ms`) | `BigInt` (o `int` de 64 bits en Dart VM Android) `[verificar]` | En Dart VM de 64 bits Android `int` soporta hasta 63 bits con signo; fijar convención única (`BigInt` o `i64` -> `int`) al configurar FRB |
| `usize` (`current_index`, `queue_index`) | `BigInt` / `int` `[verificar]` | Validar conversión segura en frontera FFI (`u32` si se requiere límite compacto en índice de cola `<= 10_000` pistas) |
| `Option<T>` | `T?` | Mapeo directo anulable |
| `Vec<T>` | `List<T>` | Inmutable al pasar a la capa de presentación |
| Stream de eventos (`StreamSink<PlaybackState>`) | `Stream<PlaybackState>` | Frecuencia de emisión acotada a máximo `10 Hz` (`100 ms`) durante reproducción activa para evitar saturar el *isolate* UI |

### 5.1 Contrato mínimo con el puente nativo Kotlin (`ADR-001`)

El puente Kotlin NO duplica ni redefine los structs del dominio Rust; opera con dos canales complementarios y estrictamente acotados:

- **Proyección de metadatos hacia `MediaSession` y `MediaStyle`** (sincronizada por `MethodChannel` cuando la Activity Flutter está adjunta, o desde el estado en memoria del servicio):
  - `title: String`, `artist: String`, `album: String?`, `durationMs: Long`, `positionMs: Long`, `artworkUrl: String?`, `isPlaying: Boolean`.
- **Punto de entrada mínimo Kotlin -> Rust en segundo plano**: cuando la Activity Flutter está desconectada o destruida en segundo plano, los comandos críticos de transporte y sistema (`Play`, `Pause`, `Next`, `Previous`, `BecomingNoisy`, `FocusLost`, `FocusDuck`, `FocusGain`) se despachan directamente hacia `flumusic-core` a través de un punto de entrada mínimo Kotlin -> Rust (`JNI`/`C-ABI` mínimo acotado `[verificar]` en M3), garantizando continuidad de audio y respuesta en `<= 100 ms` sin depender del `FlutterEngine`.
- **Sincronización de UI (`MethodChannel` / `EventChannel`)**: se utiliza exclusivamente cuando la Activity Flutter está adjunta para sincronizar metadatos, comandos de UI (`SeekTo(positionMs)`), cambios de latencia (`OutputLatencyChanged(latencyMs)`) y estado de permisos/ahorro de batería.

---

## 6. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Un único modelo de dominio en Rust sin sinónimos ni duplicación manual en Dart. | Cambios de campo en Rust rompen compilación Dart si no se regenera FRB. | Paso obligatorio de regeneración y verificación de *diff* limpio en `SPEC-CICD-01`. |
| Prohibición estricta de `unwrap()`/`expect()` evita caídas del proceso Android por pánicos FFI. | Mayor verbosidad al manipular índices o conversiones numéricas en Rust. | Usar `.get()`, `checked_*` y `TryFrom`, respaldados por lints `#![deny(...)]` verificados en CI. |
| `PlaybackError` tipado permite UI de error precisa en los 4 estados de `SPEC-PRODUCT-01`. | Crecimiento descontrolado de variantes de error por cada proveedor futuro. | Encapsular errores específicos de proveedor dentro de `SourceResolutionFailed` y `RateLimited` parametrizados por `ProviderId`. |
| Emisión de `PlaybackState` por stream reactivo mantiene `SCR-04` y `SCR-05` sincronizados. | Emisión excesiva de eventos FFI consume CPU y batería en Android. | Limitar emisiones de progreso a `10 Hz` (cada `100 ms`) e interpolar localmente en UI cuando sea necesario `[verificar]` fluidez en dispositivo real. |

---

## 7. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-CONT-01` | Ocurrencias de `unwrap()`, `expect()`, `panic!()`, `todo!()` en código de producción | `0` ocurrencias | `cargo clippy --workspace --all-targets -- -D warnings` con lints `#![deny(...)]` (`SPEC-CICD-01`) |
| `AC-CONT-02` | Cobertura de invariantes de `AudioQueue` y serialización de todos los tipos | `100%` de tipos (`Track`, `StreamSource`, `LyricsLine`, `LyricsWord`, `PlaybackState`, `AudioQueue`, `Playlist`, `SearchResult`, `PlaybackError`) probados con *round-trip* | Tests unitarios en `flumusic-core` y tests de contrato FFI en `flumusic-ffi` |
| `AC-CONT-03` | Frecuencia máxima de emisión de `PlaybackState` por FFI | `<= 10` eventos/segundo en reproducción continua (salvo transiciones de `PlaybackStatus`) | Test automatizado de *throttling* en el emisor de estado |
| `AC-CONT-04` | Cumplimiento de vocabulario único | `0` structs duplicados con sinónimos prohibidos | Revisión en PR y validación de contrato en `SPEC-CICD-01` |
