import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/theme.dart';

/// Bandeau discret affiché quand le document contient des pages scannées (sans texte) :
/// propose la reconnaissance de texte (OCR) et montre son avancement.
class OcrBanner extends StatelessWidget {
  const OcrBanner({
    super.key,
    required this.scannedPages,
    required this.running,
    required this.done,
    required this.total,
    required this.status,
    required this.onRun,
    required this.onDismiss,
  });

  final int scannedPages;
  final bool running;
  final int done;
  final int total;

  /// Texte d'état pendant l'opération (« Téléchargement des modèles… », « Page 2 sur 5… »).
  final String status;
  final VoidCallback onRun;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final plural = scannedPages > 1;
    return Material(
      color: palette.surface,
      elevation: 3,
      shadowColor: Colors.black26,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: BorderSide(color: palette.border),
      ),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 620),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 8, 6, 8),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Icon(LucideIcons.scanText, size: 18, color: DawalColors.brand),
                  const SizedBox(width: 10),
                  Flexible(
                    child: Text(
                      running
                          ? status
                          : 'Ce document contient $scannedPages page${plural ? 's' : ''} '
                                'scannée${plural ? 's' : ''}.',
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  const SizedBox(width: 12),
                  if (!running) ...[
                    TextButton(onPressed: onRun, child: const Text('Reconnaître le texte (OCR)')),
                    IconButton(tooltip: 'Masquer', onPressed: onDismiss, icon: const Icon(LucideIcons.x, size: 16)),
                  ] else
                    const Padding(
                      padding: EdgeInsets.all(10),
                      child: SizedBox.square(dimension: 16, child: CircularProgressIndicator(strokeWidth: 2)),
                    ),
                ],
              ),
              if (running)
                Padding(
                  padding: const EdgeInsets.only(top: 6, right: 8, bottom: 2),
                  child: LinearProgressIndicator(
                    value: total > 0 ? done / total : null,
                    minHeight: 3,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Demande l'accord avant de télécharger les modèles OCR (connexion parfois lente ou instable).
Future<bool> confirmOcrModelsDownload(BuildContext context, int totalBytes) async {
  final mo = (totalBytes / 1e6).toStringAsFixed(0);
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      icon: const Icon(LucideIcons.download, size: 32, color: DawalColors.brand),
      title: const Text('Télécharger les modèles OCR ?'),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 440),
        child: Text(
          'La reconnaissance de texte utilise deux modèles (environ $mo Mo), téléchargés une '
          'seule fois. Ensuite, tout fonctionne hors ligne, sur votre ordinateur.\n\n'
          'Les caractères accentués et l\'écriture arabe ne sont pas encore reconnus.',
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Annuler')),
        FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Télécharger')),
      ],
    ),
  );
  return ok ?? false;
}
