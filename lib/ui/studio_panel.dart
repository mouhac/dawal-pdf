import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'rich_text_controller.dart';
import 'studio_dialogs.dart';
import 'studio_models.dart';

/// Identifiant de groupe `TapRegion` partagé entre le panneau de mise en forme
/// et l'éditeur de texte en place (`TextEditLayer`), pour éviter qu'un clic sur Gras /
/// Police / Couleur ne ferme prématurément le bloc de texte sélectionné.
const Object dawalTextEditTapGroup = 'dawal_text_edit_group';

/// Barre verticale dédiée d'outils rapides (placée entre le panneau Modifier et la page,
/// sans jamais recouvrir le contenu du document).
class StudioQuickRail extends StatelessWidget {
  const StudioQuickRail({
    super.key,
    required this.activeTool,
    required this.onSelectTool,
    required this.onOpenTable,
    required this.onOpenSignature,
    required this.onPickImage,
  });

  final StudioTool activeTool;
  final ValueChanged<StudioTool> onSelectTool;
  final VoidCallback onOpenTable;
  final VoidCallback onOpenSignature;
  final VoidCallback onPickImage;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final isShape = activeTool == StudioTool.rectangle ||
        activeTool == StudioTool.ellipse ||
        activeTool == StudioTool.line ||
        activeTool == StudioTool.arrow;

    Widget btn({
      required String tooltip,
      required IconData icon,
      required bool selected,
      required VoidCallback onTap,
    }) {
      return Tooltip(
        message: tooltip,
        preferBelow: false,
        child: InkWell(
          borderRadius: BorderRadius.circular(9),
          onTap: onTap,
          child: Container(
            width: 36,
            height: 36,
            margin: const EdgeInsets.symmetric(vertical: 3),
            decoration: BoxDecoration(
              color: selected ? const Color(0xFF1473E6) : Colors.transparent,
              borderRadius: BorderRadius.circular(9),
            ),
            child: Icon(
              icon,
              size: 18,
              color: selected ? Colors.white : Theme.of(context).colorScheme.onSurface,
            ),
          ),
        ),
      );
    }

