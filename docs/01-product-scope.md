---
id: SPEC-PRODUCT-01
title: Alcance de Producto v1, Pantallas Stitch y Puntos de Extensión
status: approved
depends_on: []
impacts:
  - ADR-001
  - ADR-002
  - ADR-003
  - ADR-004
  - SPEC-CONTRACT-01
  - SPEC-CICD-01
  - GRAPH-00
---

# SPEC-PRODUCT-01: Alcance de Producto v1, Pantallas Stitch y Puntos de Extensión

## 1. Resumen de entregables (R1)

Este documento fija el alcance funcional y visual de **Flumusic v1** para **Android 10+ (`minSdk 29`)**:

1. Límites explícitos de alcance v1 y exclusiones para evitar sobreingeniería prematura.
2. Catálogo cerrado de pantallas y componentes a diseñar en **Google Stitch**, con sistema de tokens centralizado y **4 estados obligatorios por pantalla** (carga, vacío, error, activo).
3. Restricciones operativas ancladas a Android real (Doze mode, foco de audio, Bluetooth y RAM).
4. Puntos de extensión preparados para v2+ sin implementación anticipada.
5. Criterios de aceptación medibles (R9).

---

## 2. Criterios de diseño de producto (R4)

- **Primer criterio**: Estabilidad de reproducción continua en segundo plano sobre Android 10+ por encima de cualquier efecto visual o funcionalidad secundaria.
- **Segundo criterio**: Desacoplamiento total entre el núcleo de audio/dominio (`flumusic-core`), los proveedores externos (`ADR-003`) y la interfaz Flutter (`ADR-001`), de modo que agregar fuentes en v2+ no modifique la UI ni el motor de audio.
- **Tercer criterio**: Estética consistente estilo Apple Music (*motion blur* dinámico desde la carátula, superficies *glass* controladas y letras sincronizadas animadas) sin degradar la tasa de cuadros ni el presupuesto de memoria en dispositivos de gama media.

---

## 3. Alcance funcional v1

### 3.1 Incluido en v1

| Área | Capacidad v1 | Referencia |
| --- | --- | --- |
| Reproducción | Streaming de audio desde YouTube mediante `AudioSourceProvider`, reproducción *gapless* entre pistas consecutivas, búsqueda temporal (*seek*), pausa/reanudación y control de cola. | `ADR-002`, `ADR-003`, `SPEC-CONTRACT-01` |
| Segundo plano Android | `ForegroundService` con notificación `MediaStyle`, integración `MediaSession`, manejo de foco de audio y controles de pantalla de bloqueo / Bluetooth AVRCP. | `ADR-001`, `ADR-002` |
| Biblioteca local | Persistencia local en SQLite mediante `MetadataSyncProvider`: favoritos, playlists locales (crear, renombrar, reordenar, eliminar pistas) e historial de reproducción. | `ADR-003` |
| Búsqueda | Búsqueda de pistas, álbumes y artistas contra el proveedor activo, más historial local de consultas recientes. | `ADR-003` |
| Letras sincronizadas | Obtención de letras LRC por línea desde LRCLIB (`LyricsProvider`), desplazamiento animado sincronizado al reloj de reproducción y salto temporal al tocar una línea. | `ADR-003`, `SPEC-CONTRACT-01` |
| Distribución | APK firmado publicado en GitHub Releases bajo licencia GPL-3.0. | `ADR-004`, `SPEC-CICD-01` |

### 3.2 Excluido explícitamente de v1

- Descarga offline persistente con cifrado o gestión DRM.
- Proveedores de pago o archivos locales (Qobuz, Tidal, FLAC/MP3 local) en ejecución; solo se dejan las interfaces desacopladas (`ADR-003`).
- Sincronización bidireccional en nube o importación desde Spotify/Qobuz/Tidal.
- Ecualizador o efectos DSP expuestos en interfaz; solo se reserva el punto de inserción en el motor (`ADR-002`).
- Karaoke palabra por palabra en interfaz; solo se reserva `words: Option<Vec<LyricsWord>>` en el contrato (`SPEC-CONTRACT-01`).
- Plataformas iOS, Windows, macOS o Linux.

---

## 4. Catálogo de pantallas para Google Stitch

### 4.1 Sistema de tokens centralizado

