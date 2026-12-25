---
id: ADR-003
title: Proveedores Desacoplados, Expiración de Streams y Sincronización
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-002
impacts:
  - ADR-004
  - SPEC-CONTRACT-01
  - SPEC-CICD-01
  - GRAPH-00
---

# ADR-003: Proveedores Desacoplados, Expiración de Streams y Sincronización

## 1. Resumen de entregables (R1)

Este ADR define la arquitectura de proveedores externos y persistencia local en `flumusic-core`:

1. Contratos desacoplados para `AudioSourceProvider`, `MetadataSyncProvider` y `LyricsProvider` orientados a v1 y preparados para v2+.
2. Estrategia de expiración de URLs de streaming, reintentos con *backoff* y respeto de límites de APIs externas (todos los supuestos de APIs externas marcados con `[verificar]`).
3. Comparativa de alternativas arquitectónicas (R3), mitigación de riesgos (R8), condición de reversión (R5) y criterios medibles (R9).

---

## 2. Criterios de decisión (R4)

- **Primer criterio**: Ningún detalle de un proveedor concreto (esquemas JSON de YouTube, SQL de SQLite o formato LRC de LRCLIB) puede filtrarse fuera de su módulo adaptador; todo se traduce exclusivamente a tipos de `SPEC-CONTRACT-01`.
- **Segundo criterio**: Resiliencia ante fallos reales de redes móviles Android (cambios Wi-Fi <-> 4G/5G, expiración de streams tras pausas prolongadas bajo Doze mode, límites de tasa HTTP `429`).
- **Tercer criterio**: Cero dependencia de servidores propios intermedios en v1 (arquitectura 100% cliente directo desde el dispositivo para evitar costos fijos, puntos únicos de fallo y problemas legales de redistribución).

---

## 3. Alternativas confrontadas (R3)

| Dimensión | Opción A (Elegida): 3 traits desacoplados en `flumusic-core` (cliente directo) | Opción B: Proveedores y SQLite implementados en Dart (Flutter) | Opción C: Backend proxy propio alojado para YouTube y LRCLIB |
| --- | --- | --- | --- |
| Acoplamiento con motor de audio | El motor (`ADR-002`) puede renovar streams expirados y precargar *gapless* en segundo plano sin despertar el *isolate* de UI Flutter. | Si la Activity Flutter es destruida por Android en segundo plano, se pierden renovación de streams y precarga *gapless*. | Desacoplado del cliente, pero introduce un punto único de fallo y riesgo legal/operativo de bloqueo por IP. |
| Cobertura `>= 95%` en `flumusic-core` | Cada trait acepta implementaciones *mock* deterministas en Rust para probar expiración, reintentos y errores en CI sin red. | La lógica de negocio queda fragmentada entre Dart y Rust, dificultando pruebas unitarias integrales. | Requiere mantener dos repositorios, despliegues e infraestructura de servidor. |
| Extensibilidad v2+ (Qobuz, Tidal, local, Spotify sync) | Añadir un proveedor consiste en implementar el trait correspondiente y registrarlo por `ProviderId`. | Obliga a duplicar lógica de red/caché en Dart y convertir estructuras pesadas por FFI en cada operación. | Requiere exponer credenciales de terceros en un servidor intermedio (riesgo de seguridad). |

### Decisión

Se adopta la **Opción A**: los tres proveedores viven detrás de traits asíncronos en `flumusic-core`, comunicándose exclusivamente mediante los tipos de `SPEC-CONTRACT-01`.

---

## 4. Diseño de los tres proveedores

### 4.1 `AudioSourceProvider`

- **Responsabilidad**: buscar pistas/álbumes/artistas y resolver un `TrackId` hacia un `StreamSource` reproducible (`SPEC-CONTRACT-01`).
- **Implementación v1 (YouTube — `ProviderId::YouTube`)**: adaptador en Rust utilizando cliente HTTP (`reqwest` con TLS `rustls` para evitar dependencias OpenSSL en Android NDK `[verificar]`) y resolución directa de metadatos/streams de audio prioritariamente en Opus/AAC (`[verificar]` estabilidad del cliente InnerTube y manejo de firmas vigentes en la fecha de implementación):
  - **Estrategia de identidades InnerTube en cascada**: ante rechazos, bloqueos de firma o ausencia de streams de audio reproducibles, el adaptador recorre una secuencia ordenada de clientes InnerTube, comenzando por el cliente web (con `PoToken` opcional cuando esté disponible) y aplicando *fallback* automático hacia clientes alternativos como `TVHTML5_SIMPLY` y `VISIONOS` `[verificar]` clientes activos y compatibilidad de codecs Opus/AAC al iniciar M2.
  - **Fallback automático IPv6 -> IPv4 en redes móviles**: si YouTube rechaza, bloquea o degrada streams sobre IPv6 en redes móviles (ej. HTTP `403` o errores de conectividad por prefijo IPv6 de operador), el cliente HTTP ejecuta *fallback* automático a IPv4 `[verificar]` comportamiento en redes 4G/5G Android con NAT64/CLAT.
  - **Hook opcional `PoTokenProvider`**: trait asíncrono opcional (`Option<Arc<dyn PoTokenProvider>>`) inyectable desde el módulo nativo Kotlin (generado vía `WebView` oculto en M3 si YouTube lo exige `[verificar]`), manteniendo `flumusic-core` 100% agnóstico a Android y permitiendo *mocks* deterministas en los tests de M2.
