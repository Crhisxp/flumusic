# Política de Seguridad

## Versiones soportadas

Actualmente reciben correcciones de seguridad las siguientes versiones de **Flumusic**:

| Versión | Soportada |
| --- | --- |
| `0.1.x` | Sí |
| `< 0.1.0` | No |

---

## Cómo reportar una vulnerabilidad

Por favor, **no reportes vulnerabilidades de seguridad en issues públicos**.

Envía un reporte privado mediante **GitHub Security Advisories**:

- https://github.com/Crhisxp/flumusic/security/advisories/new

Incluye, en la medida de lo posible:
- Descripción clara del problema y su impacto potencial.
- Versión de Flumusic, versión de Android y arquitectura (`arm64-v8a` / `armeabi-v7a`).
- Pasos para reproducir el problema o prueba de concepto mínima.
- Cualquier sugerencia de mitigación si la conoces.

### Tiempos de respuesta esperados

- **Acuse de recibo inicial**: hasta **72 horas**.
- **Evaluación y clasificación**: hasta **7 días**.
- **Publicación de parche o mitigación**: según severidad (prioridad alta para problemas críticos o exposición de datos/secretos).

---

## Garantías de privacidad y seguridad

- **Cero telemetría ni analytics**: Flumusic no incluye SDKs de seguimiento, analítica ni reportes automáticos de uso.
- **Almacenamiento 100% local**: tu biblioteca, historial y listas de reproducción permanecen exclusivamente en tu dispositivo en una base de datos **SQLite** local.
- **Redacción estricta en logs**: el núcleo y el logger redactan tokens, cookies, `visitorData` y URLs firmadas para evitar filtraciones accidentales en registros de diagnóstico.
- **Integridad de artefactos**: los APKs oficiales publicados en [GitHub Releases](https://github.com/Crhisxp/flumusic/releases) se compilan y firman en CI/CD desde tags inmutables e incluyen `SHA256SUMS.txt` para verificar su integridad:
  ```bash
  sha256sum -c --ignore-missing SHA256SUMS.txt
  ```
- **Auditoría continua de dependencias**: el pipeline de CI ejecuta `cargo audit` en cada pull request y push a `main`.