Toda pantalla diseñada en **Google Stitch** e implementada en Flutter (`ADR-001`) debe consumir un único conjunto de tokens:

- **Color semántico**: `surface.base`, `surface.glass.low`, `surface.glass.high`, `text.primary`, `text.secondary`, `text.muted`, `accent.dynamic` (derivado de la carátula), `state.error`, `state.warning`.
- **Tipografía**: jerarquía de 5 niveles (`display.lyric`, `title.screen`, `title.track`, `body.meta`, `label.control`) con soporte para escalado de accesibilidad de Android (`textScaler` hasta `1.3x` sin recorte de controles primarios).
- **Geometría y superficies**: radios (`radius.sm = 8`, `radius.md = 14`, `radius.lg = 22`, `radius.full = 999`), bordes translúcidos de `1px` para *glass* controlado y presupuesto máximo de capas con desenfoque simultáneo (máximo 2 capas activas por pantalla para proteger GPU en Android 10–11, ver `ADR-001`).
- **Movimiento**: duraciones estándar (`motion.fast = 150ms`, `motion.standard = 280ms`, `motion.lyric = 360ms`, `motion.ambient = 1200ms`) con respeto obligatorio a la preferencia del sistema `disableAnimations` / `Animator duration scale = 0`.

### 4.2 Pantallas y componente transversal

| ID Pantalla | Nombre | Responsabilidad principal |
| --- | --- | --- |
| `SCR-01` | Inicio | Acceso rápido a reproducidos recientemente, playlists locales y reanudación de última sesión. |
| `SCR-02` | Búsqueda | Campo de búsqueda, historial local de búsquedas y resultados filtrables por pista, artista y álbum. |
| `SCR-03` | Biblioteca | Pestañas de Favoritos, Playlists locales e Historial; incluye vista de detalle de playlist con edición de orden y eliminación. |
| `SCR-04` | Reproductor expandido (*Now Playing*) | Fondo *motion blur* dinámico derivado de la carátula, portada en alta resolución, *scrubber* con tiempos, controles de transporte sobre superficie *glass*, indicador de fuente/calidad y accesos a `SCR-05` y `SCR-06`. |
| `SCR-05` | Letras sincronizadas | Superposición sobre el fondo *motion blur* de `SCR-04`, lista de `LyricsLine` con resaltado de línea activa, desenfoque suave de líneas inactivas, *seek-on-tap* y atribución de fuente LRCLIB. |
| `SCR-06` | Cola de reproducción (*Up Next*) | Pista activa, lista de próximas pistas con reordenamiento por arrastre, eliminación individual, alternancia de *shuffle* y *repeat*. |
| `SCR-07` | Ajustes | Preferencia de calidad de streaming, tamaño y limpieza de caché local, estado de exención de optimización de batería (Doze mode), versión de compilación y texto de licencia GPL-3.0 (`ADR-004`). |
| `CMP-01` | Mini-reproductor flotante | Barra flotante con superficie *glass* sobre la navegación inferior; muestra carátula, título, artista, botón reproducir/pausar y progreso lineal; al tocar abre `SCR-04`. |

### 4.3 Matriz de 4 estados obligatorios por pantalla

Cada pantalla de `SCR-01` a `SCR-07` DEBE diseñarse en Google Stitch y verificarse mediante widget tests (`SPEC-CICD-01`) en los 4 estados siguientes:

