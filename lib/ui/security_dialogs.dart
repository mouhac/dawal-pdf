import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';

/// Demande le mot de passe d'un PDF protégé. `null` si l'utilisateur annule.
Future<String?> askPdfPassword(
  BuildContext context, {
  required String fileName,
  bool wrong = false,
  String title = 'Document protégé',
  String? message,
}) {
  return showDialog<String>(
    context: context,
    builder: (context) => _PasswordDialog(
      title: title,
      message: message ?? '« $fileName » est protégé par un mot de passe. Saisissez-le pour l\'ouvrir.',
      wrong: wrong,
    ),
  );
}

class _PasswordDialog extends StatefulWidget {
  const _PasswordDialog({required this.title, required this.message, required this.wrong});
  final String title;
  final String message;
  final bool wrong;

  @override
  State<_PasswordDialog> createState() => _PasswordDialogState();
}

class _PasswordDialogState extends State<_PasswordDialog> {
  final _field = TextEditingController();
  bool _hidden = true;

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  void _submit() {
    if (_field.text.isEmpty) return;
    Navigator.pop(context, _field.text);
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      icon: const Icon(LucideIcons.lockKeyhole, size: 32, color: DawalColors.brand),
      title: Text(widget.title),
      content: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 380, maxWidth: 440),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(widget.message),
            const SizedBox(height: 16),
            TextField(
              controller: _field,
              autofocus: true,
              obscureText: _hidden,
              onSubmitted: (_) => _submit(),
              decoration: InputDecoration(
                labelText: 'Mot de passe',
                errorText: widget.wrong ? 'Mot de passe incorrect, réessayez.' : null,
                suffixIcon: IconButton(
                  tooltip: _hidden ? 'Afficher' : 'Masquer',
                  onPressed: () => setState(() => _hidden = !_hidden),
                  icon: Icon(_hidden ? LucideIcons.eye : LucideIcons.eyeOff, size: 18),
                ),
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        FilledButton(onPressed: _submit, child: const Text('Valider')),
      ],
    );
  }
}

/// Résultat de la boîte « Protéger ».
sealed class ProtectAction {
  const ProtectAction();
}

class ApplyProtection extends ProtectAction {
  const ApplyProtection(this.options);
  final ProtectOptionsDto options;
}

class RemoveProtection extends ProtectAction {
  const RemoveProtection();
}

class UnlockPermissions extends ProtectAction {
  const UnlockPermissions();
}

/// Boîte « Protéger le PDF » : mot de passe d'ouverture, droits, mot de passe des droits.
Future<ProtectAction?> showProtectDialog(BuildContext context, SecurityInfoDto current) {
  return showDialog<ProtectAction>(
    context: context,
    builder: (_) => _ProtectDialog(current: current),
  );
}

class _ProtectDialog extends StatefulWidget {
  const _ProtectDialog({required this.current});
  final SecurityInfoDto current;

  @override
  State<_ProtectDialog> createState() => _ProtectDialogState();
}

class _ProtectDialogState extends State<_ProtectDialog> {
  final _open = TextEditingController();
  final _openConfirm = TextEditingController();
  final _owner = TextEditingController();
  bool _useOpen = true;
  bool _restrict = false;
  bool _print = true;
  bool _printHigh = true;
  bool _copy = false;
  bool _modify = false;
  bool _annotate = true;
  bool _assemble = false;
  bool _hidden = true;
  String? _error;

  @override
  void dispose() {
    _open.dispose();
    _openConfirm.dispose();
    _owner.dispose();
    super.dispose();
  }

  void _submit() {
    final open = _useOpen ? _open.text : '';
    if (_useOpen && open.isEmpty) return setState(() => _error = 'Choisissez un mot de passe d\'ouverture.');
    if (_useOpen && open != _openConfirm.text) {
      return setState(() => _error = 'Les deux mots de passe d\'ouverture ne sont pas identiques.');
    }
    if (_restrict && _owner.text.isEmpty) {
      return setState(() => _error = 'Un mot de passe des droits est nécessaire pour limiter les actions.');
    }
    if (_restrict && _owner.text == open) {
      return setState(() => _error = 'Le mot de passe des droits doit être différent du mot de passe d\'ouverture.');
    }
    if (!_useOpen && !_restrict) {
      return setState(() => _error = 'Activez un mot de passe d\'ouverture ou des restrictions.');
    }
    final perms = _restrict
        ? PdfPermissionsDto(
            print: _print,
            printHighQuality: _print && _printHigh,
            modify: _modify,
            copy: _copy,
            annotate: _annotate,
            fillForms: _annotate,
            assemble: _assemble,
          )
        : const PdfPermissionsDto(
            print: true,
            printHighQuality: true,
            modify: true,
            copy: true,
            annotate: true,
            fillForms: true,
            assemble: true,
          );
    Navigator.pop(
      context,
      ApplyProtection(
        ProtectOptionsDto(
          openPassword: open.isEmpty ? null : open,
          ownerPassword: _restrict ? _owner.text : null,
          permissions: perms,
        ),
      ),
    );
  }

