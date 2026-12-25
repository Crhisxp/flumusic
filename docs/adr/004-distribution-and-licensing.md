---
id: ADR-004
title: Distribución mediante GitHub Releases, Firma de APK y Licencia GPL-3.0
status: approved
depends_on:
  - SPEC-PRODUCT-01
  - ADR-003
impacts:
  - SPEC-CICD-01
  - GRAPH-00
---

# ADR-004: Distribución mediante GitHub Releases, Firma de APK y Licencia GPL-3.0

## 1. Resumen de entregables (R1)

Este ADR fija el modelo legal, de firma criptográfica y de distribución de **Flumusic**:

1. Adopción de la licencia **GNU General Public License v3.0 (`GPL-3.0`)** con condición explícita de reversión a `Apache-2.0` (R5).
2. Estrategia de firma de APK Android (v2/v3) y distribución oficial mediante **GitHub Releases**.
3. Documentación transparente de los límites técnicos y de políticas frente a **YouTube** y **Google Play Store**.
4. Confrontación de alternativas (R3), riesgos con mitigación (R8) y criterios medibles (R9).

---

## 2. Criterios de decisión (R4)

- **Primer criterio**: Transparencia total frente a los usuarios sobre el origen del binario, la licencia de software libre y las restricciones reales de las políticas de Google Play respecto a YouTube.
- **Segundo criterio**: Cadena de suministro verificable: cada APK publicado debe compilarse en CI desde un tag git inmutable (`SPEC-CICD-01`), firmarse con un único keystore protegido y acompañarse de `SHA256SUMS.txt`.
- **Tercer criterio**: Garantizar que las derivaciones de Flumusic mantengan su código abierto bajo copyleft fuerte (`GPL-3.0`), conservando una vía limpia de reversión si en el futuro se requiere integrar un SDK propietario.

---

## 3. Alternativas confrontadas (R3)

| Dimensión | Opción A (Elegida): GPL-3.0 + APK firmado en GitHub Releases | Opción B: Apache-2.0 / MIT + Google Play Store | Opción C: Publicación exclusiva en F-Droid desde v1 |
| --- | --- | --- | --- |
| Viabilidad con proveedor YouTube en segundo plano (`ADR-003`) | Alta: GitHub Releases permite distribuir el código y el APK firmado sin censura preventiva de tienda, documentando responsabilidades del usuario. | **Inviable en v1**: Google Play rechaza o suspende apps que reproducen audio de YouTube en segundo plano fuera de APIs oficiales `[verificar]` políticas vigentes de Google Play. | Viable, pero F-Droid exige compilación reproducible completa desde sus propios servidores (Rust + Flutter + NDK añade fricción inicial alta `[verificar]`). |
| Protección copyleft | Fuerte (`GPL-3.0`): obliga a publicar cambios de forks distribuidos. | Permisiva: permite forks cerrados propietarios sin retorno al proyecto. | Compatible con `GPL-3.0`, pero retrasa el ciclo de publicación de parches rápidos ante cambios de YouTube (`ADR-003`). |
| Velocidad de entrega de parches críticos | Minutos tras crear un tag `v*.*.*` mediante GitHub Actions (`SPEC-CICD-01`). | Revisión manual de tienda (`1–7 días`) más riesgo de rechazo permanente de cuenta. | Ciclo de construcción y publicación de índice de F-Droid (`2–7 días` `[verificar]`). |

### Decisión

Se adopta la **Opción A**: licencia **GPL-3.0** con distribución oficial de APK firmado en **GitHub Releases**. (F-Droid puede evaluarse en v2+ como canal secundario adicional una vez estabilizada la compilación reproducible, sin bloquear v1).

---

## 4. Transparencia de límites frente a YouTube y Google Play

1. **Políticas de Google Play Store**: las políticas de *Device and Network Abuse* de Google Play prohíben aplicaciones que accedan a streams de YouTube para reproducción en segundo plano sin usar el SDK oficial ni autorización expresa `[verificar]` texto vigente de Google Play Developer Policy. En consecuencia, **Flumusic v1 no se publicará en Google Play Store**.
2. **Términos de servicio de YouTube**: la extracción directa de streams de audio desde el cliente (`ADR-003`) puede entrar en conflicto con los Términos de Servicio de YouTube y está sujeta a interrupciones técnicas sin previo aviso (bloqueos por IP, cambios de firma o requisitos de *poToken* `[verificar]`).
3. **Posición del proyecto**: Flumusic es un cliente de software libre de propósito general con proveedores desacoplados (`ADR-003`), sin fines de lucro, sin anuncios ni monetización. El proyecto no aloja, redistribuye ni almacena contenido multimedia con derechos de autor. Cada usuario es responsable del cumplimiento de las leyes y términos aplicables en su jurisdicción.
4. **Cumplimiento GPL-3.0**:
   - Archivo `LICENSE` oficial en la raíz del repositorio.
   - Visibilidad de la licencia y enlace al código fuente en `SCR-07` (`SPEC-PRODUCT-01`).
   - Cada release en GitHub corresponde a un tag git con el código fuente exacto utilizado para compilar el APK.
   - Verificación de compatibilidad de licencias de crates Rust y paquetes Dart/Kotlin antes de v1.0.0 (`cargo-deny` `[verificar]` configuración en CI).