- **Preparado para v2+**: Qobuz (`ProviderId::Qobuz`), Tidal (`ProviderId::Tidal`) y archivos locales FLAC/MP3 (`ProviderId::LocalFile`) implementando el mismo trait sin alterar `ADR-002` ni `ADR-001`.

### 4.2 `MetadataSyncProvider`

- **Responsabilidad**: persistir y consultar biblioteca del usuario (favoritos, playlists locales con orden explícito e historial de reproducción), así como el caché de metadatos y letras.
- **Implementación v1**: backend local **SQLite** (`rusqlite` con feature `bundled` `[verificar]` impacto en tamaño del `.so` Android) en modo `WAL` (*Write-Ahead Logging*) para lecturas concurrentes sin bloquear la UI. Esquema versionado mediante migraciones SQL secuenciales idempotentes.
- **Preparado para v2+**: adaptadores de sincronización externa de playlists (Spotify, Qobuz, Tidal) que importan o reconcilian listas contra la biblioteca local mediante el mismo trait.

### 4.3 `LyricsProvider`

- **Responsabilidad**: obtener letras sincronizadas (`Vec<LyricsLine>`) para un `Track` dado y reportar `LyricsSource`.
- **Implementación v1 (`CompositeLyricsProvider`)**: orquestador compuesto que implementa `LyricsProvider` mediante una **cadena de prioridad configurable** de proveedores concretos, devolviendo el primer resultado válido y emitiendo `PlaybackError::LyricsUnavailable` únicamente si toda la cadena falla:
  - **Proveedor primario v1 — LRCLIB**: cliente HTTP contra `https://lrclib.net/api/get` con fallback a `/api/search` (`[verificar]` parámetros exactos `track_name`, `artist_name`, `album_name`, `duration`, política de `User-Agent` identificativo `Flumusic/<version> (<repo-url>)` y límites de tasa vigentes). Parsea marcas temporales `[mm:ss.xx]` a `LyricsLine { start_ms, end_ms, text, words: None }` y reporta `LyricsSource::Lrclib`.
  - **Caché y límites preservados**: consulta primero el caché SQLite local con TTL de `30 días` para respuestas exitosas (evitando peticiones redundantes y permitiendo lectura sin red) y mantiene intactos los límites de concurrencia (`<= 2` solicitudes simultáneas) y *rate-limit* / `Retry-After` definidos en la Sección 5.2.
- **Preparado para v2+ (proveedores comunitarios por palabra)**: la cadena de prioridad de `CompositeLyricsProvider` queda lista para incorporar proveedores comunitarios con sincronización por palabra (ej. `BetterLyrics` / `lrc.red` `[verificar]` disponibilidad, API y licenciamiento vigentes) que poblarán `LyricsLine.words: Some(Vec<LyricsWord>)` sin alterar el contrato (`SPEC-CONTRACT-01`).

---

## 5. Expiración de streams, reintentos y límites de APIs externas

### 5.1 Manejo de expiración de `StreamSource`

Los streams de audio firmados de YouTube tienen una vigencia limitada (típicamente `4–6 horas` según parámetro `expire` en la URL `[verificar]`).

1. **Validación preventiva**: antes de iniciar reproducción, reanudar tras una pausa larga (> `5 min`) o precargar *gapless*, el motor compara el reloj UNIX actual con `StreamSource.expires_at_epoch_ms`. Si restan `<= 300_000 ms` (`5 min`), se descarta el `StreamSource` en caché y se solicita uno nuevo.
2. **Renovación reactiva sin corte para el usuario**: si el servidor responde HTTP `403 Forbidden` o `410 Gone` durante el streaming o tras un cambio de red en Android (Wi-Fi <-> datos móviles), `flumusic-core` ejecuta **exactamente 1 re-resolución automática** del `StreamSource` y reabre el flujo HTTP con cabecera `Range` en la posición equivalente a `position_ms` `[verificar]` soporte de byte-range tras renovación de URL.
3. **Fallo definitivo**: si la renovación falla, se emite `PlaybackError::StreamExpired { track_id, recoverable: true }` para que `SCR-04` muestre el estado `Error` con opción «Reintentar» (`SPEC-PRODUCT-01`).

