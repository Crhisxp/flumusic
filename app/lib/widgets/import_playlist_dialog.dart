// ignore: deprecated_member_use
import 'package:flutter/cupertino.dart' show CupertinoIcons;
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../state/playback_error_formatter.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';

/// Shows a modal dialog to import a public YouTube, YouTube Music, or Spotify
/// playlist URL into the local library.
Future<PlaylistImportReport?> showImportPlaylistUrlDialog(
  BuildContext context, {
  required Future<PlaylistImportReport> Function(String url) onImport,
}) {
  return showDialog<PlaylistImportReport>(
    context: context,
    barrierDismissible: false,
    builder: (BuildContext dialogContext) {
      return ImportPlaylistUrlDialog(onImport: onImport);
    },
  );
}

/// Dialog for pasting a public playlist URL, monitoring import progress,
/// handling recoverable errors, and viewing the resulting import report.
class ImportPlaylistUrlDialog extends StatefulWidget {
  const ImportPlaylistUrlDialog({
    super.key,
    required this.onImport,
  });

  final Future<PlaylistImportReport> Function(String url) onImport;

  @override
  State<ImportPlaylistUrlDialog> createState() =>
      _ImportPlaylistUrlDialogState();
}

class _ImportPlaylistUrlDialogState extends State<ImportPlaylistUrlDialog> {
  final TextEditingController _urlController = TextEditingController();
  bool _isImporting = false;
  String? _errorMessage;
  PlaylistImportReport? _report;

  @override
  void dispose() {
    _urlController.dispose();
    super.dispose();
  }

  String? _validateUrl(String raw) {
    final String trimmed = raw.trim();
    if (trimmed.isEmpty) {
      return 'Ingresa una URL pública de YouTube, YouTube Music o Spotify.';
    }
    final Uri? uri = Uri.tryParse(trimmed);
    if (uri == null ||
        (uri.scheme != 'http' && uri.scheme != 'https') ||
        uri.host.isEmpty) {
      return 'La URL debe comenzar con http:// o https://.';
    }
    return null;
  }

  String _formatImportError(Object error) {
    final String sanitized = sanitizeErrorForLog(error).trim();
    final String lower = sanitized.toLowerCase();
    if (lower.contains('private') || lower.contains('privada')) {
      return 'Esta playlist parece ser privada. Configúrala como pública e inténtalo de nuevo.';
    }
    if (lower.contains('unsupported') || lower.contains('no soportada')) {
      return 'URL no soportada. Usa una playlist pública de YouTube, YouTube Music o Spotify.';
    }
    if (lower.contains('network') ||
        lower.contains('timeout') ||
        lower.contains('timed out') ||
        lower.contains('connection')) {
      return 'No se pudo conectar para leer la playlist. Revisa tu conexión e inténtalo de nuevo.';
    }
    final String cleaned = sanitized
        .replaceFirst(RegExp(r'^Exception:\s*'), '')
        .replaceFirst(RegExp(r'^AnyhowException\('), '')
        .replaceFirst(RegExp(r'\)$'), '')
        .trim();
    if (cleaned.isEmpty) {
      return 'No se pudo importar la playlist. Verifica la URL e inténtalo de nuevo.';
    }
    return cleaned;
  }

  Future<void> _submit() async {
    if (_isImporting) {
      return;
    }
    final String raw = _urlController.text;
    final String? validationError = _validateUrl(raw);
    if (validationError != null) {
      setState(() {
        _errorMessage = validationError;
      });
      return;
    }

    setState(() {
      _isImporting = true;
      _errorMessage = null;
    });

    try {
      final PlaylistImportReport report = await widget.onImport(raw.trim());
      if (!mounted) {
        return;
      }
      setState(() {
        _isImporting = false;
        _report = report;
      });
    } catch (error) {
      if (!mounted) {
        return;
      }
      setState(() {
        _isImporting = false;
        _errorMessage = _formatImportError(error);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final PlaylistImportReport? report = _report;
    if (report != null) {
      return _buildReportDialog(context, report);
    }
    return _buildInputDialog(context);
  }

  Widget _buildInputDialog(BuildContext context) {
    return AlertDialog(
      backgroundColor: FlumusicColors.surfaceContainer,
      title: const Text('Importar playlist por URL'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            const Text(
              'Pega una URL pública de YouTube, YouTube Music o Spotify.',
              style: FlumusicTypography.bodySm,
            ),
            const SizedBox(height: FlumusicSpacing.md),
            TextField(
              key: const ValueKey<String>('import_playlist_url_field'),
              controller: _urlController,
              enabled: !_isImporting,
              autofocus: true,
              keyboardType: TextInputType.url,
              textInputAction: TextInputAction.done,
              decoration: const InputDecoration(
                hintText: 'https://open.spotify.com/playlist/...',
                prefixIcon: Icon(CupertinoIcons.link),
              ),
              onChanged: (_) {
                if (_errorMessage != null) {
                  setState(() {
                    _errorMessage = null;
                  });
                }
              },
              onSubmitted: (_) => _submit(),
            ),
            if (_isImporting) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.md),
              const Row(
                children: <Widget>[
                  SizedBox(
                    width: 18.0,
                    height: 18.0,
                    child: CircularProgressIndicator(strokeWidth: 2.0),
                  ),
                  SizedBox(width: FlumusicSpacing.sm + 4.0),
                  Expanded(
                    child: Text(
                      'Importando y emparejando pistas...',
                      style: FlumusicTypography.bodySm,
                    ),
                  ),
                ],
              ),
            ],
            if (_errorMessage != null) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.sm + 4.0),
              Text(
                _errorMessage!,
                key: const ValueKey<String>('import_playlist_error_text'),
                style: FlumusicTypography.bodySm.copyWith(
                  color: FlumusicColors.error,
                ),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: _isImporting ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          key: const ValueKey<String>('import_playlist_submit_button'),
          onPressed: _isImporting ? null : _submit,
          child: const Text('Importar'),
        ),
      ],
    );
  }

