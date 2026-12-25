---
id: ADR-002
title: Motor de Audio en Rust, Gapless y Ciclo de Vida Android
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-001
impacts:
  - ADR-003
  - SPEC-CONTRACT-01
  - SPEC-CICD-01
  - GRAPH-00
---

# ADR-002: Motor de Audio en Rust, Gapless y Ciclo de Vida Android

## 1. Resumen de entregables (R1)

Este ADR define la arquitectura del motor de audio dentro de `flumusic-core`:

1. Decodificación en Rust, *ring buffer* lock-free en hilo dedicado y salida nativa Android vía **Oboe / AAudio** `[verificar]`.
2. Diseño de precarga para reproducción **gapless** real entre pistas consecutivas.
3. Integración con restricciones de Android real (`minSdk 29`, Doze mode, foco de audio, Bluetooth y `output_latency_ms`).
4. Punto de inserción desacoplado para cadena DSP/ecualizador en v2+ sin sobreingeniería en v1.
5. Confrontación de alternativas (R3), condición de reversión (R5) y criterios medibles (R9).

---

## 2. Criterios de decisión (R2, R4)

- **Primer criterio**: Cero cortes (*xruns*), cero *clicks* en transiciones *gapless* y estabilidad sostenida `>= 60 min` bajo Doze mode en Android 10+.
- **Segundo criterio**: Independencia total del motor respecto a proveedores (`ADR-003`) y UI (`ADR-001`), permitiendo alcanzar cobertura de pruebas `>= 95%` en `flumusic-core` sin requerir un emulador Android para validar la lógica PCM y la máquina de estados (`SPEC-CICD-01`).
- **Tercer criterio**: Seguridad en tiempo real en el hilo de salida de audio: cero asignaciones dinámicas (`malloc`), cero locks bloqueantes (`Mutex`) y cero I/O de red/disco dentro del callback de audio.

---

## 3. Alternativas confrontadas (R3)

| Dimensión | Opción A (Elegida): Motor completo en Rust (`symphonia` + ring buffer SPSC + Oboe/AAudio `[verificar]`) | Opción B: Android Media3 / ExoPlayer en Kotlin | Opción C: `rodio` / `cpal` básico sin hilo de precarga dedicado |
| --- | --- | --- | --- |
| Reproducción *gapless* | Control exacto a nivel de muestras PCM en el *ring buffer*; concatenación continua sin cerrar el stream de salida. | Soporta *gapless* nativamente, pero acopla decodificación, caché, cola y errores al stack Kotlin/Android. | No garantiza *gapless* entre pistas con distinta tasa de muestreo o streams HTTP con latencia variable. |
| Testabilidad en `flumusic-core` (`>= 95%`) | Toda la máquina de estados, *ring buffer*, *gapless* y DSP se prueba en CI Linux con un *sink* PCM simulado. | La lógica central de reproducción queda fuera de Rust; difícil de cubrir al `95%` sin instrumentación Android pesada. | Testable, pero carece de control fino sobre precarga y latencia Bluetooth. |
| Extensibilidad DSP/EQ en v2+ | Punto de inserción directo sobre buffer PCM `f32` (`DspProcessor`). | Requiere escribir `AudioProcessor` en Kotlin/JNI duplicando lógica fuera de Rust. | Posible, pero con riesgo de *underruns* al no separar estrictamente decodificación de callback. |
| Riesgo de compatibilidad Android | Requiere validar comportamiento de AAudio/Oboe en fabricantes Android 10–11 `[verificar]`. | Altamente probado en el ecosistema Android (principal ventaja de Opción B). | Alto riesgo de *xruns* y mal manejo de cambios de dispositivo Bluetooth. |

### Decisión

Se adopta la **Opción A**: motor de audio en Rust dentro de `flumusic-core` compuesto por:
- **Demuxer y decodificador**: `symphonia` (soporte para Opus/WebM, AAC/MP4, FLAC y MP3 en Rust puro `[verificar]` cobertura exacta de códecs Opus en contenedor WebM/Matroska de YouTube y necesidad de crate complementario si faltara).
- **Resampler opcional**: conversión a la frecuencia nativa del dispositivo Android (típicamente `48 kHz`) cuando la pista siguiente difiere de la actual `[verificar]` `rubato` para calidad y costo de CPU en ARMv7/ARM64.
- **Salida de audio Android**: **Oboe** (AAudio en Android 10+ con respaldo automático de Oboe a OpenSL ES si el dispositivo reporta fallo de AAudio) mediante binding Rust (`oboe-rs` o `cpal` con backend Oboe `[verificar]` mantenimiento activo y soporte de `calculateLatencyMillis`).