### 5.2 Política de reintentos y *rate limits*

- **Timeouts**: conexión `<= 8 s`, lectura de primer byte `<= 12 s` (ajustado a redes móviles Android con alta latencia).
- **Backoff exponencial con *jitter***: máximo `3` intentos (`500 ms`, `1500 ms`, `3500 ms` +/- `20%` jitter) únicamente para errores transitorios (timeouts, cierre de socket, HTTP `500/502/503/504`).
- **Errores no reintentables**: HTTP `400`, `404` o contenido no disponible fallan rápido devolviendo `PlaybackError::SourceResolutionFailed` o `PlaybackError::LyricsUnavailable`.
- **HTTP `429 Too Many Requests`**: respetar cabecera `Retry-After` (si existe) y emitir `PlaybackError::RateLimited { provider, retry_after_ms, recoverable: true }`; nunca ejecutar bucles agresivos de reintento.
- **Concurrencia acotada**: máximo `2` solicitudes simultáneas hacia LRCLIB y máximo `2` resoluciones concurrentes de `AudioSourceProvider` (pista activa + precarga *gapless*).

---

## 6. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Arquitectura cliente directo sin servidor propio reduce costos y puntos de fallo. | Cambios unilaterales en el protocolo interno de YouTube rompen la extracción de streams. | Aislar toda la lógica de extracción en un submódulo pequeño detrás de `AudioSourceProvider`, con tests de contrato sobre fixtures y actualización rápida vía GitHub Releases (`ADR-004`). |
| Caché local SQLite (WAL) acelera biblioteca y reduce consultas a LRCLIB. | Corrupción de base de datos si Android mata el proceso durante una escritura. | Activar `PRAGMA journal_mode = WAL` y `PRAGMA synchronous = NORMAL`, transacciones atómicas y manejo de `PlaybackError::StorageFailure` sin `unwrap()`. |
| Contrato de letras preparado con `LyricsWord` evita migraciones destructivas en v2. | Falsos positivos al emparejar pista de YouTube con metadatos de LRCLIB (ej. títulos con «(Official Video)»). | Normalizar título y artista (eliminar sufijos comunes de video/audio) y validar tolerancia de duración `<= 3000 ms` `[verificar]` tasa de acierto en conjunto de prueba real. |

---

## 7. Condición concreta de reversión (R5)

Se activará la reversión parcial del adaptador de YouTube si se cumple cualquiera de las siguientes condiciones:

1. La tasa de resolución fallida de `AudioSourceProvider` (YouTube) en Rust puro supera el `20%` en una muestra de `50` pistas públicas durante más de `7 días` consecutivos por cambios de firma/protección no resueltos en Rust `[verificar]`.
2. El consumo de memoria o tiempo de resolución de streams supera `4000 ms` en p95 en red 4G estándar.

**Ruta de reversión**: mantener intactos los tres traits (`AudioSourceProvider`, `MetadataSyncProvider`, `LyricsProvider`), el motor `ADR-002` y el contrato `SPEC-CONTRACT-01`; reemplazar únicamente la implementación interna del adaptador de YouTube por una estrategia alternativa desacoplada dentro del mismo trait.

---

## 8. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-ADR3-01` | Renovación automática ante `StreamExpired` (HTTP 403/410) | `100%` de recuperación exitosa en simulación de stream expirado sin error visible al usuario en el primer fallo | Test unitario con servidor HTTP *mock* en `flumusic-core` |
| `AC-ADR3-02` | Cobertura de código en capa de proveedores y persistencia SQLite | `>= 95%` de líneas en `flumusic-core` | `cargo llvm-cov --package flumusic-core --fail-under-lines 95` (`SPEC-CICD-01`) |
| `AC-ADR3-03` | Tiempo de lectura de biblioteca local SQLite (1000 pistas) | `<= 30 ms` en p95 `[verificar]` en dispositivo Android 10+ | Benchmark / test de rendimiento con SQLite en memoria y en disco |
| `AC-ADR3-04` | Respeto de caché LRCLIB | `0` llamadas HTTP repetidas para el mismo `TrackId` dentro del TTL de `30 días` | Test unitario con contador de llamadas en *mock* de `LyricsProvider` |
| `AC-ADR3-05` | Manejo de HTTP `429` con `Retry-After` | Propagación exacta de `PlaybackError::RateLimited` con `retry_after_ms` correcto y `0` bucles de reintento inmediato | Test unitario con respuesta HTTP `429` simulada |
