import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'studio_dialogs.dart';
import 'studio_models.dart';

/// Barre verticale flottante d'outils rapides (exactement comme la pilule latérale d'Acrobat Pro).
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
          borderRadius: BorderRadius.circular(8),
          onTap: onTap,
          child: Container(
            width: 36,
            height: 36,
            margin: const EdgeInsets.symmetric(vertical: 3),
            decoration: BoxDecoration(
              color: selected ? const Color(0xFF1473E6) : Colors.transparent,
              borderRadius: BorderRadius.circular(8),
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

    return Material(
      elevation: 6,
      color: palette.surface,
      borderRadius: BorderRadius.circular(12),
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
              tooltip: 'Colorier / Dessiner au pinceau',
              icon: LucideIcons.paintbrush,
              selected: activeTool == StudioTool.draw,
              onTap: () => onSelectTool(StudioTool.draw),
            ),
            btn(
              tooltip: 'Formes (rectangle, cercle, ligne, flèche)',
              icon: LucideIcons.shapes,
              selected: isShape,
              onTap: () => onSelectTool(isShape ? activeTool : StudioTool.rectangle),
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
    );
  }
}

/// Panneau latéral « Modifier » façon Adobe Acrobat Pro :
/// - Mettre en forme le texte (police, taille, couleur, puces, alignement, B/I/U/S, interligne, espacement)
/// - Dessiner, surligner, colorier et formes
/// - Tableaux, signature et images
/// - Modifier la page (pivoter, ajouter page vierge/image, supprimer, organiser)
class StudioEditPanel extends StatelessWidget {
  const StudioEditPanel({
    super.key,
    required this.studio,
    required this.fonts,
    required this.pageCount,
    required this.currentPage,
    required this.busy,
    required this.onChanged,
    required this.onClose,
    required this.onOpenTableBuilder,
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
  final VoidCallback onChanged;
  final VoidCallback onClose;
  final VoidCallback onOpenTableBuilder;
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

    Widget sectionTitle(String text) => Padding(
          padding: const EdgeInsets.only(top: 14, bottom: 8),
          child: Text(
            text.toUpperCase(),
            style: TextStyle(
              fontSize: 11,
              fontWeight: FontWeight.w700,
              letterSpacing: 0.7,
              color: palette.muted,
            ),
          ),
        );

    return Container(
      width: 288,
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(right: BorderSide(color: palette.border)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // En-tête du panneau « Modifier »
          Container(
            padding: const EdgeInsets.fromLTRB(16, 12, 8, 10),
            decoration: BoxDecoration(
              border: Border(bottom: BorderSide(color: palette.border)),
            ),
            child: Row(
              children: [
                const Text('Modifier', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w700)),
                const Spacer(),
                IconButton(
                  tooltip: 'Fermer le panneau Modifier (Échap)',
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
              padding: const EdgeInsets.fromLTRB(14, 4, 14, 20),
              children: [
                // -----------------------------------------------------------
                // 1. METTRE EN FORME LE TEXTE (comme Acrobat Pro)
                // -----------------------------------------------------------
                sectionTitle('Mettre en forme le texte'),
                // Sélecteur de police
                Container(
                  height: 36,
                  padding: const EdgeInsets.symmetric(horizontal: 10),
                  decoration: BoxDecoration(
                    color: palette.surfaceHigh,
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
                            child: Text(f, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13.5)),
                          ),
                      ],
                      onChanged: (v) {
                        if (v == null) return;
                        studio.fontFamily = v;
                        if (studio.tool == StudioTool.selectEdit) studio.tool = StudioTool.addText;
                        onChanged();
                      },
                    ),
                  ),
                ),
                const SizedBox(height: 8),
                // Taille + Couleur texte + Puces + Numéros + Alignement
                Row(
                  children: [
                    Container(
                      width: 68,
                      height: 34,
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      decoration: BoxDecoration(
                        color: palette.surfaceHigh,
                        borderRadius: BorderRadius.circular(8),
                        border: Border.all(color: palette.border),
                      ),
                      child: DropdownButtonHideUnderline(
                        child: DropdownButton<double>(
                          value: studio.fontSize,
                          isExpanded: true,
                          isDense: true,
                          items: [
                            for (final s in const [8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 36.0, 48.0, 64.0])
                              DropdownMenuItem(value: s, child: Text('${s.toInt()}', style: const TextStyle(fontSize: 13))),
                          ],
                          onChanged: (v) {
                            if (v == null) return;
                            studio.fontSize = v;
                            onChanged();
                          },
                        ),
                      ),
                    ),
                    const SizedBox(width: 6),
                    _ColorPickerChip(
                      tooltip: 'Couleur du texte',
                      color: studio.textColor,
                      palette: studioInkPalette,
                      onSelected: (c) {
                        studio.textColor = c;
                        onChanged();
                      },
                    ),
                    const SizedBox(width: 6),
                    _ToggleSquare(
                      tooltip: 'Liste à puces',
                      active: studio.bulletList,
                      onTap: () {
                        studio.bulletList = !studio.bulletList;
                        if (studio.bulletList) studio.numberedList = false;
                        studio.tool = StudioTool.addText;
                        onChanged();
                      },
                      child: const Icon(LucideIcons.list, size: 16),
                    ),
                    const SizedBox(width: 3),
                    _ToggleSquare(
                      tooltip: 'Liste numérotée',
                      active: studio.numberedList,
                      onTap: () {
                        studio.numberedList = !studio.numberedList;
                        if (studio.numberedList) studio.bulletList = false;
                        studio.tool = StudioTool.addText;
                        onChanged();
                      },
                      child: const Icon(LucideIcons.listOrdered, size: 16),
                    ),
                    const Spacer(),
                    _AlignButton(
                      align: studio.textAlign,
                      onChanged: (a) {
                        studio.textAlign = a;
                        onChanged();
                      },
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                // Gras, Italique, Souligné, Barré, Couleur de fond du texte
                Row(
                  children: [
                    _ToggleSquare(
                      tooltip: 'Gras',
                      active: studio.bold,
                      onTap: () {
                        studio.bold = !studio.bold;
                        onChanged();
                      },
                      child: const Text('B', style: TextStyle(fontWeight: FontWeight.w900, fontSize: 14)),
                    ),
                    const SizedBox(width: 4),
                    _ToggleSquare(
                      tooltip: 'Italique',
                      active: studio.italic,
                      onTap: () {
                        studio.italic = !studio.italic;
                        onChanged();
                      },
                      child: const Text('I', style: TextStyle(fontStyle: FontStyle.italic, fontWeight: FontWeight.w700, fontSize: 14)),
                    ),
                    const SizedBox(width: 4),
                    _ToggleSquare(
                      tooltip: 'Souligné',
                      active: studio.underline,
                      onTap: () {
                        studio.underline = !studio.underline;
                        onChanged();
                      },
                      child: const Text(
                        'U',
                        style: TextStyle(decoration: TextDecoration.underline, fontWeight: FontWeight.w700, fontSize: 14),
                      ),
                    ),
                    const SizedBox(width: 4),
                    _ToggleSquare(
                      tooltip: 'Barré',
                      active: studio.strikethrough,
                      onTap: () {
                        studio.strikethrough = !studio.strikethrough;
                        onChanged();
                      },
                      child: const Text(
                        'S',
                        style: TextStyle(decoration: TextDecoration.lineThrough, fontWeight: FontWeight.w700, fontSize: 14),
                      ),
                    ),
                    const Spacer(),
                    _OptionalBgChip(
                      tooltip: 'Fond du bloc texte',
                      color: studio.textBgColor,
                      onSelected: (c) {
                        studio.textBgColor = c;
                        onChanged();
                      },
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                // Interligne + Espacement des caractères (comme sur la capture Acrobat)
                Row(
                  children: [
                    Expanded(
                      child: _CompactDropdown<double>(
                        icon: LucideIcons.moveVertical,
                        tooltip: 'Interligne',
                        value: studio.lineSpacing,
                        items: const [
                          DropdownMenuItem(value: 1.0, child: Text('1,0')),
                          DropdownMenuItem(value: 1.15, child: Text('1,15')),
                          DropdownMenuItem(value: 1.32, child: Text('1,3')),
                          DropdownMenuItem(value: 1.5, child: Text('1,5')),
                          DropdownMenuItem(value: 1.8, child: Text('1,8')),
                          DropdownMenuItem(value: 2.0, child: Text('2,0')),
                        ],
                        onChanged: (v) {
                          if (v != null) {
                            studio.lineSpacing = v;
                            onChanged();
                          }
                        },
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: _CompactDropdown<double>(
                        icon: LucideIcons.moveHorizontal,
                        tooltip: 'Espacement des caractères (pt)',
                        value: studio.charSpacing,
                        items: const [
                          DropdownMenuItem(value: 0.0, child: Text('0,0 pt')),
                          DropdownMenuItem(value: 0.5, child: Text('0,5 pt')),
                          DropdownMenuItem(value: 1.0, child: Text('1,0 pt')),
                          DropdownMenuItem(value: 2.0, child: Text('2,0 pt')),
                          DropdownMenuItem(value: 4.0, child: Text('4,0 pt')),
                        ],
                        onChanged: (v) {
                          if (v != null) {
                            studio.charSpacing = v;
                            onChanged();
                          }
                        },
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                SizedBox(
                  height: 34,
                  child: OutlinedButton.icon(
                    onPressed: () {
                      studio.tool = StudioTool.addText;
                      onChanged();
                    },
                    icon: const Icon(LucideIcons.type, size: 16),
                    label: Text(
                      studio.tool == StudioTool.addText ? 'Cliquez sur la page pour écrire' : 'Ajouter un bloc de texte',
                      style: const TextStyle(fontSize: 12.5),
                    ),
                    style: OutlinedButton.styleFrom(
                      backgroundColor: studio.tool == StudioTool.addText ? DawalColors.brand.withValues(alpha: 0.12) : null,
                      side: studio.tool == StudioTool.addText ? const BorderSide(color: DawalColors.brand) : null,
                    ),
                  ),
                ),

                const SizedBox(height: 6),
                Divider(color: palette.border),

                // -----------------------------------------------------------
                // 2. SURLIGNER, COLORIER & FORMES
                // -----------------------------------------------------------
                sectionTitle('Surligner, colorier et formes'),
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
                // Palette couleur active pour surligneur ou trait/dessin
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
                ] else ...[
                  Text('Couleur du trait / pinceau', style: TextStyle(fontSize: 12, color: palette.muted)),
                  const SizedBox(height: 6),
                  _SwatchRow(
                    colors: studioInkPalette.take(10).toList(),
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
                        const Text('Colorier l\'intérieur', style: TextStyle(fontSize: 12.5)),
                        const Spacer(),
                        if (studio.useFill)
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
                    ),
                  ],
                  const SizedBox(height: 6),
                  Row(
                    children: [
                      Text('Épaisseur', style: TextStyle(fontSize: 12, color: palette.muted)),
                      Expanded(
                        child: Slider(
                          value: studio.strokeWidth,
                          min: 1.0,
                          max: 16.0,
                          onChanged: (v) {
                            studio.strokeWidth = v;
                            onChanged();
                          },
                        ),
                      ),
                      SizedBox(
                        width: 34,
                        child: Text('${studio.strokeWidth.toStringAsFixed(0)} pt', style: const TextStyle(fontSize: 12)),
                      ),
                    ],
                  ),
                  Row(
                    children: [
                      Text('Opacité', style: TextStyle(fontSize: 12, color: palette.muted)),
                      Expanded(
                        child: Slider(
                          value: studio.opacity,
                          min: 0.15,
                          max: 1.0,
                          onChanged: (v) {
                            studio.opacity = v;
                            onChanged();
                          },
                        ),
                      ),
                      SizedBox(
                        width: 34,
                        child: Text('${(studio.opacity * 100).round()}%', style: const TextStyle(fontSize: 12)),
                      ),
                    ],
                  ),
                ],

                Divider(color: palette.border),

                // -----------------------------------------------------------
                // 3. TABLEAUX, SIGNER & IMAGES
                // -----------------------------------------------------------
                sectionTitle('Tableaux, signature et images'),
                FilledButton.tonalIcon(
                  onPressed: busy ? null : onOpenTableBuilder,
                  icon: const Icon(LucideIcons.table2, size: 17),
                  label: Text(
                    studio.pendingTable == null
                        ? 'Créer / Insérer un tableau…'
                        : 'Tableau prêt (${studio.pendingTable!.rowCount}×${studio.pendingTable!.colCount}) — Modifier…',
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                const SizedBox(height: 8),
                FilledButton.tonalIcon(
                  onPressed: busy ? null : onOpenSignatureStudio,
                  icon: const Icon(LucideIcons.signature, size: 17),
                  label: Text(
                    studio.activeSignature == null ? 'Signer le document…' : 'Changer de signature…',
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
                      height: 54,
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
                  icon: const Icon(LucideIcons.imagePlus, size: 17),
                  label: Text(
                    studio.pendingImagePath == null
                        ? 'Insérer une image sur la page…'
                        : 'Image prête : ${studio.pendingImagePath!.split(RegExp(r'[\\/]')).last}',
                    overflow: TextOverflow.ellipsis,
                  ),
                ),

                const SizedBox(height: 6),
                Divider(color: palette.border),

                // -----------------------------------------------------------
                // 4. MODIFIER LA PAGE (comme la section « Modify Page » d'Acrobat)
                // -----------------------------------------------------------
                sectionTitle('Modifier la page (${currentPage + 1}/$pageCount)'),
                Row(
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
        borderRadius: BorderRadius.circular(7),
        onTap: onTap,
        child: Container(
          width: 32,
          height: 32,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: active ? DawalColors.brand.withValues(alpha: 0.16) : palette.surfaceHigh,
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
    };
    return PopupMenuButton<TextAlignDto>(
      tooltip: 'Alignement du texte',
      onSelected: onChanged,
      itemBuilder: (_) => const [
        PopupMenuItem(
          value: TextAlignDto.left,
          child: Row(children: [Icon(LucideIcons.alignLeft, size: 16), SizedBox(width: 8), Text('Aligner à gauche')]),
        ),
        PopupMenuItem(
          value: TextAlignDto.center,
          child: Row(children: [Icon(LucideIcons.alignCenter, size: 16), SizedBox(width: 8), Text('Centrer')]),
        ),
        PopupMenuItem(
          value: TextAlignDto.right,
          child: Row(children: [Icon(LucideIcons.alignRight, size: 16), SizedBox(width: 8), Text('Aligner à droite')]),
        ),
      ],
      child: Container(
        width: 32,
        height: 32,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: palette.surfaceHigh,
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
          child: SizedBox(
            width: 210,
            child: Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final c in palette)
                  InkWell(
                    borderRadius: BorderRadius.circular(14),
                    onTap: () {
                      Navigator.pop(context, c);
                    },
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
      ],
      child: Container(
        width: 32,
        height: 32,
        padding: const EdgeInsets.all(5),
        decoration: BoxDecoration(
          color: dawal.surfaceHigh,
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
          child: Row(children: [Icon(LucideIcons.ban, size: 15), SizedBox(width: 8), Text('Fond transparent')]),
        ),
        PopupMenuItem<int>(
          enabled: false,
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
      ],
      child: Container(
        height: 32,
        padding: const EdgeInsets.symmetric(horizontal: 8),
        decoration: BoxDecoration(
          color: dawal.surfaceHigh,
          borderRadius: BorderRadius.circular(7),
          border: Border.all(color: color != null ? DawalColors.brand : dawal.border),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 14,
              height: 14,
              decoration: BoxDecoration(
                color: color == null ? Colors.transparent : Color(0xFF000000 | color!),
                borderRadius: BorderRadius.circular(3),
                border: Border.all(color: dawal.muted),
              ),
              child: color == null ? Icon(LucideIcons.slash, size: 11, color: dawal.muted) : null,
            ),
            const SizedBox(width: 5),
            const Text('Fond', style: TextStyle(fontSize: 12)),
          ],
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
          color: palette.surfaceHigh,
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
          color: active ? DawalColors.brand.withValues(alpha: 0.16) : palette.surfaceHigh,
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
    return IconButton(
      tooltip: tooltip,
      onPressed: onTap,
      visualDensity: VisualDensity.compact,
      icon: Icon(icon, size: 18),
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
    return PopupMenuButton<String>(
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
        child: Icon(LucideIcons.filePlus2, size: 18),
      ),
    );
  }
}
