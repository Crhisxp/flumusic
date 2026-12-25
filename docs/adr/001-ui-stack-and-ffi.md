---
id: ADR-001
title: Stack de UI, FFI y Puente Nativo Android
status: approved
depends_on:
  - SPEC-PRODUCT-01
impacts:
  - ADR-002
  - SPEC-CONTRACT-01
  - SPEC-CICD-01
  - GRAPH-00
---

# ADR-001: Stack de UI, FFI y Puente Nativo Android

## 1. Resumen de entregables (R1)

Este ADR establece la arquitectura de presentación y fronteras nativas de **Flumusic** para **Android 10+ (`minSdk 29`)**:

1. Selección de **Flutter + Flutter Rust Bridge (FRB)** más un **módulo nativo mínimo en Kotlin** exclusivamente para servicios de sistema Android.
2. Comparativa formal frente a **Kotlin/Jetpack Compose + UniFFI** y descarte fundamentado de **Tauri v2**.
3. Estrategia técnica de renderizado de *motion blur* dinámico y superficies *glass* en Android 10–11 sin degradar FPS ni RAM.
4. Condición concreta de reversión (R5) y criterios de aceptación medibles (R9).

---

## 2. Contexto y criterios de decisión (R2, R4)

Flumusic requiere una interfaz estilo Apple Music (`SCR-04` con *motion blur* dinámico derivado de la carátula, *glass* controlado y `SCR-05` con letras sincronizadas animadas según `SPEC-PRODUCT-01`), ejecutándose sobre **Android 10+ (`minSdk 29`)** y comunicada con el núcleo de dominio/audio en Rust (`flumusic-core`, `ADR-002`, `SPEC-CONTRACT-01`).

- **Primer criterio**: Control determinista de animaciones a `60 FPS`, shaders/blur y sistema de tokens de diseño exportados desde **Google Stitch** en dispositivos Android 10–11 (API 29–30), donde no existe `android.graphics.RenderEffect` (introducido en Android 12 / API 31).
- **Segundo criterio**: Fricción mínima en la frontera FFI con Rust (`SPEC-CONTRACT-01`), con soporte nativo para `Stream<PlaybackState>` asíncrono y generación automática de bindings sin escribir código JNI manual.
- **Tercer criterio**: Integración fiable y mínima con el ciclo de vida real de Android (`ForegroundService` de tipo `mediaPlayback`, `MediaSession`, foco de audio y eventos Bluetooth AVRCP / `ACTION_AUDIO_BECOMING_NOISY`).

---

## 3. Alternativas confrontadas (R3)

| Dimensión | Opción A (Elegida): Flutter + FRB + Kotlin mínimo | Opción B: Kotlin / Jetpack Compose + UniFFI | Opción C (Descartada): Tauri v2 (WebView Android) |
| --- | --- | --- | --- |
| Renderizado *motion blur* en Android 10–11 (`minSdk 29`) | Motor gráfico propio (Impeller/Skia `[verificar]` en API 29–30) independiente de `RenderEffect` del SO; shaders y blur consistentes desde API 29. | `Modifier.blur()` solo funciona de forma nativa en Android 12+ (API 31+); en Android 10–11 exige *fallback* manual con RenderScript (deprecado) o Toolkit/OpenGL. | Depende de Android System WebView (`backdrop-filter: blur`), con rendimiento inconsistente, alto consumo de RAM y *jank* en animaciones simultáneas `[verificar]`. |
| Frontera FFI con Rust | **Flutter Rust Bridge (FRB)** genera bindings tipados Dart/Rust, soporta `async` y `StreamSink` nativamente (`SPEC-CONTRACT-01`). | **UniFFI** es maduro para llamadas síncronas/asíncronas, pero requiere mayor código puente para flujos reactivos y callbacks complejos hacia Compose. | IPC basado en serialización JSON/WebView; mayor latencia y sobrecarga de memoria para actualizaciones continuas de progreso/letras. |
| Integración Android (`ForegroundService`, `MediaSession`, Bluetooth) | Módulo Kotlin mínimo y acotado en `app/android/` conectado vía `MethodChannel`/`EventChannel` (`<= 400` líneas objetivo). | Integración directa en el mismo lenguaje (ventaja clara frente a Opción A). | Requiere igualmente plugins Kotlin personalizados y sufre cierres agresivos del proceso WebView bajo presión de memoria (LMK). |
| Presupuesto de RAM en segundo plano | En segundo plano con actividad destruida, el `FlutterEngine` puede liberarse si el `ForegroundService` corre solo en Kotlin + Rust `[verificar]` arquitectura de ciclo de vida. | Menor huella base en segundo plano sin motor gráfico cargado. | WebView añade sobrecarga de memoria difícil de reducir bajo `75 MB` en dispositivos de 4 GB RAM. |