  Widget _check(String label, bool value, ValueChanged<bool> onChanged, {bool enabled = true}) => CheckboxListTile(
    dense: true,
    contentPadding: EdgeInsets.zero,
    controlAffinity: ListTileControlAffinity.leading,
    value: value,
    onChanged: enabled ? (v) => setState(() => onChanged(v ?? false)) : null,
    title: Text(label),
  );

  Widget _passwordField(TextEditingController c, String label) => TextField(
    controller: c,
    obscureText: _hidden,
    decoration: InputDecoration(
      labelText: label,
      isDense: true,
      suffixIcon: IconButton(
        tooltip: _hidden ? 'Afficher' : 'Masquer',
        onPressed: () => setState(() => _hidden = !_hidden),
        icon: Icon(_hidden ? LucideIcons.eye : LucideIcons.eyeOff, size: 18),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final cur = widget.current;
    final restrictedForMe = cur.encrypted && !cur.owner;
    return AlertDialog(
      icon: const Icon(LucideIcons.lockKeyhole, size: 32, color: DawalColors.brand),
      title: const Text('Protéger le PDF'),
      content: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 440, maxWidth: 480),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (cur.encrypted)
                Container(
                  margin: const EdgeInsets.only(bottom: 12),
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(color: palette.surfaceHigh, borderRadius: BorderRadius.circular(8)),
                  child: Row(
                    children: [
                      const Icon(LucideIcons.shieldCheck, size: 18, color: Color(0xFF3B9C5A)),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          'Déjà protégé (${cur.method})'
                          '${cur.openPassword ? ', mot de passe d\'ouverture' : ''}'
                          '${_restrictionsText(cur.storedPermissions)}.',
                        ),
                      ),
                    ],
                  ),
                ),
              if (restrictedForMe) ...[
                const Text(
                  'Le propriétaire a limité ce document. Saisissez le mot de passe des droits pour '
                  'modifier sa protection ou la retirer.',
                ),
              ] else ...[
                _check('Demander un mot de passe pour ouvrir le document', _useOpen, (v) => _useOpen = v),
                if (_useOpen) ...[
                  _passwordField(_open, 'Mot de passe d\'ouverture'),
                  const SizedBox(height: 8),
                  _passwordField(_openConfirm, 'Confirmer le mot de passe'),
                  const SizedBox(height: 8),
                ],
                _check('Limiter l\'impression, la copie et la modification', _restrict, (v) => _restrict = v),
                if (_restrict) ...[
                  Padding(
                    padding: const EdgeInsets.only(left: 12),
                    child: Column(
                      children: [
                        _check('Autoriser l\'impression', _print, (v) => _print = v),
                        _check('En haute qualité', _printHigh, (v) => _printHigh = v, enabled: _print),
                        _check('Autoriser la copie du texte et des images', _copy, (v) => _copy = v),
                        _check('Autoriser la modification du contenu', _modify, (v) => _modify = v),
                        _check('Autoriser les commentaires et les formulaires', _annotate, (v) => _annotate = v),
                        _check(
                          'Autoriser l\'ajout, la suppression et la rotation des pages',
                          _assemble,
                          (v) => _assemble = v,
                        ),
                      ],
                    ),
                  ),
                  _passwordField(_owner, 'Mot de passe des droits (propriétaire)'),
                  const SizedBox(height: 6),
                  Text(
                    'Gardez-le : lui seul permet de lever ces limites.',
                    style: TextStyle(color: palette.muted, fontSize: 12),
                  ),
                ],
                const SizedBox(height: 10),
                Text(
                  'Chiffrement AES 256 bits, appliqué à l\'enregistrement. Sans le mot de passe, '
                  'le contenu est illisible : il n\'existe aucun moyen de le récupérer en cas d\'oubli.',
                  style: TextStyle(color: palette.muted, fontSize: 12),
                ),
              ],
              if (_error != null) ...[
                const SizedBox(height: 10),
                Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
              ],
            ],
          ),
        ),
      ),
      actions: [
        if (restrictedForMe)
          TextButton.icon(
            onPressed: () => Navigator.pop(context, const UnlockPermissions()),
            icon: const Icon(LucideIcons.keyRound, size: 16),
            label: const Text('Saisir le mot de passe des droits'),
          )
        else if (cur.encrypted)
          TextButton.icon(
            onPressed: () => Navigator.pop(context, const RemoveProtection()),
            icon: const Icon(LucideIcons.lockKeyholeOpen, size: 16),
            label: const Text('Retirer la protection'),
          ),
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        if (!restrictedForMe) FilledButton(onPressed: _submit, child: const Text('Protéger')),
      ],
    );
  }
}

