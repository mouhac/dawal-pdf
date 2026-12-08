import 'package:file_selector/file_selector.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:material_ui/material_ui.dart';

const pdfTypeGroup = XTypeGroup(label: 'Documents PDF', extensions: ['pdf']);

/// Nom de fichier sans le dossier (gère les séparateurs Windows et Unix).
String baseName(String path) => path.split(RegExp(r'[\\/]')).last;

/// Message lisible à partir d'une erreur Rust (anyhow) ou Dart.
String errorText(Object e) {
  if (e is AnyhowException) return e.message;
  return e.toString();
}

void showError(BuildContext context, Object e) {
  ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(
      content: Text(errorText(e)),
      backgroundColor: Theme.of(context).colorScheme.error,
      behavior: SnackBarBehavior.floating,
    ),
  );
}

void showInfo(BuildContext context, String message) {
  ScaffoldMessenger.of(context)
      .showSnackBar(SnackBar(content: Text(message), behavior: SnackBarBehavior.floating));
}

/// Carte d'outil centrée et de largeur limitée (pages Fusionner / Diviser).
class ToolCard extends StatelessWidget {
  const ToolCard({super.key, required this.title, required this.subtitle, required this.child});

  final String title;
  final String subtitle;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 820),
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(title, style: text.headlineSmall),
              const SizedBox(height: 4),
              Text(subtitle, style: text.bodyMedium),
              const SizedBox(height: 20),
              Expanded(child: child),
            ],
          ),
        ),
      ),
    );
  }
}