### Decisión

Se adopta la **Opción A: Flutter + Flutter Rust Bridge (FRB) + módulo nativo mínimo en Kotlin**.

- **Por qué no Opción C (Tauri v2)**: queda descartada por sobrecarga de WebView en Android 10–11, inconsistencia de `backdrop-filter` entre versiones de WebView del sistema y menor control sobre memoria y fluidez de `SCR-04`/`SCR-05`.
- **Por qué sobre Opción B (Compose + UniFFI)**: aunque Compose ofrece integración directa con APIs Android, la necesidad de soportar *motion blur* y *glass* consistentes en Android 10–11 (`minSdk 29`) más la ergonomía de `StreamSink<PlaybackState>` en FRB reducen el riesgo técnico del objetivo visual de `SPEC-PRODUCT-01`.

---

## 4. Responsabilidades estrictas del módulo nativo Kotlin

El código Kotlin en `app/android/` está estrictamente restringido a 4 responsabilidades de plataforma Android (ninguna lógica de negocio, cola, red ni decodificación):

1. **`ForegroundService` (`foregroundServiceType="mediaPlayback"`)**: mantiene vivo el proceso durante `Playing`/`Buffering` bajo Doze mode y publica la notificación `MediaStyle` con controles de transporte.
2. **`MediaSession` (MediaSessionCompat / Media3 session `[verificar]` dependencia mínima)**: expone metadatos (`title`, `artist`, `album`, `durationMs`, `artwork`) y procesa comandos de pantalla de bloqueo, auriculares cableados y Bluetooth AVRCP.
3. **Foco de audio (`AudioManager`)**: solicita/libera `AudioFocusRequest` (API 29+) y traduce `AUDIOFOCUS_LOSS`, `AUDIOFOCUS_LOSS_TRANSIENT`, `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` y `AUDIOFOCUS_GAIN` a eventos hacia `flumusic-core`.
4. **Eventos de salida y Bluetooth**: registra `BroadcastReceiver` para `ACTION_AUDIO_BECOMING_NOISY` (desconexión de auriculares/Bluetooth) y reporta cambios de ruta de salida (`AudioDeviceCallback`) para actualizar `output_latency_ms` (`SPEC-CONTRACT-01`).

Como parte integrante de estas 4 responsabilidades acotadas (y sin añadir lógica de negocio en Kotlin), el módulo expone un **punto de entrada mínimo Kotlin -> Rust** para despachar los comandos críticos de transporte y sistema (`Play`, `Pause`, `Next`, `Previous`, `BecomingNoisy`, `FocusLost`, `FocusDuck`, `FocusGain`) directamente hacia `flumusic-core` cuando la Activity Flutter está desconectada en segundo plano, reservando `MethodChannel` para sincronizar la UI cuando está adjunta (`SPEC-CONTRACT-01`, Sección 5.1).

---

## 5. Estrategia de *motion blur* y *glass* en Android 10–11 (`minSdk 29`)

Aplicar `BackdropFilter` a resolución nativa sobre una carátula `1000x1000` en cada frame degrada el rendimiento en GPUs móviles de gama media (Adreno 610 / Mali-G52). La estrategia obligatoria es:

1. **Pre-procesamiento con *downsampling***: al cambiar de pista, decodificar una copia reducida de la carátula (`64x64` px) y aplicar desenfoque una sola vez en una textura de fondo reutilizable, en lugar de recalcular blur de radio grande cada frame.
2. **Movimiento ambiental económico**: animar lentamente escala (`1.15x–1.35x`), rotación suave y desplazamiento de 2 capas de la textura pre-desenfocada con *cross-fade* al cambiar de pista (`motion.ambient = 1200ms` en `SPEC-PRODUCT-01`), evitando blur dinámico por frame sobre la portada completa.
3. **Presupuesto de *glass* controlado**: máximo `2` superficies translúcidas con `ImageFilter.blur` simultáneas en pantalla (ej. controles principales en `SCR-04` o `CMP-01`), con radio acotado (`sigma <= 16.0` `[verificar]` en GPU objetivo).
4. **Degradación automática**: si el dispositivo tiene activo el modo ahorro de batería (`PowerManager.isPowerSaveMode`) o `MediaQuery.disableAnimations`, se desactiva la animación ambiental y se sustituye el *glass* por superficie semitransparente sólida derivada de `accent.dynamic`.

---

## 6. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Consistencia visual de *motion blur* y *glass* desde Android 10 (`minSdk 29`) mediante Flutter. | Sobrecarga de RAM del motor Flutter cuando la app pasa a segundo plano. | Desacoplar el `ForegroundService` en Kotlin + `flumusic-core` para permitir que Android libere superficies gráficas de Flutter sin cortar el audio `[verificar]` en perfilado de memoria. |
| FRB elimina JNI manual y sincroniza tipos de `SPEC-CONTRACT-01`. | Rupturas entre versiones de `flutter_rust_bridge`, Flutter SDK y Android NDK. | Fijar versiones exactas en `Cargo.lock`, `pubspec.lock` y validar compilación cruzada Android en cada PR (`SPEC-CICD-01`). |
| Módulo Kotlin mínimo mantiene la base de código enfocada en Rust y Dart. | Complejidad al coordinar eventos de `MediaSession` cuando la Activity Flutter está destruida. | Diseñar el puente Kotlin -> Rust/Flutter de forma que los comandos de transporte críticos (`Play`, `Pause`, `Next`, `Previous`, `BecomingNoisy`) puedan invocar directamente al handle Rust en memoria si la UI no está adjunta `[verificar]` diseño de inicialización en M3. |

---

## 7. Condición concreta de reversión (R5)

Este ADR se revertirá hacia la **Opción B (Kotlin / Jetpack Compose + UniFFI)** si se cumple cualquiera de estas condiciones verificadas:

1. En pruebas sobre dispositivo real Android 10–11 (4 GB RAM, GPU gama media) durante M4, `SCR-04` o `SCR-05` registran `< 55 FPS` en p95 tras aplicar la estrategia de *downsampling* de la Sección 5.
2. El consumo de memoria RSS en segundo plano (actividad destruida) supera `110 MB` de forma sostenida por retención inevitable del motor Flutter `[verificar]`.
3. Una incompatibilidad de `flutter_rust_bridge` con el NDK/Flutter requerido por `minSdk 29` bloquea CI por más de `14 días` calendario sin corrección disponible.

**Ruta de reversión**: dado que `flumusic-core` no depende de Flutter ni de FRB (`SPEC-CONTRACT-01`), solo se reemplazan `crates/flumusic-ffi` (de FRB a UniFFI) y `app/` (de Flutter a Compose), reutilizando el 100% del motor de audio, proveedores y módulo de servicios Kotlin.

---

## 8. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-ADR1-01` | Rendimiento visual en `SCR-04`/`SCR-05` en Android 10–11 | `>= 58 FPS` en p95 (`< 3%` frames > 16.6 ms) `[verificar]` | `adb shell dumpsys gfxinfo` durante 60 s |
| `AC-ADR1-02` | Alcance acotado del módulo nativo Kotlin | `0` lógica de dominio/red/decodificación en Kotlin; exclusivamente las 4 responsabilidades de Sección 4 | Revisión estática de `app/android/` en PR |
| `AC-ADR1-03` | Latencia de comandos `MediaSession` / Bluetooth AVRCP | Respuesta de cambio de estado en `<= 150 ms` `[verificar]` | Prueba instrumentada con `adb shell cmd media_session dispatch` |
| `AC-ADR1-04` | Degradación bajo ahorro de batería | `0` animaciones ambientales activas cuando `isPowerSaveMode == true` | Widget test + prueba manual en dispositivo real `[verificar]` |