    return Container(
      width: 50,
      color: palette.background,
      alignment: Alignment.topCenter,
      padding: const EdgeInsets.only(top: 14),
      child: Material(
        elevation: 3,
        color: palette.surface,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(color: palette.border),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 6),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              btn(
                tooltip: 'Sélectionner / Modifier le texte et les images',
                icon: LucideIcons.mousePointer2,
                selected: activeTool == StudioTool.selectEdit,
                onTap: () => onSelectTool(StudioTool.selectEdit),
              ),
              btn(
                tooltip: 'Ajouter une zone de texte formaté',
                icon: LucideIcons.type,
                selected: activeTool == StudioTool.addText,
                onTap: () => onSelectTool(StudioTool.addText),
              ),
              btn(
                tooltip: 'Surligner',
                icon: LucideIcons.highlighter,
                selected: activeTool == StudioTool.highlight,
                onTap: () => onSelectTool(StudioTool.highlight),
              ),
              btn(
                tooltip: 'Souligner un passage',
                icon: LucideIcons.underline,
                selected: activeTool == StudioTool.underline,
                onTap: () => onSelectTool(StudioTool.underline),
              ),
              btn(
                tooltip: 'Barrer un passage',
                icon: LucideIcons.strikethrough,
                selected: activeTool == StudioTool.strikethrough,
                onTap: () => onSelectTool(StudioTool.strikethrough),
              ),
              btn(
                tooltip: 'Colorier / Dessiner au pinceau',
                icon: LucideIcons.paintbrush,
                selected: activeTool == StudioTool.draw,
                onTap: () => onSelectTool(StudioTool.draw),
              ),
              PopupMenuButton<StudioTool>(
                tooltip: 'Formes (rectangle, cercle, ligne, flèche)',
                onSelected: onSelectTool,
                itemBuilder: (_) => const [
                  PopupMenuItem(
                    value: StudioTool.rectangle,
                    child: Row(children: [Icon(LucideIcons.square, size: 16), SizedBox(width: 8), Text('Rectangle')]),
                  ),
                  PopupMenuItem(
                    value: StudioTool.ellipse,
                    child: Row(children: [Icon(LucideIcons.circle, size: 16), SizedBox(width: 8), Text('Cercle / Ellipse')]),
                  ),
                  PopupMenuItem(
                    value: StudioTool.line,
                    child: Row(children: [Icon(LucideIcons.minus, size: 16), SizedBox(width: 8), Text('Ligne')]),
                  ),
                  PopupMenuItem(
                    value: StudioTool.arrow,
                    child: Row(children: [Icon(LucideIcons.arrowUpRight, size: 16), SizedBox(width: 8), Text('Flèche')]),
                  ),
                ],
                child: Container(
                  width: 36,
                  height: 36,
                  margin: const EdgeInsets.symmetric(vertical: 3),
                  decoration: BoxDecoration(
                    color: isShape ? const Color(0xFF1473E6) : Colors.transparent,
                    borderRadius: BorderRadius.circular(9),
                  ),
                  child: Icon(
                    LucideIcons.shapes,
                    size: 18,
                    color: isShape ? Colors.white : Theme.of(context).colorScheme.onSurface,
                  ),
                ),
              ),
              const Padding(
                padding: EdgeInsets.symmetric(vertical: 4),
                child: SizedBox(width: 24, child: Divider(height: 1)),
              ),
              btn(
                tooltip: 'Créer et insérer un tableau',
                icon: LucideIcons.table2,
                selected: activeTool == StudioTool.table,
                onTap: onOpenTable,
              ),
              btn(
                tooltip: 'Signer (dessiner, saisir ou importer)',
                icon: LucideIcons.signature,
                selected: activeTool == StudioTool.signature,
                onTap: onOpenSignature,
              ),
              btn(
                tooltip: 'Insérer une image sur la page',
                icon: LucideIcons.imagePlus,
                selected: activeTool == StudioTool.addImage,
                onTap: onPickImage,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Panneau latéral gauche « Modifier » façon Adobe Acrobat Pro :
/// - Design aéré en cartes structurées, espacements réguliers, aucun libellé tronqué
/// - Mise en forme du texte (appliquée en direct au paragraphe sélectionné OU au prochain bloc)
/// - Surligner, souligner, barrer, colorier & formes
/// - Tableaux, signatures et images avec accès rapide « Poser »
/// - Modifier la page (pivoter, ajouter page vierge/image, supprimer, organiser)
class StudioEditPanel extends StatelessWidget {
  const StudioEditPanel({
    super.key,
    required this.studio,
    required this.fonts,
    required this.pageCount,
    required this.currentPage,
    required this.busy,
    required this.hasSelectedTextBlock,
    this.selectedTextCharCount = 0,
    required this.hasSelectedTable,
    required this.hasHeaderFooter,
    required this.onChanged,
    required this.onFormatAction,
    required this.onClose,
    required this.onOpenNewTableBuilder,
    required this.onEditSelectedTable,
    required this.onOpenHeaderFooter,
    required this.onOpenSignatureStudio,
    required this.onPickImageToPlace,
    required this.onRotatePage,
    required this.onAddBlankPage,
    required this.onAddImagePage,
    required this.onDeleteCurrentPage,
    required this.onOpenOrganize,
  });

  final StudioState studio;
  final List<String> fonts;
  final int pageCount;
  final int currentPage;
  final bool busy;

  /// Vrai quand un bloc de texte existant ou en cours de création est actif.
  final bool hasSelectedTextBlock;

  /// Nombre de caractères actuellement surlignés dans le paragraphe actif (0 = bloc entier / curseur).
  final int selectedTextCharCount;

  /// Vrai quand un tableau existant sur la page est sélectionné dans `AnnotationEditLayer`.
  final bool hasSelectedTable;

  /// Vrai quand un en-tête / pied de page Dawal est actif sur le document.
  final bool hasHeaderFooter;

  final VoidCallback onChanged;

  /// Appelé quand l'utilisateur modifie un réglage typographique : applique uniquement
  /// cette propriété à la sélection courante (si des mots sont sélectionnés) ou au bloc.
  final ValueChanged<TextFormatAction> onFormatAction;

  final VoidCallback onClose;
  final VoidCallback onOpenNewTableBuilder;
  final VoidCallback onEditSelectedTable;
  final VoidCallback onOpenHeaderFooter;
  final VoidCallback onOpenSignatureStudio;
  final VoidCallback onPickImageToPlace;
  final ValueChanged<int> onRotatePage;
  final void Function(CreatePageFormatDto format, bool landscape) onAddBlankPage;
  final VoidCallback onAddImagePage;
  final VoidCallback onDeleteCurrentPage;
  final VoidCallback? onOpenOrganize;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final fontList = fonts.contains(studio.fontFamily) ? fonts : [studio.fontFamily, ...fonts];
    final sizeChoices = StudioState.fontSizeChoices;
    final activeSize = sizeChoices.reduce((a, b) => (a - studio.fontSize).abs() < (b - studio.fontSize).abs() ? a : b);
    final lineSpacingChoices = StudioState.lineSpacingChoices;
    final activeLineSpacing =
        lineSpacingChoices.reduce((a, b) => (a - studio.lineSpacing).abs() < (b - studio.lineSpacing).abs() ? a : b);
    final charSpacingChoices = StudioState.charSpacingChoices;
    final activeCharSpacing =
        charSpacingChoices.reduce((a, b) => (a - studio.charSpacing).abs() < (b - studio.charSpacing).abs() ? a : b);

    void stepFontSize(int dir) {
      final idx = sizeChoices.indexOf(activeSize);
      final next = (idx + dir).clamp(0, sizeChoices.length - 1);
      if (sizeChoices[next] != studio.fontSize) {
        studio.fontSize = sizeChoices[next];
        onFormatAction(SetFontSizeAction(studio.fontSize));
      }
    }

    void applyPreset({required double size, required bool bold, required double ls}) {
      studio.fontSize = size;
      studio.bold = bold;
      studio.italic = false;
      studio.lineSpacing = ls;
      onFormatAction(ApplyTextPresetAction(size: size, bold: bold, lineSpacing: ls));
    }

    Widget sectionCard({
      required String title,
      IconData? icon,
      Widget? badge,
      required List<Widget> children,
    }) {
      return Container(
        margin: const EdgeInsets.only(bottom: 12),
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: palette.surfaceHigh.withValues(alpha: 0.45),
          borderRadius: BorderRadius.circular(12),
          border: Border.all(color: palette.border),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                if (icon != null) ...[
                  Icon(icon, size: 14, color: palette.muted),
                  const SizedBox(width: 6),
                ],
                Expanded(
                  child: Text(
                    title.toUpperCase(),
                    style: TextStyle(
                      fontSize: 11,
                      fontWeight: FontWeight.w700,
                      letterSpacing: 0.65,
                      color: palette.muted,
                    ),
                  ),
                ),
                ?badge,
              ],
            ),
            const SizedBox(height: 10),
            ...children,
          ],
        ),
      );
    }

    return Container(
      width: 304,
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(right: BorderSide(color: palette.border)),
      ),
      child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // En-tête du panneau « Modifier »
            Container(
              padding: const EdgeInsets.fromLTRB(16, 12, 10, 10),
              decoration: BoxDecoration(
                border: Border(bottom: BorderSide(color: palette.border)),
              ),
              child: Row(
                children: [
                  const Icon(LucideIcons.slidersHorizontal, size: 17, color: DawalColors.brand),
                  const SizedBox(width: 8),
                  const Expanded(
                    child: Text(
                      'Modifier le PDF',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 15.5, fontWeight: FontWeight.w700),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Fermer le panneau Modifier',
                    visualDensity: VisualDensity.compact,
                    iconSize: 18,
                    onPressed: onClose,
                    icon: const Icon(LucideIcons.x),
                  ),
                ],
              ),
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(12, 12, 12, 20),
                children: [
                  // ---------------------------------------------------------
                  // 1. METTRE EN FORME LE TEXTE
                  // ---------------------------------------------------------
                  sectionCard(
                    title: 'Mettre en forme le texte',
                    icon: LucideIcons.type,
                    badge: selectedTextCharCount > 0
                        ? Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                            decoration: BoxDecoration(
                              color: const Color(0xFF16A34A).withValues(alpha: 0.18),
                              borderRadius: BorderRadius.circular(6),
                            ),
                            child: Text(
                              'Sélection ($selectedTextCharCount car.)',
                              style: const TextStyle(fontSize: 10.5, fontWeight: FontWeight.w700, color: Color(0xFF16A34A)),
                            ),
                          )
                        : hasSelectedTextBlock
                            ? Container(
                                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                decoration: BoxDecoration(
                                  color: const Color(0xFF1473E6).withValues(alpha: 0.18),
                                  borderRadius: BorderRadius.circular(6),
                                ),
                                child: const Text(
                                  'Bloc entier',
                                  style: TextStyle(fontSize: 10.5, fontWeight: FontWeight.w700, color: Color(0xFF3B82F6)),
                                ),
                              )
                            : null,
                    children: [
                      // Seuls les contrôles typographiques appartiennent à `dawalTextEditTapGroup` :
                      // cliquer sur un autre outil (Rectangle, Surligner, Ajouter un texte…)
                      // valide et ferme proprement le bloc en cours d'édition.
                      TapRegion(
                        groupId: dawalTextEditTapGroup,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            // Styles rapides : Titre, Sous-titre, Corps
                            Row(
                        children: [
                          Expanded(
                            child: _PresetChip(
                              label: 'Titre',
                              active: studio.fontSize >= 22 && studio.bold,
                              onTap: () => applyPreset(size: 24.0, bold: true, ls: 1.15),
                            ),
                          ),
                          const SizedBox(width: 6),
                          Expanded(
                            child: _PresetChip(
                              label: 'Sous-titre',
                              active: studio.fontSize >= 16 && studio.fontSize < 22 && studio.bold,
                              onTap: () => applyPreset(size: 18.0, bold: true, ls: 1.25),
                            ),
                          ),
                          const SizedBox(width: 6),
                          Expanded(
                            child: _PresetChip(
                              label: 'Corps',
                              active: studio.fontSize <= 14 && !studio.bold,
                              onTap: () => applyPreset(size: 12.0, bold: false, ls: 1.32),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      // Sélecteur de police
                      Container(
                        height: 36,
                        padding: const EdgeInsets.symmetric(horizontal: 10),
                        decoration: BoxDecoration(
                          color: palette.surface,
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(color: palette.border),
                        ),
                        child: DropdownButtonHideUnderline(
                          child: DropdownButton<String>(
                            value: studio.fontFamily,
                            isExpanded: true,
                            isDense: true,
                            items: [
                              for (final f in fontList)
                                DropdownMenuItem(
                                  value: f,
                                  child: TapRegion(
                                    groupId: dawalTextEditTapGroup,
                                    child: Text(f, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13)),
                                  ),
                                ),
                            ],
                            onChanged: (v) {
                              if (v == null) return;
                              studio.fontFamily = v;
                              onFormatAction(SetFontFamilyAction(v));
                            },
                          ),
                        ),
                      ),
                      const SizedBox(height: 8),
                      // Taille (A- / menu / A+) + Couleur texte + Alignement
                      Row(
                        children: [
                          _ToggleSquare(
                            tooltip: 'Réduire la taille de police',
                            active: false,
                            onTap: () => stepFontSize(-1),
                            child: const Text('A-', style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w700)),
                          ),
                          const SizedBox(width: 4),
                          Expanded(
                            child: Container(
                              height: 32,
                              padding: const EdgeInsets.symmetric(horizontal: 8),
                              decoration: BoxDecoration(
                                color: palette.surface,
                                borderRadius: BorderRadius.circular(7),
                                border: Border.all(color: palette.border),
                              ),
                              child: DropdownButtonHideUnderline(
                                child: DropdownButton<double>(
                                  value: activeSize,
                                  isExpanded: true,
                                  isDense: true,
                                  items: [
                                    for (final s in sizeChoices)
                                      DropdownMenuItem(
                                        value: s,
                                        child: TapRegion(
                                          groupId: dawalTextEditTapGroup,
                                          child: Text('${s.toInt()} pt', style: const TextStyle(fontSize: 12.5)),
                                        ),
                                      ),
                                  ],
                                  onChanged: (v) {
                                    if (v == null) return;
                                    studio.fontSize = v;
                                    onFormatAction(SetFontSizeAction(v));
                                  },
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Augmenter la taille de police',
                            active: false,
                            onTap: () => stepFontSize(1),
                            child: const Text('A+', style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w700)),
                          ),
                          const SizedBox(width: 6),
                          _ColorPickerChip(
                            tooltip: 'Couleur du texte',
                            color: studio.textColor,
                            palette: studioInkPalette,
                            onSelected: (c) {
                              studio.textColor = c;
                              onFormatAction(SetTextColorAction(c));
                            },
                          ),
                          const SizedBox(width: 4),
                          _AlignButton(
                            align: studio.textAlign,
                            onChanged: (a) {
                              studio.textAlign = a;
                              onFormatAction(SetTextAlignAction(a));
                            },
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      // Gras, Italique, Souligné, Barré, Puces, Numéros, Fond
                      Row(
                        children: [
                          _ToggleSquare(
                            tooltip: 'Gras (Ctrl+B)',
                            active: studio.bold,
                            onTap: () {
                              studio.bold = !studio.bold;
                              onFormatAction(SetBoldAction(studio.bold));
                            },
                            child: const Text('B', style: TextStyle(fontWeight: FontWeight.w900, fontSize: 13.5)),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Italique (Ctrl+I)',
                            active: studio.italic,
                            onTap: () {
                              studio.italic = !studio.italic;
                              onFormatAction(SetItalicAction(studio.italic));
                            },
                            child: const Text('I', style: TextStyle(fontStyle: FontStyle.italic, fontWeight: FontWeight.w700, fontSize: 13.5)),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Souligné (Ctrl+U)',
                            active: studio.underline,
                            onTap: () {
                              studio.underline = !studio.underline;
                              onFormatAction(SetUnderlineAction(studio.underline));
                            },
                            child: const Text(
                              'U',
                              style: TextStyle(decoration: TextDecoration.underline, fontWeight: FontWeight.w700, fontSize: 13.5),
                            ),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Barré',
                            active: studio.strikethrough,
                            onTap: () {
                              studio.strikethrough = !studio.strikethrough;
                              onFormatAction(SetStrikethroughAction(studio.strikethrough));
                            },
                            child: const Text(
                              'S',
                              style: TextStyle(decoration: TextDecoration.lineThrough, fontWeight: FontWeight.w700, fontSize: 13.5),
                            ),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Liste à puces',
                            active: studio.bulletList,
                            onTap: () {
                              studio.bulletList = !studio.bulletList;
                              if (studio.bulletList) studio.numberedList = false;
                              onFormatAction(SetListModeAction(bullet: studio.bulletList, numbered: studio.numberedList));
                            },
                            child: const Icon(LucideIcons.list, size: 15),
                          ),
                          const SizedBox(width: 4),
                          _ToggleSquare(
                            tooltip: 'Liste numérotée',
                            active: studio.numberedList,
                            onTap: () {
                              studio.numberedList = !studio.numberedList;
                              if (studio.numberedList) studio.bulletList = false;
                              onFormatAction(SetListModeAction(bullet: studio.bulletList, numbered: studio.numberedList));
                            },
                            child: const Icon(LucideIcons.listOrdered, size: 15),
                          ),
                          const Spacer(),
                          _OptionalBgChip(
                            tooltip: selectedTextCharCount > 0 ? 'Surligner les mots sélectionnés' : 'Fond du bloc texte',
                            color: studio.textBgColor,
                            onSelected: (c) {
                              studio.textBgColor = c;
                              onFormatAction(SetBackgroundColorAction(c));
                            },
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      // Interligne + Espacement des caractères
                      Row(
                        children: [
                          Expanded(
                            child: _CompactDropdown<double>(
                              icon: LucideIcons.moveVertical,
                              tooltip: 'Interligne',
                              value: activeLineSpacing,
                              items: [
                                for (final e in const [
                                  (1.0, '1,0'),
                                  (1.15, '1,15'),
                                  (1.32, '1,3'),
                                  (1.5, '1,5'),
                                  (1.8, '1,8'),
                                  (2.0, '2,0'),
                                  (2.5, '2,5'),
                                ])
                                  DropdownMenuItem(
                                    value: e.$1,
                                    child: TapRegion(groupId: dawalTextEditTapGroup, child: Text(e.$2)),
                                  ),
                              ],
                              onChanged: (v) {
                                if (v != null) {
                                  studio.lineSpacing = v;
                                  onFormatAction(SetLineSpacingAction(v));
                                }
                              },
                            ),
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: _CompactDropdown<double>(
                              icon: LucideIcons.moveHorizontal,
                              tooltip: 'Espacement des caractères (pt)',
                              value: activeCharSpacing,
                              items: [
                                for (final e in const [
                                  (-0.5, '-0,5 pt'),
                                  (0.0, '0,0 pt'),
                                  (0.5, '0,5 pt'),
                                  (1.0, '1,0 pt'),
                                  (2.0, '2,0 pt'),
                                  (4.0, '4,0 pt'),
                                ])
                                  DropdownMenuItem(
                                    value: e.$1,
                                    child: TapRegion(groupId: dawalTextEditTapGroup, child: Text(e.$2)),
                                  ),
                              ],
                              onChanged: (v) {
                                if (v != null) {
                                  studio.charSpacing = v;
                                  onFormatAction(SetCharSpacingAction(v));
                                }
                              },
                            ),
                          ),
                        ],
                      ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 10),
                      // Bouton bien proportionné (jamais tronqué) pour basculer Sélection ↔ Nouveau texte
                      Row(
                        children: [
                          Expanded(
                            child: OutlinedButton.icon(
                              onPressed: () {
                                studio.tool = studio.tool == StudioTool.addText
                                    ? StudioTool.selectEdit
                                    : StudioTool.addText;
                                onChanged();
                              },
                              icon: Icon(
                                studio.tool == StudioTool.addText ? LucideIcons.mousePointer2 : LucideIcons.type,
                                size: 15,
                              ),
                              label: Text(
                                studio.tool == StudioTool.addText ? 'Mode sélection' : 'Ajouter un texte',
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600),
                              ),
                              style: OutlinedButton.styleFrom(
                                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                                minimumSize: const Size(0, 38),
                                backgroundColor: studio.tool == StudioTool.addText
                                    ? const Color(0xFF1473E6).withValues(alpha: 0.14)
                                    : null,
                                side: studio.tool == StudioTool.addText
                                    ? const BorderSide(color: Color(0xFF1473E6))
                                    : null,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),

                  // ---------------------------------------------------------
                  // 2. SURLIGNER, COLORIER & FORMES
                  // ---------------------------------------------------------
                  sectionCard(
                    title: 'Surligner, colorier et formes',
                    icon: LucideIcons.paintbrush,
                    children: [
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: [
                          _ToolPill(
                            icon: LucideIcons.highlighter,
                            label: 'Surligner',
                            active: studio.tool == StudioTool.highlight,
                            onTap: () {
                              studio.tool = StudioTool.highlight;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.underline,
                            label: 'Souligner',
                            active: studio.tool == StudioTool.underline,
                            onTap: () {
                              studio.tool = StudioTool.underline;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.strikethrough,
                            label: 'Barrer',
                            active: studio.tool == StudioTool.strikethrough,
                            onTap: () {
                              studio.tool = StudioTool.strikethrough;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.paintbrush,
                            label: 'Colorier',
                            active: studio.tool == StudioTool.draw,
                            onTap: () {
                              studio.tool = StudioTool.draw;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.square,
                            label: 'Rectangle',
                            active: studio.tool == StudioTool.rectangle,
                            onTap: () {
                              studio.tool = StudioTool.rectangle;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.circle,
                            label: 'Cercle',
                            active: studio.tool == StudioTool.ellipse,
                            onTap: () {
                              studio.tool = StudioTool.ellipse;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.minus,
                            label: 'Ligne',
                            active: studio.tool == StudioTool.line,
                            onTap: () {
                              studio.tool = StudioTool.line;
                              onChanged();
                            },
                          ),
                          _ToolPill(
                            icon: LucideIcons.arrowUpRight,
                            label: 'Flèche',
                            active: studio.tool == StudioTool.arrow,
                            onTap: () {
                              studio.tool = StudioTool.arrow;
                              onChanged();
                            },
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      if (studio.tool == StudioTool.highlight) ...[
                        Text('Couleur du surligneur', style: TextStyle(fontSize: 12, color: palette.muted)),
                        const SizedBox(height: 6),
                        _SwatchRow(
                          colors: studioHighlightPalette,
                          selected: studio.highlightColor,
                          onSelect: (c) {
                            studio.highlightColor = c;
                            onChanged();
                          },
                        ),
                        const SizedBox(height: 6),
                        Row(
                          children: [
                            SizedBox(
                              width: 68,
                              child: Text(
                                'Opacité',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 12, color: palette.muted),
                              ),
                            ),
                            Expanded(
                              child: Slider(
                                value: studio.highlightOpacity.clamp(0.15, 0.85),
                                min: 0.15,
                                max: 0.85,
                                onChanged: (v) {
                                  studio.highlightOpacity = v;
                                  onChanged();
                                },
                              ),
                            ),
                            SizedBox(
                              width: 42,
                              child: Text(
                                '${(studio.highlightOpacity * 100).round()}%',
                                maxLines: 1,
                                softWrap: false,
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                          ],
                        ),
                      ] else ...[
                        Text('Couleur du trait / pinceau', style: TextStyle(fontSize: 12, color: palette.muted)),
                        const SizedBox(height: 6),
                        _SwatchRow(
                          colors: studioInkPalette,
                          selected: studio.strokeColor,
                          onSelect: (c) {
                            studio.strokeColor = c;
                            onChanged();
                          },
                        ),
                        if (studio.tool == StudioTool.rectangle || studio.tool == StudioTool.ellipse) ...[
                          const SizedBox(height: 8),
                          Row(
                            children: [
                              Checkbox(
                                value: studio.useFill,
                                visualDensity: VisualDensity.compact,
                                onChanged: (v) {
                                  studio.useFill = v ?? false;
                                  onChanged();
                                },
                              ),
                              const Expanded(
                                child: Text(
                                  'Colorier l\'intérieur',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(fontSize: 12.5),
                                ),
                              ),
                              if (studio.useFill) ...[
                                const SizedBox(width: 6),
                                _ColorPickerChip(
                                  tooltip: 'Couleur de remplissage',
                                  color: studio.fillColor,
                                  palette: [...studioHighlightPalette, ...studioInkPalette],
                                  onSelected: (c) {
                                    studio.fillColor = c;
                                    onChanged();
                                  },
                                ),
                              ],
                            ],
                          ),
                        ],
                        const SizedBox(height: 6),
                        Row(
                          children: [
                            SizedBox(
                              width: 68,
                              child: Text(
                                'Épaisseur',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 12, color: palette.muted),
                              ),
                            ),
                            Expanded(
                              child: Slider(
                                value: studio.strokeWidth.clamp(1.0, 16.0),
                                min: 1.0,
                                max: 16.0,
                                divisions: 30,
                                onChanged: (v) {
                                  studio.strokeWidth = (v * 2).round() / 2.0;
                                  onChanged();
                                },
                              ),
                            ),
                            SizedBox(
                              width: 46,
                              child: Text(
                                studio.strokeWidth % 1 == 0
                                    ? '${studio.strokeWidth.toInt()} pt'
                                    : '${studio.strokeWidth.toStringAsFixed(1).replaceAll('.', ',')} pt',
                                maxLines: 1,
                                softWrap: false,
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                          ],
                        ),
                        Row(
                          children: [
                            SizedBox(
                              width: 68,
                              child: Text(
                                'Opacité',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 12, color: palette.muted),
                              ),
                            ),
                            Expanded(
                              child: Slider(
                                value: studio.opacity.clamp(0.15, 1.0),
                                min: 0.15,
                                max: 1.0,
                                onChanged: (v) {
                                  studio.opacity = v;
                                  onChanged();
                                },
                              ),
                            ),
                            SizedBox(
                              width: 42,
                              child: Text(
                                '${(studio.opacity * 100).round()}%',
                                maxLines: 1,
                                softWrap: false,
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ],
                  ),

                  // ---------------------------------------------------------
                  // 3. TABLEAUX, SIGNATURE & IMAGES
                  // ---------------------------------------------------------
                  sectionCard(
                    title: 'Tableaux, signature et images',
                    icon: LucideIcons.layoutPanelTop,
                    children: [
                      if (hasSelectedTable) ...[
                        FilledButton.icon(
                          onPressed: busy ? null : onEditSelectedTable,
                          icon: const Icon(LucideIcons.pencil, size: 15),
                          label: const Text(
                            'Modifier le tableau sélectionné…',
                            overflow: TextOverflow.ellipsis,
                          ),
                          style: FilledButton.styleFrom(
                            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                            minimumSize: const Size(0, 38),
                          ),
                        ),
                        const SizedBox(height: 6),
                      ],
                      FilledButton.tonalIcon(
                        onPressed: busy ? null : onOpenNewTableBuilder,
                        icon: const Icon(LucideIcons.table2, size: 16),
                        label: const Text(
                          'Nouveau tableau…',
                          overflow: TextOverflow.ellipsis,
                        ),
                        style: FilledButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                          minimumSize: const Size(0, 38),
                        ),
                      ),
                      if (studio.pendingTable != null) ...[
                        const SizedBox(height: 6),
                        OutlinedButton.icon(
                          onPressed: () {
                            studio.tool = StudioTool.table;
                            onChanged();
                          },
                          icon: const Icon(LucideIcons.mousePointerClick, size: 15),
                          label: Text(
                            studio.tool == StudioTool.table
                                ? 'Cliquez sur la page pour poser'
                                : 'Poser le modèle (${studio.pendingTable!.rowCount}×${studio.pendingTable!.colCount})',
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 12),
                          ),
                          style: OutlinedButton.styleFrom(
                            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                            minimumSize: const Size(0, 34),
                          ),
                        ),
                      ],
                      const SizedBox(height: 8),
                      FilledButton.tonalIcon(
                        onPressed: busy ? null : onOpenSignatureStudio,
                        icon: const Icon(LucideIcons.signature, size: 16),
                        label: Text(
                          studio.activeSignature == null ? 'Signer le document…' : 'Changer de signature…',
                          overflow: TextOverflow.ellipsis,
                        ),
                        style: FilledButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                          minimumSize: const Size(0, 38),
                        ),
                      ),
                      if (studio.activeSignature != null) ...[
                        const SizedBox(height: 8),
                        InkWell(
                          borderRadius: BorderRadius.circular(8),
                          onTap: () {
                            studio.tool = StudioTool.signature;
                            onChanged();
                          },
                          child: Container(
                            height: 52,
                            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                            decoration: BoxDecoration(
                              color: Colors.white,
                              borderRadius: BorderRadius.circular(8),
                              border: Border.all(
                                color: studio.tool == StudioTool.signature ? DawalColors.brand : palette.border,
                                width: studio.tool == StudioTool.signature ? 2 : 1,
                              ),
                            ),
                            child: Row(
                              children: [
                                Expanded(child: SignaturePreview(signature: studio.activeSignature!)),
                                const SizedBox(width: 6),
                                Text(
                                  studio.tool == StudioTool.signature ? 'Cliquer\npage' : 'Poser',
                                  textAlign: TextAlign.right,
                                  style: const TextStyle(fontSize: 11, color: DawalColors.brand, fontWeight: FontWeight.w700),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ],
                      const SizedBox(height: 8),
                      OutlinedButton.icon(
                        onPressed: busy ? null : onPickImageToPlace,
                        icon: const Icon(LucideIcons.imagePlus, size: 16),
                        label: Text(
                          studio.pendingImagePath == null
                              ? 'Insérer une image…'
                              : 'Changer : ${studio.pendingImagePath!.split(RegExp(r'[\\/]')).last}',
                          overflow: TextOverflow.ellipsis,
                        ),
                        style: OutlinedButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                          minimumSize: const Size(0, 38),
                        ),
                      ),
                      if (studio.pendingImagePath != null) ...[
                        const SizedBox(height: 6),
                        OutlinedButton.icon(
                          onPressed: () {
                            studio.tool = StudioTool.addImage;
                            onChanged();
                          },
                          icon: const Icon(LucideIcons.mousePointerClick, size: 15),
                          label: Text(
                            studio.tool == StudioTool.addImage
                                ? 'Cliquez sur la page pour poser'
                                : 'Poser cette image sur la page',
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 12),
                          ),
                          style: OutlinedButton.styleFrom(
                            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                            minimumSize: const Size(0, 34),
                          ),
                        ),
                      ],
                    ],
                  ),

                  // ---------------------------------------------------------
                  // 4. NORMES PDF : MARGES, REPÈRES & EN-TÊTES / PIEDS DE PAGE
                  // ---------------------------------------------------------
                  sectionCard(
                    title: 'Mise en page, marges & en-têtes',
                    icon: LucideIcons.ruler,
                    children: [
                      // Norme de marges PDF
                      Container(
                        height: 34,
                        padding: const EdgeInsets.symmetric(horizontal: 10),
                        decoration: BoxDecoration(
                          color: palette.surface,
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(color: palette.border),
                        ),
                        child: DropdownButtonHideUnderline(
                          child: DropdownButton<PageMarginPreset>(
                            value: studio.margins.preset,
                            isExpanded: true,
                            isDense: true,
                            items: const [
                              DropdownMenuItem(
                                value: PageMarginPreset.standard,
                                child: Text('Marges Standard (20 mm)', style: TextStyle(fontSize: 12.5)),
                              ),
                              DropdownMenuItem(
                                value: PageMarginPreset.wordNormal,
                                child: Text('Marges Normales (25 mm)', style: TextStyle(fontSize: 12.5)),
                              ),
                              DropdownMenuItem(
                                value: PageMarginPreset.narrow,
                                child: Text('Marges Étroites (12,7 mm)', style: TextStyle(fontSize: 12.5)),
                              ),
                              DropdownMenuItem(
                                value: PageMarginPreset.wide,
                                child: Text('Marges Larges (30 mm)', style: TextStyle(fontSize: 12.5)),
                              ),
                              DropdownMenuItem(
                                value: PageMarginPreset.custom,
                                child: Text('Marges personnalisées…', style: TextStyle(fontSize: 12.5)),
                              ),
                            ],
                            onChanged: (p) {
                              if (p == null) return;
                              studio.margins = p == PageMarginPreset.custom
                                  ? studio.margins.copyWith(preset: PageMarginPreset.custom)
                                  : PageMarginSettings.fromPreset(p);
                              studio.showMarginGuides = true;
                              onChanged();
                            },
                          ),
                        ),
                      ),
                      if (studio.margins.preset == PageMarginPreset.custom) ...[
                        const SizedBox(height: 8),
                        Row(
                          children: [
                            Expanded(
                              child: _MarginMmStepper(
                                label: 'H',
                                valueMm: studio.margins.topMm,
                                onChanged: (v) {
                                  studio.margins = studio.margins.copyWith(preset: PageMarginPreset.custom, topMm: v);
                                  onChanged();
                                },
                              ),
                            ),
                            const SizedBox(width: 6),
                            Expanded(
                              child: _MarginMmStepper(
                                label: 'B',
                                valueMm: studio.margins.bottomMm,
                                onChanged: (v) {
                                  studio.margins = studio.margins.copyWith(preset: PageMarginPreset.custom, bottomMm: v);
                                  onChanged();
                                },
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Row(
                          children: [
                            Expanded(
                              child: _MarginMmStepper(
                                label: 'G',
                                valueMm: studio.margins.leftMm,
                                onChanged: (v) {
                                  studio.margins = studio.margins.copyWith(preset: PageMarginPreset.custom, leftMm: v);
                                  onChanged();
                                },
                              ),
                            ),
                            const SizedBox(width: 6),
                            Expanded(
                              child: _MarginMmStepper(
                                label: 'D',
                                valueMm: studio.margins.rightMm,
                                onChanged: (v) {
                                  studio.margins = studio.margins.copyWith(preset: PageMarginPreset.custom, rightMm: v);
                                  onChanged();
                                },
                              ),
                            ),
                          ],
                        ),
                      ],
                      const SizedBox(height: 8),
                      Row(
                        children: [
                          Checkbox(
                            value: studio.showMarginGuides,
                            visualDensity: VisualDensity.compact,
                            onChanged: (v) {
                              studio.showMarginGuides = v ?? false;
                              onChanged();
                            },
                          ),
                          const Expanded(
                            child: Text(
                              'Afficher les marges PDF',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(fontSize: 12.5),
                            ),
                          ),
                        ],
                      ),
                      Row(
                        children: [
                          Checkbox(
                            value: studio.magneticSnap,
                            visualDensity: VisualDensity.compact,
                            onChanged: (v) {
                              studio.magneticSnap = v ?? true;
                              onChanged();
                            },
                          ),
                          const Expanded(
                            child: Text(
                              'Repères magnétiques (centre / marges)',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(fontSize: 12.5),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      OutlinedButton.icon(
                        onPressed: busy ? null : onOpenHeaderFooter,
                        icon: const Icon(LucideIcons.panelTop, size: 15),
                        label: Text(
                          hasHeaderFooter ? 'Modifier en-tête / pied de page…' : 'En-tête et pied de page…',
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600),
                        ),
                        style: OutlinedButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
                          minimumSize: const Size(0, 36),
                        ),
                      ),
                    ],
                  ),

                  // ---------------------------------------------------------
                  // 5. MODIFIER LA PAGE
                  // ---------------------------------------------------------
                  sectionCard(
                    title: 'Modifier la page (${currentPage + 1}/$pageCount)',
                    icon: LucideIcons.fileCog,
                    children: [
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          _PageActionIcon(
                            tooltip: 'Pivoter à gauche (90°)',
                            icon: LucideIcons.rotateCcw,
                            onTap: busy ? null : () => onRotatePage(-90),
                          ),
                          _PageActionIcon(
                            tooltip: 'Pivoter à droite (90°)',
                            icon: LucideIcons.rotateCw,
                            onTap: busy ? null : () => onRotatePage(90),
                          ),
                          _AddPageMenuButton(
                            enabled: !busy,
                            onAddBlank: onAddBlankPage,
                            onAddImage: onAddImagePage,
                          ),
                          _PageActionIcon(
                            tooltip: 'Supprimer cette page',
                            icon: LucideIcons.trash2,
                            onTap: busy || pageCount <= 1 ? null : onDeleteCurrentPage,
                          ),
                          if (onOpenOrganize != null)
                            _PageActionIcon(
                              tooltip: 'Organiser toutes les pages',
                              icon: LucideIcons.layoutGrid,
                              onTap: busy ? null : onOpenOrganize,
                            ),
                        ],
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      );
  }
}

class _ToggleSquare extends StatelessWidget {
  const _ToggleSquare({
    required this.tooltip,
    required this.active,
    required this.onTap,
    required this.child,
  });
  final String tooltip;
  final bool active;
  final VoidCallback onTap;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Tooltip(
      message: tooltip,
      child: InkWell(
        canRequestFocus: false,
        borderRadius: BorderRadius.circular(7),
        onTap: onTap,
        child: Container(
          width: 32,
          height: 32,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: active ? DawalColors.brand.withValues(alpha: 0.16) : palette.surface,
            borderRadius: BorderRadius.circular(7),
            border: Border.all(color: active ? DawalColors.brand : palette.border),
          ),
          child: DefaultTextStyle.merge(
            style: TextStyle(color: active ? DawalColors.brand : null),
            child: IconTheme.merge(
              data: IconThemeData(color: active ? DawalColors.brand : null),
              child: child,
            ),
          ),
        ),
      ),
    );
  }
}

class _PresetChip extends StatelessWidget {
  const _PresetChip({required this.label, required this.active, required this.onTap});
  final String label;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return InkWell(
      canRequestFocus: false,
      borderRadius: BorderRadius.circular(7),
      onTap: onTap,
      child: Container(
        height: 28,
        alignment: Alignment.center,
        padding: const EdgeInsets.symmetric(horizontal: 6),
        decoration: BoxDecoration(
          color: active ? DawalColors.brand.withValues(alpha: 0.16) : palette.surface,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: active ? DawalColors.brand : palette.border),
        ),
        child: Text(
          label,
          maxLines: 1,
          softWrap: false,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontSize: 11.5,
            fontWeight: active ? FontWeight.w700 : FontWeight.w600,
            color: active ? DawalColors.brand : null,
          ),
        ),
      ),
    );
  }
}

class _AlignButton extends StatelessWidget {
  const _AlignButton({required this.align, required this.onChanged});
  final TextAlignDto align;
  final ValueChanged<TextAlignDto> onChanged;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final icon = switch (align) {
      TextAlignDto.left => LucideIcons.alignLeft,
      TextAlignDto.center => LucideIcons.alignCenter,
      TextAlignDto.right => LucideIcons.alignRight,
      TextAlignDto.justify => LucideIcons.alignJustify,
    };
    return PopupMenuButton<TextAlignDto>(
      tooltip: 'Alignement du texte',
      onSelected: onChanged,
      itemBuilder: (_) => const [
        PopupMenuItem(
          value: TextAlignDto.left,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: Row(children: [Icon(LucideIcons.alignLeft, size: 16), SizedBox(width: 8), Text('Aligner à gauche')]),
          ),
        ),
        PopupMenuItem(
          value: TextAlignDto.center,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: Row(children: [Icon(LucideIcons.alignCenter, size: 16), SizedBox(width: 8), Text('Centrer')]),
          ),
        ),
        PopupMenuItem(
          value: TextAlignDto.right,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: Row(children: [Icon(LucideIcons.alignRight, size: 16), SizedBox(width: 8), Text('Aligner à droite')]),
          ),
        ),
        PopupMenuItem(
          value: TextAlignDto.justify,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: Row(children: [Icon(LucideIcons.alignJustify, size: 16), SizedBox(width: 8), Text('Justifier')]),
          ),
        ),
      ],
      child: Container(
        width: 32,
        height: 32,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: palette.surface,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: palette.border),
        ),
        child: Icon(icon, size: 16),
      ),
    );
  }
}

class _ColorPickerChip extends StatelessWidget {
  const _ColorPickerChip({
    required this.tooltip,
    required this.color,
    required this.palette,
    required this.onSelected,
  });

  final String tooltip;
  final int color;
  final List<int> palette;
  final ValueChanged<int> onSelected;

  @override
  Widget build(BuildContext context) {
    final dawal = DawalPalette.of(context);
    return PopupMenuButton<int>(
      tooltip: tooltip,
      onSelected: onSelected,
      itemBuilder: (_) => [
        PopupMenuItem<int>(
          enabled: false,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: SizedBox(
              width: 210,
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final c in palette)
                    InkWell(
                      borderRadius: BorderRadius.circular(14),
                      onTap: () => Navigator.pop(context, c),
                      child: Container(
                        width: 24,
                        height: 24,
                        decoration: BoxDecoration(
                          color: Color(0xFF000000 | c),
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: c == color ? DawalColors.brand : dawal.border,
                            width: c == color ? 2.5 : 1,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ],
      child: Container(
        width: 32,
        height: 32,
        padding: const EdgeInsets.all(5),
        decoration: BoxDecoration(
          color: dawal.surface,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: dawal.border),
        ),
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: Color(0xFF000000 | color),
            borderRadius: BorderRadius.circular(4),
            border: Border.all(color: dawal.border),
          ),
        ),
      ),
    );
  }
}

class _OptionalBgChip extends StatelessWidget {
  const _OptionalBgChip({required this.tooltip, required this.color, required this.onSelected});
  final String tooltip;
  final int? color;
  final ValueChanged<int?> onSelected;

  @override
  Widget build(BuildContext context) {
    final dawal = DawalPalette.of(context);
    return PopupMenuButton<int>(
      tooltip: tooltip,
      onSelected: (v) => onSelected(v < 0 ? null : v),
      itemBuilder: (_) => [
        const PopupMenuItem<int>(
          value: -1,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: Row(children: [Icon(LucideIcons.ban, size: 15), SizedBox(width: 8), Text('Fond transparent')]),
          ),
        ),
        PopupMenuItem<int>(
          enabled: false,
          child: TapRegion(
            groupId: dawalTextEditTapGroup,
            child: SizedBox(
              width: 200,
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final c in [...studioHighlightPalette, 0xFFFFFF, 0x1E293B])
                    InkWell(
                      borderRadius: BorderRadius.circular(14),
                      onTap: () => Navigator.pop(context, c),
                      child: Container(
                        width: 24,
                        height: 24,
                        decoration: BoxDecoration(
                          color: Color(0xFF000000 | c),
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: c == color ? DawalColors.brand : dawal.border,
                            width: c == color ? 2.5 : 1,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ],
      child: Container(
        width: 32,
        height: 32,
        padding: const EdgeInsets.all(5),
        decoration: BoxDecoration(
          color: dawal.surface,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: color != null ? DawalColors.brand : dawal.border),
        ),
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: color == null ? Colors.transparent : Color(0xFF000000 | color!),
            borderRadius: BorderRadius.circular(4),
            border: Border.all(color: dawal.muted),
          ),
          child: color == null ? Icon(LucideIcons.paintBucket, size: 13, color: dawal.muted) : null,
        ),
      ),
    );
  }
}

class _CompactDropdown<T> extends StatelessWidget {
  const _CompactDropdown({
    required this.icon,
    required this.tooltip,
    required this.value,
    required this.items,
    required this.onChanged,
  });

  final IconData icon;
  final String tooltip;
  final T value;
  final List<DropdownMenuItem<T>> items;
  final ValueChanged<T?> onChanged;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Tooltip(
      message: tooltip,
      child: Container(
        height: 32,
        padding: const EdgeInsets.symmetric(horizontal: 7),
        decoration: BoxDecoration(
          color: palette.surface,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: palette.border),
        ),
        child: Row(
          children: [
            Icon(icon, size: 14, color: palette.muted),
            const SizedBox(width: 5),
            Expanded(
              child: DropdownButtonHideUnderline(
                child: DropdownButton<T>(
                  value: value,
                  isDense: true,
                  isExpanded: true,
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(fontSize: 12.5),
                  items: items,
                  onChanged: onChanged,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ToolPill extends StatelessWidget {
  const _ToolPill({
    required this.icon,
    required this.label,
    required this.active,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return InkWell(
      borderRadius: BorderRadius.circular(8),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
        decoration: BoxDecoration(
          color: active ? DawalColors.brand.withValues(alpha: 0.16) : palette.surface,
          borderRadius: BorderRadius.circular(8),
          border: Border.all(color: active ? DawalColors.brand : palette.border),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 14, color: active ? DawalColors.brand : null),
            const SizedBox(width: 5),
            Text(
              label,
              style: TextStyle(
                fontSize: 12,
                fontWeight: active ? FontWeight.w700 : FontWeight.w500,
                color: active ? DawalColors.brand : null,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SwatchRow extends StatelessWidget {
  const _SwatchRow({
    required this.colors,
    required this.selected,
    required this.onSelect,
  });

  final List<int> colors;
  final int selected;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Wrap(
      spacing: 7,
      runSpacing: 7,
      children: [
        for (final c in colors)
          InkWell(
            borderRadius: BorderRadius.circular(12),
            onTap: () => onSelect(c),
            child: Container(
              width: 22,
              height: 22,
              decoration: BoxDecoration(
                color: Color(0xFF000000 | c),
                shape: BoxShape.circle,
                border: Border.all(
                  color: c == selected ? DawalColors.brand : palette.border,
                  width: c == selected ? 2.5 : 1,
                ),
              ),
            ),
          ),
      ],
    );
  }
}

class _PageActionIcon extends StatelessWidget {
  const _PageActionIcon({required this.tooltip, required this.icon, required this.onTap});
  final String tooltip;
  final IconData icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Container(
      width: 38,
      height: 38,
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: palette.border),
      ),
      child: IconButton(
        tooltip: tooltip,
        onPressed: onTap,
        padding: EdgeInsets.zero,
        visualDensity: VisualDensity.compact,
        icon: Icon(icon, size: 17),
      ),
    );
  }
}

class _AddPageMenuButton extends StatelessWidget {
  const _AddPageMenuButton({
    required this.enabled,
    required this.onAddBlank,
    required this.onAddImage,
  });

  final bool enabled;
  final void Function(CreatePageFormatDto format, bool landscape) onAddBlank;
  final VoidCallback onAddImage;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Container(
      width: 38,
      height: 38,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: palette.border),
      ),
      child: PopupMenuButton<String>(
        tooltip: 'Ajouter une page après celle-ci',
        enabled: enabled,
        onSelected: (v) {
          switch (v) {
            case 'a4_p':
              onAddBlank(CreatePageFormatDto.a4, false);
            case 'a4_l':
              onAddBlank(CreatePageFormatDto.a4, true);
            case 'letter':
              onAddBlank(CreatePageFormatDto.letter, false);
            case 'a3':
              onAddBlank(CreatePageFormatDto.a3, false);
            case 'image':
              onAddImage();
          }
        },
        itemBuilder: (_) => const [
          PopupMenuItem(
            value: 'a4_p',
            child: Row(children: [Icon(LucideIcons.filePlus, size: 16), SizedBox(width: 8), Text('Page vierge A4 (Portrait)')]),
          ),
          PopupMenuItem(
            value: 'a4_l',
            child: Row(children: [Icon(LucideIcons.filePlus, size: 16), SizedBox(width: 8), Text('Page vierge A4 (Paysage)')]),
          ),
          PopupMenuItem(
            value: 'letter',
            child: Row(children: [Icon(LucideIcons.filePlus, size: 16), SizedBox(width: 8), Text('Page vierge Lettre US')]),
          ),
          PopupMenuItem(
            value: 'a3',
            child: Row(children: [Icon(LucideIcons.filePlus, size: 16), SizedBox(width: 8), Text('Page vierge A3')]),
          ),
          PopupMenuDivider(),
          PopupMenuItem(
            value: 'image',
            child: Row(children: [Icon(LucideIcons.imagePlus, size: 16), SizedBox(width: 8), Text('Page depuis une image…')]),
          ),
        ],
        child: const Padding(
          padding: EdgeInsets.all(8),
          child: Icon(LucideIcons.filePlus2, size: 17),
        ),
      ),
    );
  }
}

class _MarginMmStepper extends StatelessWidget {
  const _MarginMmStepper({required this.label, required this.valueMm, required this.onChanged});
  final String label;
  final double valueMm;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Container(
      height: 30,
      padding: const EdgeInsets.symmetric(horizontal: 6),
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: BorderRadius.circular(6),
        border: Border.all(color: palette.border),
      ),
      child: Row(
        children: [
          Text(label, style: TextStyle(fontSize: 11, fontWeight: FontWeight.w700, color: palette.muted)),
          const Spacer(),
          InkWell(
            onTap: () => onChanged((valueMm - 2.0).clamp(5.0, 60.0)),
            child: const Padding(padding: EdgeInsets.all(2), child: Icon(LucideIcons.minus, size: 12)),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 4),
            child: Text('${valueMm.round()} mm', style: const TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
          ),
          InkWell(
            onTap: () => onChanged((valueMm + 2.0).clamp(5.0, 60.0)),
            child: const Padding(padding: EdgeInsets.all(2), child: Icon(LucideIcons.plus, size: 12)),
          ),
        ],
      ),
    );
  }
}