  Widget _buildReportDialog(
    BuildContext context,
    PlaylistImportReport report,
  ) {
    final List<String> previewNotFound =
        report.notFoundTitles.take(5).toList(growable: false);
    final int remainingNotFound =
        report.notFoundTitles.length - previewNotFound.length;

    return AlertDialog(
      backgroundColor: FlumusicColors.surfaceContainer,
      title: const Text('Importación completada'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              report.playlist.name,
              style: FlumusicTypography.titleMd,
            ),
            if (report.sourceName.trim().isNotEmpty) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.xs),
              Text(
                'Origen: ${report.sourceName}',
                style: FlumusicTypography.bodySm,
              ),
            ],
            const SizedBox(height: FlumusicSpacing.md),
            Row(
              children: <Widget>[
                Expanded(
                  child: _ReportStatTile(
                    label: 'Importadas',
                    value: report.importedCount,
                    color: FlumusicColors.accent,
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.sm),
                Expanded(
                  child: _ReportStatTile(
                    label: 'Omitidas',
                    value: report.skippedCount,
                    color: FlumusicColors.onSurfaceVariant,
                  ),
                ),
                const SizedBox(width: FlumusicSpacing.sm),
                Expanded(
                  child: _ReportStatTile(
                    label: 'No encontradas',
                    value: report.notFoundCount,
                    color: report.notFoundCount > 0
                        ? FlumusicColors.error
                        : FlumusicColors.onSurfaceVariant,
                  ),
                ),
              ],
            ),
            if (previewNotFound.isNotEmpty) ...<Widget>[
              const SizedBox(height: FlumusicSpacing.md),
              const Text(
                'No encontradas:',
                style: FlumusicTypography.labelMd,
              ),
              const SizedBox(height: FlumusicSpacing.xs),
              for (final String title in previewNotFound)
                Padding(
                  padding: const EdgeInsets.only(bottom: 4.0),
                  child: Text(
                    '• $title',
                    style: FlumusicTypography.bodySm,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              if (remainingNotFound > 0)
                Text(
                  'y $remainingNotFound más...',
                  style: FlumusicTypography.labelSm.copyWith(
                    color: FlumusicColors.muted,
                  ),
                ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        FilledButton(
          key: const ValueKey<String>('import_playlist_done_button'),
          onPressed: () => Navigator.of(context).pop(report),
          child: const Text('Listo'),
        ),
      ],
    );
  }
}

class _ReportStatTile extends StatelessWidget {
  const _ReportStatTile({
    required this.label,
    required this.value,
    required this.color,
  });

  final String label;
  final int value;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: FlumusicSpacing.xs,
        vertical: FlumusicSpacing.sm,
      ),
      decoration: BoxDecoration(
        color: FlumusicColors.surfaceContainerLow,
        borderRadius: BorderRadius.circular(FlumusicRadius.base),
        border: Border.all(color: FlumusicColors.glassBorder),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Text(
            '$value',
            style: FlumusicTypography.tabular(
              FlumusicTypography.headlineMd.copyWith(color: color),
            ),
          ),
          const SizedBox(height: 2.0),
          Text(
            label,
            style: FlumusicTypography.labelSm.copyWith(
              color: FlumusicColors.onSurfaceVariant,
              fontSize: 11.0,
            ),
            textAlign: TextAlign.center,
            maxLines: 2,
          ),
        ],
      ),
    );
  }
}
