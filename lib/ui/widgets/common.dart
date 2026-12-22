import 'package:file_selector/file_selector.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../../app/theme.dart';
import '../../app/tools.dart';

export '../../app/format.dart';

const pdfTypeGroup = XTypeGroup(label: 'Documents PDF', extensions: ['pdf']);

/// Ouvre la boîte de dialogue Windows « Ouvrir » limitée aux PDF.
Future<String?> pickPdf() async => (await openFile(acceptedTypeGroups: const [pdfTypeGroup]))?.path;

/// Message lisible à partir d'une erreur Rust (anyhow) ou Dart.
String errorText(Object e) => e is AnyhowException ? e.message : e.toString();

void showError(BuildContext context, Object e) {
  ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(
      content: Row(
        children: [
          const Icon(LucideIcons.circleAlert, color: Colors.white),
          const SizedBox(width: 12),
          Expanded(child: Text(errorText(e), maxLines: 5, overflow: TextOverflow.ellipsis)),
        ],
      ),
      backgroundColor: const Color(0xFFB3261E),
    ),
  );
}

void showInfo(BuildContext context, String message) {
  ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(
      content: Row(
        children: [
          const Icon(LucideIcons.circleCheck, color: Color(0xFF6CC24A)),
          const SizedBox(width: 12),
          Expanded(child: Text(message)),
        ],
      ),
    ),
  );
}

/// Logo de l'application. Mettez votre fichier dans `assets/branding/logo.png` :
/// il remplace automatiquement l'icône provisoire.
class DawalLogo extends StatelessWidget {
  const DawalLogo({super.key, this.size = 28});
  final double size;

  @override
  Widget build(BuildContext context) {
    return Image.asset(
      'assets/branding/logo.png',
      width: size,
      height: size,
      errorBuilder: (_, _, _) => Container(
        width: size,
        height: size,
        decoration: BoxDecoration(color: DawalColors.brand, borderRadius: BorderRadius.circular(size * 0.22)),
        alignment: Alignment.center,
        child: Icon(LucideIcons.fileText, color: Colors.white, size: size * 0.66),
      ),
    );
  }
}

/// Icône d'outil bicolore (style « duotone »), teintée de la couleur de l'outil.
class ToolIcon extends StatelessWidget {
  const ToolIcon(this.tool, {super.key, this.size = 26});
  final ToolInfo tool;
  final double size;

  /// Icône teintée dans un carré arrondi de la même couleur (comme les tuiles d'outils pro).
  @override
  Widget build(BuildContext context) => Container(
    width: size + 12,
    height: size + 12,
    decoration: BoxDecoration(
      color: tool.color.withValues(alpha: 0.16),
      borderRadius: BorderRadius.circular((size + 12) * 0.28),
    ),
    alignment: Alignment.center,
    child: Icon(tool.icon, color: tool.color, size: size),
  );
}

/// Petit badge « Bientôt » pour les fonctions pas encore disponibles.
class SoonBadge extends StatelessWidget {
  const SoonBadge({super.key});

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      decoration: BoxDecoration(color: palette.surfaceHigh, borderRadius: BorderRadius.circular(20)),
      child: Text(
        'Bientôt disponible',
        style: TextStyle(fontSize: 11, color: palette.muted, fontWeight: FontWeight.w600),
      ),
    );
  }
}

/// Lien texte bleu (« Utiliser maintenant », « Voir tous les outils »…).
class LinkText extends StatelessWidget {
  const LinkText(this.text, {super.key, this.onTap});
  final String text;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return MouseRegion(
      cursor: onTap == null ? SystemMouseCursors.basic : SystemMouseCursors.click,
      child: GestureDetector(
        onTap: onTap,
        child: Text(
          text,
          style: TextStyle(color: onTap == null ? palette.muted : palette.link, fontSize: 13.5),
        ),
      ),
    );
  }
}

/// Carte d'outil : icône, titre, description et lien d'action.
class ToolTile extends StatelessWidget {
  const ToolTile({super.key, required this.tool, required this.onOpen});
  final ToolInfo tool;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final enabled = tool.available;
    return InkWell(
      borderRadius: BorderRadius.circular(10),
      onTap: enabled ? onOpen : null,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                ToolIcon(tool),
                const SizedBox(width: 10),
                Flexible(
                  child: Text(
                    tool.title,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 15.5, fontWeight: FontWeight.w700),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            Text(
              tool.description,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: palette.muted, fontSize: 13.5, height: 1.3),
            ),
            const SizedBox(height: 14),
            enabled ? LinkText('Utiliser maintenant', onTap: onOpen) : const SoonBadge(),
          ],
        ),
      ),
    );
  }
}

/// Mise en page commune des outils : grande icône, titre, sous-titre, contenu centré.
class ToolPage extends StatelessWidget {
  const ToolPage({super.key, required this.tool, required this.child, this.actions = const []});

  final ToolInfo tool;
  final Widget child;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 920),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(32, 28, 32, 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  ToolIcon(tool, size: 32),
                  const SizedBox(width: 16),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(tool.title, style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w700)),
                        const SizedBox(height: 2),
                        Text(
                          tool.description,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(color: palette.muted),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 24),
              Expanded(child: child),
              if (actions.isNotEmpty) ...[const SizedBox(height: 16), Row(children: actions)],
            ],
          ),
        ),
      ),
    );
  }
}