---

## 4. Arquitectura de hilos, *ring buffer* y precarga *gapless*

### 4.1 Separación estricta de hilos

1. **Hilo de red / lectura de stream (async runtime)**: descarga fragmentos HTTP del `StreamSource` activo (`ADR-003`) hacia un buffer de entrada acotado (`2 MB` por pista activa + `2 MB` para pista precargada, techo `<= 4 MB` en RAM).
2. **Hilo decodificador dedicado (prioridad normal-alta)**: decodifica paquetes a PCM `f32` intercalado (`48 kHz`, estéreo), ejecuta `DspProcessor::process` y escribe bloques en el *ring buffer* lock-free SPSC (`rtrb` o `ringbuf` `[verificar]`).
3. **Callback de audio en tiempo real (Oboe/AAudio)**: únicamente lee muestras desde el *ring buffer* SPSC, aplica multiplicador de volumen/atenuación atómico (`AtomicU32` para *ducking* y *fade* de pausa de `10 ms` sin *click*) y entrega el buffer al SO. Si el *ring buffer* se queda vacío, escribe silencio (`0.0`) y señala un contador atómico de *underrun* sin bloquear jamás.

### 4.2 Dimensionamiento del *ring buffer*

- Formato interno canónico: `48_000 Hz`, `2 canales`, `f32` (`4 bytes/muestra`) = `384_000 bytes/s` (`~375 KiB/s`).
- Capacidad fija del *ring buffer*: **`2.0 segundos` (`768 KiB`)** `[verificar]` equilibrio óptimo entre resistencia a Doze mode y latencia de *seek*.
- Al ejecutar `seek(position_ms)`: se vacía el *ring buffer* mediante señal atómica de generación, se reposiciona el decodificador y se reanuda el llenado con objetivo de recuperación `<= 150 ms` sobre datos ya en buffer de red.

### 4.3 Algoritmo de precarga *gapless*

1. Cuando la pista activa alcanza `duration_ms - position_ms <= 15_000 ms` (o `position_ms >= 70%` en pistas menores a `20 s`), el motor consulta la siguiente pista en `AudioQueue` (`SPEC-CONTRACT-01`).
2. Se solicita su `StreamSource` a `AudioSourceProvider` (`ADR-003`), se valida que `expires_at_epoch_ms` tenga al menos `300 s` de vigencia y se abre el decodificador secundario en paralelo.
3. Al llegar al último frame válido de la pista actual (respetando *encoder delay* / *padding* del contenedor para evitar silencios artificiales `[verificar]` soporte en `symphonia`), el hilo decodificador cambia inmediatamente al decodificador secundario y continúa escribiendo muestras PCM en el mismo *ring buffer* sin cerrar ni reconfigurar el stream Oboe/AAudio.
4. En el límite exacto de muestras se emite la transición de `current_track` y `queue_index` en `PlaybackState`.

---

## 5. Anclaje a Android real (R2)

| Escenario Android | Comportamiento obligatorio del motor |
| --- | --- |
| **Doze mode (`minSdk 29`)** | El módulo Kotlin (`ADR-001`) mantiene `ForegroundService` (`mediaPlayback`) y adquiere `PARTIAL_WAKE_LOCK` solo en estados `Loading`, `Buffering` y `Playing`; se libera tras `5 s` en `Paused`/`Idle`/`Ended` para no drenar batería. |
| **Foco de audio** | `AUDIOFOCUS_LOSS` -> pausa inmediata + *fade-out* `10 ms`. `AUDIOFOCUS_LOSS_TRANSIENT` -> pausa con marca para reanudar al recibir `AUDIOFOCUS_GAIN`. `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` -> factor de volumen `0.20` (`-14 dB`) y `audio_focus_ducked = true` (`SPEC-CONTRACT-01`). |
| **Desconexión Bluetooth / auriculares (`ACTION_AUDIO_BECOMING_NOISY`)** | Pausa inmediata en `<= 100 ms`, limpieza del callback con rampa corta y transición a `PlaybackStatus::Paused`. |
| **Latencia Bluetooth A2DP** | Al abrir o reconectar un dispositivo de salida, se consulta la latencia estimada (`Oboe::calculateLatencyMillis` `[verificar]` o estimación por tipo de dispositivo Android `AudioDeviceInfo`) y se publica en `PlaybackState.output_latency_ms` para compensar `SCR-05` (`SPEC-PRODUCT-01`). |
| **Cambio de ruta de audio / desconexión de stream Oboe** | Ante `ErrorDisconnected` de Oboe (cambio altavoz <-> Bluetooth), reabrir el stream en hilo supervisor preservando `position_ms` sin reiniciar la pista ni perder el *ring buffer*. |

