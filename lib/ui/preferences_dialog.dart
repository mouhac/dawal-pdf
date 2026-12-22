import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../src/rust/api/app.dart';
import '../src/rust/api/document.dart';
import 'widgets/common.dart';

/// Enregistre Dawal PDF comme lecteur PDF par défaut (Windows : ouvre les Paramètres ;
/// Linux Ubuntu : applique immédiatement via xdg-mime).
Future<void> setAsDefaultPdfApp(BuildContext context) async {
  try {
    await makeDefaultPdfApp();
    if (!context.mounted) return;
    if (Platform.isLinux) {
      showInfo(context, 'Dawal PDF est maintenant votre lecteur PDF par défaut sur Ubuntu.');
      return;
    }
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        icon: const DawalLogo(size: 40),
        title: const Text('Dernière étape dans Windows'),
        content: const Text(
          'Dawal PDF est maintenant enregistré auprès de Windows.\n\n'
          'Dans la fenêtre « Applications par défaut » de Windows qui vient de s\'ouvrir, '
          'cliquez sur « Définir par défaut » (ou sur « .pdf » puis « Dawal PDF »). '
          'Windows exige cette confirmation de votre part.\n\n'
          'De retour dans Dawal, la carte de l\'accueil affichera « Activé ».',
        ),
        actions: [FilledButton(onPressed: () => Navigator.pop(context), child: const Text('J\'ai compris'))],
      ),
    );
  } catch (e) {
    if (context.mounted) showError(context, e);
  }
}

Future<void> showPreferences(BuildContext context) =>
    showDialog<void>(context: context, builder: (_) => const _PreferencesDialog());

void showAbout(BuildContext context) => showAboutDialog(
  context: context,
  applicationName: 'Dawal PDF',
  applicationVersion: 'version 0.7.1',
  applicationIcon: const DawalLogo(size: 48),
  applicationLegalese: '© 2026 Eureka Digital Business\nCœur 100 % Rust · interface Flutter',
);

class _PreferencesDialog extends StatefulWidget {
  const _PreferencesDialog();

  @override
  State<_PreferencesDialog> createState() => _PreferencesDialogState();
}

class _PreferencesDialogState extends State<_PreferencesDialog> {
  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final palette = DawalPalette.of(context);
    final handler = pdfHandlerState();
    final pdfium = pdfiumAvailable();

    Widget section(String title, IconData icon, List<Widget> children) => Padding(
      padding: const EdgeInsets.only(bottom: 24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(icon, size: 20),
              const SizedBox(width: 8),
              Text(title, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 15)),
            ],
          ),
          const SizedBox(height: 12),
          ...children,
        ],
      ),
    );

    return Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560, maxHeight: 640),
        child: Padding(
          padding: const EdgeInsets.all(28),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Expanded(
                    child: Text(
                      'Préférences',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 22, fontWeight: FontWeight.w700),
                    ),
                  ),
                  const SizedBox(width: 8),
                  IconButton(onPressed: () => Navigator.pop(context), icon: const Icon(LucideIcons.x)),
                ],
              ),
              const SizedBox(height: 20),
              Flexible(
                child: ListView(
                  shrinkWrap: true,
                  children: [
                    section('Apparence', LucideIcons.palette, [
                      SegmentedButton<ThemeMode>(
                        segments: const [
                          ButtonSegment(
                            value: ThemeMode.dark,
                            icon: Icon(LucideIcons.moon),
                            label: Text('Sombre'),
                          ),
                          ButtonSegment(
                            value: ThemeMode.light,
                            icon: Icon(LucideIcons.sun),
                            label: Text('Clair'),
                          ),
                          ButtonSegment(
                            value: ThemeMode.system,
                            icon: Icon(LucideIcons.monitor),
                            label: Text('Système'),
                          ),
                        ],
                        selected: {app.themeMode},
                        onSelectionChanged: (s) => app.themeMode = s.first,
                      ),
                    ]),
                    section('Lecteur PDF par défaut', LucideIcons.fileDown, [
                      if (!handler.supported)
                        Text('Disponible sous Windows et Linux.', style: TextStyle(color: palette.muted))
                      else ...[
                        Row(
                          children: [
                            Icon(
                              handler.isDefault ? LucideIcons.circleCheck : LucideIcons.circle,
                              color: handler.isDefault ? const Color(0xFF6CC24A) : palette.muted,
                            ),
                            const SizedBox(width: 8),
                            Expanded(
                              child: Text(
                                handler.isDefault
                                    ? 'Dawal PDF ouvre vos fichiers PDF.'
                                    : handler.registered
                                    ? 'Dawal PDF est proposé dans « Ouvrir avec », mais n\'est pas le lecteur par défaut.'
                                    : 'Dawal PDF n\'est pas encore associé aux fichiers PDF.',
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 12),
                        Wrap(
                          spacing: 8,
                          runSpacing: 8,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [
                            FilledButton(
                              onPressed: () async {
                                await setAsDefaultPdfApp(context);
                                if (mounted) setState(() {});
                              },
                              child: Text(
                                handler.isDefault
                                    ? (Platform.isLinux ? 'Réappliquer par défaut' : 'Ouvrir les paramètres Windows')
                                    : 'Définir par défaut',
                              ),
                            ),
                            if (handler.registered)
                              TextButton(
                                onPressed: () async {
                                  try {
                                    await removePdfAssociation();
                                    if (mounted) setState(() {});
                                  } catch (e) {
                                    if (context.mounted) showError(context, e);
                                  }
                                },
                                child: const Text('Retirer l\'association'),
                              ),
                          ],
                        ),
                      ],
                    ]),
                    section('Moteur de rendu', LucideIcons.cpu, [
                      Text(
                        'hayro (100 % Rust) affiche vos documents. '
                        '${pdfium ? 'PDFium est installé et prend le relais si un fichier pose problème.' : Platform.isLinux ? 'PDFium (secours) n\'est pas installé : placez libpdfium.so à côté de dawal_pdf pour l\'activer.' : 'PDFium (secours) n\'est pas installé : placez pdfium.dll à côté de dawal_pdf.exe pour l\'activer.'}',
                        style: TextStyle(color: palette.muted, height: 1.4),
                      ),
                    ]),
                    section('Historique', LucideIcons.history, [
                      OutlinedButton(
                        onPressed: () async {
                          await app.clearRecents();
                          if (context.mounted) {
                            showInfo(context, 'Liste des fichiers récents effacée (favoris conservés).');
                          }
                        },
                        child: const Text('Effacer les fichiers récents'),
                      ),
                    ]),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