String _restrictionsText(PdfPermissionsDto p) {
  final no = <String>[
    if (!p.print) 'impression',
    if (!p.copy) 'copie',
    if (!p.modify) 'modification',
    if (!p.annotate) 'commentaires',
    if (!p.assemble) 'pages',
  ];
  return no.isEmpty ? '' : ', interdit : ${no.join(', ')}';
}

/// Choix pour la reconnaissance de texte.
class OcrChoice {
  const OcrChoice({required this.editable, required this.arabic});

  /// « Rendre le texte modifiable » (sinon : couche invisible, recherche et copie).
  final bool editable;

  /// Télécharger aussi le modèle arabe.
  final bool arabic;
}

/// Boîte « Reconnaître le texte » : mode et langues, avec la taille des téléchargements.
Future<OcrChoice?> showOcrDialog(BuildContext context, OcrModelsInfoDto models, int pages) {
  return showDialog<OcrChoice>(
    context: context,
    builder: (_) => _OcrDialog(models: models, pages: pages),
  );
}

class _OcrDialog extends StatefulWidget {
  const _OcrDialog({required this.models, required this.pages});
  final OcrModelsInfoDto models;
  final int pages;

  @override
  State<_OcrDialog> createState() => _OcrDialogState();
}

class _OcrDialogState extends State<_OcrDialog> {
  bool _editable = false;
  bool _arabic = false;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final m = widget.models;
    final download =
        (m.available ? 0 : m.totalBytes.toInt()) + (_arabic && !m.arabicAvailable ? m.arabicBytes.toInt() : 0);
    String mo(num b) => (b / 1e6).toStringAsFixed(0);
    Widget option(bool editable, IconData icon, String title, String text) => RadioListTile<bool>(
      value: editable,
      contentPadding: EdgeInsets.zero,
      secondary: Icon(icon, color: DawalColors.brand),
      title: Text(title),
      subtitle: Text(text, style: TextStyle(color: palette.muted, fontSize: 12)),
    );
    return AlertDialog(
      icon: const Icon(LucideIcons.scanText, size: 32, color: DawalColors.brand),
      title: Text('Reconnaître le texte (${widget.pages} page${widget.pages > 1 ? 's' : ''})'),
      content: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 440, maxWidth: 500),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              RadioGroup<bool>(
                groupValue: _editable,
                onChanged: (v) => setState(() => _editable = v ?? false),
                child: Column(
                  children: [
                    option(
                      false,
                      LucideIcons.search,
                      'Rendre le document consultable',
                      'L\'image du scan ne change pas ; le texte devient recherchable et copiable.',
                    ),
                    option(
                      true,
                      LucideIcons.pencilLine,
                      'Rendre le texte modifiable',
                      'Les mots sont réécrits en vrai texte, à la même place, pour les corriger avec '
                          '« Modifier ». Jamais sur une pièce d\'identité.',
                    ),
                  ],
                ),
              ),
              const Divider(height: 20),
              const Text('Français, anglais et langues latines (accents compris) : toujours reconnus.'),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                value: m.arabicAvailable || _arabic,
                onChanged: m.arabicAvailable ? null : (v) => setState(() => _arabic = v ?? false),
                title: Text(
                  m.arabicAvailable ? 'Arabe (installé)' : 'Ajouter l\'arabe (${mo(m.arabicBytes.toInt())} Mo)',
                ),
              ),
              if (download > 0)
                Text(
                  'Téléchargement unique de ${mo(download)} Mo, puis tout fonctionne hors ligne, sur votre '
                  'ordinateur. Si la connexion coupe, relancez : les fichiers déjà reçus sont gardés.',
                  style: TextStyle(color: palette.muted, fontSize: 12),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        FilledButton(
          onPressed: () => Navigator.pop(context, OcrChoice(editable: _editable, arabic: _arabic)),
          child: Text(download > 0 ? 'Télécharger et reconnaître' : 'Reconnaître'),
        ),
      ],
    );
  }
}