---

## 5. Estrategia de firma de APK y gestión de keystore

- **Esquema de firma**: APK Signature Scheme **v2 + v3** (obligatorio para integridad completa y compatibilidad con Android 10+ / `minSdk 29`).
- **Artefactos por release**:
  - `flumusic-<version>-arm64-v8a.apk` (principal para dispositivos Android 10+ modernos).
  - `flumusic-<version>-armeabi-v7a.apk` (compatibilidad con dispositivos 32-bit Android 10+ `[verificar]` cuota necesaria).
  - `flumusic-<version>-universal.apk` (respaldo).
  - `SHA256SUMS.txt` con sumas de verificación SHA-256 de todos los binarios.
- **Custodia del keystore**:
  - Generado localmente una sola vez (`RSA 4096` o `ECDSA`, validez `25 años`) y respaldado cifrado offline fuera de GitHub.
  - Nunca se commitea al repositorio (protegido por `.gitignore`).
  - Cargado únicamente como secretos de repositorio en el entorno protegido `release` de GitHub Actions (`SPEC-CICD-01`).

---

## 6. Ventajas y riesgos pareados con mitigación (R8)

| Ventaja | Riesgo asociado | Mitigación explícita |
| --- | --- | --- |
| Distribución directa en GitHub Releases permite parches rápidos ante cambios de YouTube. | Menor fricción de instalación que Google Play (usuario debe habilitar instalación de orígenes desconocidos y actualizar manualmente). | Publicar `SHA256SUMS.txt`, instrucciones claras en README y comprobación opcional de nueva versión contra la API de GitHub Releases en v2+ (sin auto-descarga opaca). |
| Firma centralizada en CI asegura integridad y trazabilidad de cada APK. | Pérdida del keystore impide actualizar instalaciones existentes sin desinstalar primero. | Respaldo cifrado offline del keystore y documentación del procedimiento de recuperación; verificación automática con `apksigner verify` en cada release (`SPEC-CICD-01`). |
| Licencia `GPL-3.0` protege al proyecto frente a clones cerrados. | Incompatibilidad con posibles SDKs propietarios (Qobuz/Tidal) o dependencias con licencias incompatibles. | Auditar licencias de dependencias antes de v1 y preservar la condición de reversión a `Apache-2.0` (Sección 7) controlando la titularidad de contribuciones. |

---

## 7. Condición concreta de reversión (R5)

La licencia **GPL-3.0** se revertirá o migrará a **Apache-2.0** si se cumple cualquiera de las siguientes condiciones:

1. En v2+ se requiere enlazar un **SDK propietario** oficial (por ejemplo, SDK comercial de Qobuz o Tidal) cuyos términos sean legalmente incompatibles con el copyleft de GPL-3.0.
2. Se decide publicar una variante oficial en **Google Play Store** (sin el adaptador de YouTube) que requiera compatibilidad con librerías o acuerdos comerciales incompatibles con GPL-3.0.

**Ruta de reversión**: mientras el autor sea titular único del código (o mediante consentimiento escrito de todos los contribuidores externos previo a aceptar PRs), se re-licencia el repositorio a `Apache-2.0` en un commit explícito de cambio de licencia, manteniendo intacta toda la arquitectura técnica (`ADR-001`, `ADR-002`, `ADR-003`).

---

## 8. Criterios de aceptación medibles (R9)

| ID | Métrica | Umbral obligatorio | Método de verificación |
| --- | --- | --- | --- |
| `AC-ADR4-01` | Verificación criptográfica de APKs publicados | `100%` de APKs pasan `apksigner verify --verbose` con esquema v2/v3 | Log del workflow `release.yml` (`SPEC-CICD-01`) |
| `AC-ADR4-02` | Integridad de publicación en GitHub Releases | `100%` de APKs coinciden con `SHA256SUMS.txt` publicado | `sha256sum -c SHA256SUMS.txt` |
| `AC-ADR4-03` | Seguridad de secretos de firma | `0` archivos `.jks`, `.keystore` o `key.properties` rastreados en git | `.gitignore` + verificación en PR |
| `AC-ADR4-04` | Cumplimiento formal GPL-3.0 | Archivo `LICENSE` oficial presente en raíz y visible en `SCR-07`; `0` dependencias con licencia incompatible `[verificar]` | Revisión de `LICENSE`, widget test de `SCR-07` y auditoría de licencias |