| Pantalla | Estado `Carga` | Estado `Vacío` | Estado `Error` | Estado `Activo` |
| --- | --- | --- | --- | --- |
| `SCR-01` | *Skeletons* de tarjetas de historial y playlists con animación de pulso discreta. | Mensaje de bienvenida con acceso directo a `SCR-02` (Búsqueda) para iniciar la biblioteca. | Banner de error recuperable con código de `PlaybackError` y acción «Reintentar». | Secciones pobladas con historial reciente, playlists locales y `CMP-01` visible si hay cola. |
| `SCR-02` | Indicador de búsqueda en curso y *skeletons* de filas de pistas. | Vista previa con historial local de consultas o mensaje «Sin resultados para la consulta». | Mensaje tipado (sin red / límite de tasa) con botón «Reintentar» sin borrar la consulta. | Lista de resultados con carátula, duración y menú contextual (reproducir ahora, añadir a cola, añadir a playlist). |
| `SCR-03` | *Skeletons* de lista en la pestaña activa. | Mensaje específico por pestaña («Sin favoritos aún», «Crea tu primera playlist», «Historial vacío») con acción primaria. | Aviso de fallo de lectura SQLite con botón de reintento y diagnóstico en `SCR-07`. | Lista completa de favoritos, playlists o historial con ordenamiento y edición funcional. |
| `SCR-04` | Carátula en *placeholder* suave, fondo *motion blur* neutro, *scrubber* indeterminado (`Buffering`/`Loading`). | Estado `Idle` sin pista seleccionada con botón directo a `SCR-02` o `SCR-03`. | Tarjeta *glass* de error recuperable (`StreamExpired`, `NetworkUnavailable`, `DecodeFailed`) con acciones «Reintentar» y «Siguiente pista». | Reproducción activa con *motion blur* de carátula, *scrubber* sincronizado, controles responsivos y acceso a `SCR-05`/`SCR-06`. |
| `SCR-05` | Indicador de búsqueda en LRCLIB sobre fondo *motion blur*. | Mensaje «Letras sincronizadas no disponibles para esta pista» con retorno rápido a `SCR-04`. | Aviso de error de red/LRCLIB con botón «Reintentar» sin interrumpir el audio. | Letras sincronizadas desplazándose suavemente con línea activa resaltada y *seek-on-tap* operativo. |
| `SCR-06` | *Skeletons* de filas mientras se restaura la cola persistida. | Mensaje «La cola está vacía» con sugerencia de abrir `SCR-01` o `SCR-02`. | Aviso de índice inválido o fallo al mutar cola con botón de sincronización. | Pista actual destacada, lista reordenable de próximas pistas e indicadores de *shuffle*/*repeat*. |
| `SCR-07` | Lectura de métricas de caché y estado de permisos/batería. | No aplica vacío absoluto; en instalación limpia muestra valores por defecto y caché `0 MB`. | Aviso de error al limpiar caché o consultar estado del sistema con opción de reintento. | Controles interactivos con estado real de caché, calidad, Doze mode y licencia GPL-3.0. |

---

## 5. Anclaje a Android real (R2)

1. **Versión mínima**: `minSdk 29` (Android 10) hasta la última API estable objetivo (`targetSdk 35` `[verificar]` compatibilidad con plugins Flutter/Gradle al inicializar `app/`).
2. **Doze mode y App Standby**: con la pantalla apagada por más de 30 minutos, la reproducción debe continuar mediante `ForegroundService` de tipo `mediaPlayback` y `PARTIAL_WAKE_LOCK` gestionado únicamente durante `Playing`/`Buffering` (`ADR-002`).
3. **Foco de audio**:
   - Llamada telefónica o pérdida permanente (`AUDIOFOCUS_LOSS`): pausar inmediatamente y liberar foco.
   - Navegación/notificación breve (`AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK`): atenuar volumen a `20%` (`-14 dB`) y restaurar al recuperar foco (`audio_focus_ducked = true` en `SPEC-CONTRACT-01`).
   - Desconexión de auriculares cableados o Bluetooth (`ACTION_AUDIO_BECOMING_NOISY`): pausar en `< 100 ms` para evitar salida accidental por altavoz.
4. **Latencia Bluetooth**: los perfiles A2DP introducen `150–300 ms` de latencia de salida `[verificar]` según códec (SBC/AAC/LDAC). El avance de `SCR-05` (letras sincronizadas) DEBE compensar `output_latency_ms` reportado en `PlaybackState` (`SPEC-CONTRACT-01`).
5. **Presupuesto de memoria (RAM)**: en dispositivos de 4 GB RAM, el proceso no debe superar `180 MB` RSS en primer plano con `SCR-04` activo ni `75 MB` RSS en segundo plano con la actividad destruida `[verificar]` en perfilado con Android Studio Memory Profiler.

---

## 6. Puntos de extensión preparados para v2+

| Extensión futura | Punto de anclaje en v1 | Regla de no sobreingeniería |
| --- | --- | --- |
| Qobuz, Tidal, archivos locales (FLAC/MP3) | Trait `AudioSourceProvider` (`ADR-003`) y `ProviderId` (`SPEC-CONTRACT-01`). | En v1 solo se implementa el adaptador de YouTube y un proveedor *mock* para tests. |
| Sincronización de playlists externas | Trait `MetadataSyncProvider` (`ADR-003`). | En v1 solo se implementa el backend local SQLite. |
| Karaoke palabra por palabra | Campo `words: Option<Vec<LyricsWord>>` en `LyricsLine` (`SPEC-CONTRACT-01`). | En v1 `SCR-05` renderiza por línea e ignora `words` cuando es `None`. |
| Ecualizador y cadena DSP | Hook `DspProcessor` en el pipeline PCM de `flumusic-core` (`ADR-002`). | En v1 el procesador por defecto es *pass-through* sin controles en UI. |

---

## 7. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Estética Apple Music con *motion blur* dinámico y *glass* diferenciado. | Caída de FPS (`< 60 FPS`) y consumo elevado de GPU/batería en Android 10–11 sin `RenderEffect` nativo. | Estrategia de *downsampling* + pre-blur en textura de baja resolución y degradación automática bajo ahorro de batería (`ADR-001`). |
| Proveedores desacoplados desde v1 para crecer a Qobuz/Tidal/local. | Abstracciones excesivas que retrasan la entrega de v1. | Congelar exactamente 3 traits mínimos (`AudioSourceProvider`, `MetadataSyncProvider`, `LyricsProvider`) y prohibir adaptadores no usados en v1 (`ADR-003`). |
| Letras sincronizadas animadas con *seek-on-tap*. | Desfase perceptible entre audio y texto al usar auriculares Bluetooth A2DP. | Exponer `output_latency_ms` en `PlaybackState` (`SPEC-CONTRACT-01`) y aplicarlo como compensación en el motor de desplazamiento de `SCR-05`. |
| 4 estados obligatorios por pantalla desde Google Stitch. | Pantallas incompletas o excepciones no manejadas en bordes de red/storage. | Bloquear merge en CI si falta cobertura de widget tests para los 4 estados de cada pantalla (`SPEC-CICD-01`). |

---

## 8. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-PROD-01` | Arranque en frío hasta `SCR-01` interactivo | `<= 1500 ms` en dispositivo gama media Android 10+ `[verificar]` | `adb shell am start -W` promedio de 5 arranques en frío |
| `AC-PROD-02` | Transición *gapless* entre pistas consecutivas | Silencio o discontinuidad `<= 5 ms` (sin *click* audible) | Test automatizado de continuidad PCM en `flumusic-core` (`ADR-002`) y validación en dispositivo `[verificar]` |
| `AC-PROD-03` | Desfase de letras sincronizadas (`SCR-05`) | Error absoluto `<= 120 ms` respecto al audio reproducido | Test de reloj con `output_latency_ms` simulado y prueba manual con Bluetooth `[verificar]` |
| `AC-PROD-04` | Fluidez de UI en `SCR-04` y `SCR-05` | `>= 58 FPS` en p95 (tasa de *jank* `< 3%` de frames > 16.6 ms) `[verificar]` | Flutter DevTools / `dumpsys gfxinfo` durante 60 s de reproducción |
| `AC-PROD-05` | Reproducción en segundo plano bajo Doze mode | `>= 60 min` continuos con pantalla apagada y `0` cortes no inducidos por red `[verificar]` | Prueba en dispositivo real con `adb shell dumpsys deviceidle force-idle` |
| `AC-PROD-06` | Pausa ante `ACTION_AUDIO_BECOMING_NOISY` | Detención de salida de audio en `<= 100 ms` `[verificar]` | Prueba instrumentada / desconexión física de Bluetooth y jack |
| `AC-PROD-07` | Cobertura de estados UI en pantallas Stitch | `100%` de las 7 pantallas (`SCR-01`–`SCR-07`) con tests automatizados para los 4 estados (28 casos mínimos) | `flutter test` en CI (`SPEC-CICD-01`) |
| `AC-PROD-08` | Uso de memoria RSS | `<= 180 MB` en primer plano (`SCR-04`) y `<= 75 MB` en segundo plano `[verificar]` | `adb shell dumpsys meminfo` tras 30 min de reproducción |