---

## 6. Punto de inserción futuro para DSP / ecualizador

Se define un trait interno en `flumusic-core::audio`:

```rust
pub trait DspProcessor: Send {
    fn process(&mut self, interleaved_pcm: &mut [f32], sample_rate_hz: u32, channels: u16);
    fn reset(&mut self);
}
```

- Se ejecuta en el **hilo decodificador** justo antes de empujar bloques al *ring buffer*, garantizando que el callback de tiempo real nunca ejecute DSP pesado ni asigne memoria.
- En v1, la única implementación es `NoOpDspProcessor` (*pass-through* de costo cero). No se expone configuración de ecualizador en `SPEC-PRODUCT-01`.

---

## 7. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Control total en Rust permite *gapless* real y `>= 95%` de cobertura en CI Linux. | Comportamiento dispar de AAudio en dispositivos Android 10–11 de distintos fabricantes. | Usar **Oboe** con fallback automático a OpenSL ES y registrar telemetría local de *xruns* durante pruebas en hardware real `[verificar]`. |
| *Ring buffer* SPSC de `2.0 s` (`768 KiB`) absorbe picos de latencia bajo Doze mode. | Retardo perceptible si no se vacía correctamente al hacer *seek* o pausa. | Índice atómico de generación para descartar buffer en `< 1 ms` al hacer *seek* y rampa de volumen de `10 ms` en el callback al pausar. |
| Decodificación en Rust puro reduce dependencias C/C++ nativas complejas (FFmpeg). | Contenedor o perfil de códec específico de YouTube no soportado por `symphonia`. | Validar matriz real de streams Opus/AAC de YouTube al inicio de M1 `[verificar]` antes de cerrar el decodificador. |
| Hook `DspProcessor` deja lista la arquitectura para ecualizador v2+. | Tentación de añadir filtros complejos en v1 aumentando superficie de bugs. | Prohibir filtros activos en v1; solo `NoOpDspProcessor` más un procesador *mock* en tests unitarios. |

---

## 8. Condición concreta de reversión (R5)

Se revertirá la capa de salida/decodificación a la **Opción B (Android Media3 / ExoPlayer en el módulo Kotlin)** si se cumple cualquiera de estas condiciones durante M1–M3:

1. En pruebas en dispositivo real Android 10–12 con auriculares Bluetooth A2DP, el motor Oboe/AAudio presenta más de `1` *underrun* audible cada `10 minutos` de reproducción continua bajo Doze mode sin solución en `14 días`.
2. `symphonia` no logra decodificar sin errores al menos el `99%` de los streams de audio principales (Opus/AAC) devueltos por YouTube `[verificar]`.

**Ruta de reversión**: mantener intactos `SPEC-CONTRACT-01`, `AudioQueue`, `MetadataSyncProvider` y `LyricsProvider` en `flumusic-core`, reemplazando únicamente el *sink* de reproducción detrás del trait interno `AudioOutputBackend`.

---

## 9. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-ADR2-01` | Discontinuidad *gapless* entre pistas consecutivas | `<= 5 ms` y `0` picos de amplitud anómalos en frontera PCM | Test automatizado de flujo PCM continuo en `flumusic-core` |
| `AC-ADR2-02` | Memoria fija del pipeline de audio | `<= 5 MB` totales (`768 KiB` ring buffer + `<= 4 MB` buffers de red) | Test unitario de cotas y perfilado `dumpsys meminfo` `[verificar]` |
| `AC-ADR2-03` | Seguridad de tiempo real en callback | `0` asignaciones y `0` locks bloqueantes en función callback | Revisión de código y test de estrés de productor/consumidor |
| `AC-ADR2-04` | Estabilidad en Doze mode | `>= 60 min` continuos con `0` *xruns* no causados por pérdida de red `[verificar]` | Prueba en dispositivo real con `dumpsys deviceidle force-idle` |
| `AC-ADR2-05` | Respuesta a *ducking* y `BECOMING_NOISY` | Atenuación `-14 dB` aplicada en `<= 50 ms`; pausa por desconexión en `<= 100 ms` `[verificar]` | Test unitario de máquina de estados + prueba en dispositivo |
