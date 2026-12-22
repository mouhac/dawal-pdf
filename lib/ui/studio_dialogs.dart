import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'studio_models.dart';

/// Résultat du constructeur de tableau.
class TableBuilderResult {
  const TableBuilderResult({required this.draft, required this.placeInteractive});
  final TableDraft draft;
  final bool placeInteractive;
}

class _TablePreset {
  const _TablePreset({
    required this.name,
    required this.headerBg,
    required this.headerText,
    required this.zebraBg,
    required this.borderColor,
  });
  final String name;
  final int headerBg;
  final int headerText;
  final int zebraBg;
  final int borderColor;
}

const _tablePresets = <_TablePreset>[
  _TablePreset(
    name: 'Marine',
    headerBg: 0x1E3A5F,
    headerText: 0xFFFFFF,
    zebraBg: 0xF1F5F9,
    borderColor: 0x94A3B8,
  ),
  _TablePreset(
    name: 'Corail',
    headerBg: 0xE5483B,
    headerText: 0xFFFFFF,
    zebraBg: 0xFEF2F2,
    borderColor: 0xFCA5A5,
  ),
  _TablePreset(
    name: 'Ardoise',
    headerBg: 0x334155,
    headerText: 0xFFFFFF,
    zebraBg: 0xF8FAFC,
    borderColor: 0xCBD5E1,
  ),
  _TablePreset(
    name: 'Émeraude',
    headerBg: 0x0F766E,
    headerText: 0xFFFFFF,
    zebraBg: 0xF0FDFA,
    borderColor: 0x99F6E4,
  ),
  _TablePreset(
    name: 'Minimal',
    headerBg: 0xF1F5F9,
    headerText: 0x111827,
    zebraBg: 0xFFFFFF,
    borderColor: 0xCBD5E1,
  ),
];

/// Ouvre le constructeur interactif de tableau (lignes, colonnes, style, cellules éditables).
/// Lorsque `isEditingExisting` vaut `true`, la fenêtre s'ouvre en mode « Modifier le tableau »
/// avec un bouton principal « Appliquer les modifications » qui remplace le tableau en place.
Future<TableBuilderResult?> showTableBuilderDialog(
  BuildContext context, {
  required List<String> fonts,
  TableDraft? initial,
  double maxPageWidthPt = 500.0,
  bool isEditingExisting = false,
}) {
  return showDialog<TableBuilderResult>(
    context: context,
    builder: (_) => _TableBuilderDialog(
      fonts: fonts,
      initial: initial,
      maxPageWidthPt: maxPageWidthPt,
      isEditingExisting: isEditingExisting,
    ),
  );
}

class _TableBuilderDialog extends StatefulWidget {
  const _TableBuilderDialog({
    required this.fonts,
    required this.initial,
    required this.maxPageWidthPt,
    required this.isEditingExisting,
  });

  final List<String> fonts;
  final TableDraft? initial;
  final double maxPageWidthPt;
  final bool isEditingExisting;

  @override
  State<_TableBuilderDialog> createState() => _TableBuilderDialogState();
}

class _TableBuilderDialogState extends State<_TableBuilderDialog> {
  late List<List<TextEditingController>> _grid;
  late bool _headerRow;
  late bool _zebra;
  late int _headerBg;
  late int _headerText;
  late int _zebraBg;
  late int _borderColor;
  late double _borderWidth;
  late int _textColor;
  late String _fontFamily;
  late double _fontSize;
  late bool _bold;
  late bool _italic;
  late bool _underline;
  late double _widthPt;

  late List<double> _colWeights;
  late int? _cellBg;
  late double _cellPadding;

  static const _tableFontSizes = <double>[8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0];
  static const _tableBorderWidths = <double>[0.5, 0.75, 1.0, 1.5];

  @override
  void initState() {
    super.initState();
    final init = widget.initial;
    _headerRow = init?.headerRow ?? true;
    _zebra = init == null ? true : init.zebraBg != null;
    _headerBg = init?.headerBg ?? _tablePresets.first.headerBg;
    _headerText = init?.headerTextColor ?? _tablePresets.first.headerText;
    _zebraBg = init?.zebraBg ?? _tablePresets.first.zebraBg;
    _borderColor = init?.borderColor ?? _tablePresets.first.borderColor;
    final rawBw = init?.borderWidth ?? 0.75;
    _borderWidth = _tableBorderWidths.reduce((a, b) => (a - rawBw).abs() < (b - rawBw).abs() ? a : b);
    _textColor = init?.textColor ?? 0x111827;
    _fontFamily = init?.fontFamily ?? (widget.fonts.isNotEmpty ? widget.fonts.first : 'Arial');
    final rawSize = init?.fontSize ?? 11.0;
    _fontSize = _tableFontSizes.reduce((a, b) => (a - rawSize).abs() < (b - rawSize).abs() ? a : b);
    _bold = init?.bold ?? false;
    _italic = init?.italic ?? false;
    _underline = init?.underline ?? false;
    _colWeights = init?.colWeights.toList() ?? const [];
    _cellBg = init == null ? 0xFFFFFF : init.cellBg;
    _cellPadding = init?.cellPadding ?? 6.0;
    final maxW = math.max(160.0, widget.maxPageWidthPt);
    _widthPt = (init?.widthPt ?? (maxW * 0.84)).clamp(160.0, maxW);

    if (init != null && init.rows.isNotEmpty) {
      final maxCols = init.rows.fold<int>(1, (acc, r) => math.max(acc, r.length));
      _grid = [
        for (final row in init.rows)
          [
            for (var c = 0; c < maxCols; c++)
              TextEditingController(text: c < row.length ? row[c] : ''),
          ],
      ];
    } else {
      _grid = [
        [
          TextEditingController(text: 'Colonne 1'),
          TextEditingController(text: 'Colonne 2'),
          TextEditingController(text: 'Colonne 3'),
        ],
        [
          TextEditingController(text: 'Élément A'),
          TextEditingController(text: 'Détail'),
          TextEditingController(text: '100'),
        ],
        [
          TextEditingController(text: 'Élément B'),
          TextEditingController(text: 'Détail'),
          TextEditingController(text: '200'),
        ],
        [
          TextEditingController(text: 'Total'),
          TextEditingController(text: ''),
          TextEditingController(text: '300'),
        ],
      ];
    }
  }

  @override
  void dispose() {
    for (final row in _grid) {
      for (final c in row) {
        c.dispose();
      }
    }
    super.dispose();
  }

  int get _rows => _grid.length;
  int get _cols => _grid.isEmpty ? 0 : _grid.first.length;

  void _addRow() {
    if (_rows >= 25) return;
    setState(() {
      _grid.add([for (var c = 0; c < _cols; c++) TextEditingController()]);
    });
  }

  void _removeRow() {
    if (_rows <= 1) return;
    setState(() {
      final removed = _grid.removeLast();
      for (final c in removed) {
        c.dispose();
      }
    });
  }

  void _addCol() {
    if (_cols >= 10) return;
    setState(() {
      for (var r = 0; r < _rows; r++) {
        _grid[r].add(TextEditingController(text: r == 0 && _headerRow ? 'Colonne ${_cols + 1}' : ''));
      }
    });
  }

  void _removeCol() {
    if (_cols <= 1) return;
    setState(() {
      for (final row in _grid) {
        row.removeLast().dispose();
      }
    });
  }

  TableDraft _buildDraft() => TableDraft(
        rows: [
          for (final row in _grid) [for (final c in row) c.text],
        ],
        colWeights: _colWeights.length == _cols ? _colWeights : const [],
        headerRow: _headerRow,
        headerBg: _headerBg,
        headerTextColor: _headerText,
        cellBg: _cellBg,
        zebraBg: _zebra ? _zebraBg : null,
        borderColor: _borderColor,
        borderWidth: _borderWidth,
        fontFamily: _fontFamily,
        fontSize: _fontSize,
        textColor: _textColor,
        bold: _bold,
        italic: _italic,
        underline: _underline,
        cellPadding: _cellPadding,
        widthPt: _widthPt,
      );

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final fontOptions = widget.fonts.contains(_fontFamily) ? widget.fonts : [_fontFamily, ...widget.fonts];

    return Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 860, maxHeight: 680),
        child: Padding(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Icon(LucideIcons.table2, color: DawalColors.brand, size: 22),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      widget.isEditingExisting ? 'Modifier le tableau existant' : 'Créer un nouveau tableau',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 19, fontWeight: FontWeight.w700),
                    ),
                  ),
                  const SizedBox(width: 8),
                  IconButton(onPressed: () => Navigator.pop(context), icon: const Icon(LucideIcons.x)),
                ],
              ),
              const SizedBox(height: 12),
              // Barre de configuration du tableau
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                decoration: BoxDecoration(
                  color: palette.surfaceHigh,
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(color: palette.border),
                ),
                child: Wrap(
                  spacing: 16,
                  runSpacing: 10,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    _StepperChip(label: 'Lignes', value: _rows, onMinus: _removeRow, onPlus: _addRow),
                    _StepperChip(label: 'Colonnes', value: _cols, onMinus: _removeCol, onPlus: _addCol),
                    // Styles / Thèmes de tableau
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text('Style : ', style: TextStyle(fontSize: 12.5, color: palette.muted)),
                        for (final p in _tablePresets)
                          Padding(
                            padding: const EdgeInsets.only(right: 6),
                            child: Tooltip(
                              message: p.name,
                              child: InkWell(
                                borderRadius: BorderRadius.circular(12),
                                onTap: () => setState(() {
                                  _headerBg = p.headerBg;
                                  _headerText = p.headerText;
                                  _zebraBg = p.zebraBg;
                                  _borderColor = p.borderColor;
                                }),
                                child: Container(
                                  width: 22,
                                  height: 22,
                                  decoration: BoxDecoration(
                                    color: Color(0xFF000000 | p.headerBg),
                                    shape: BoxShape.circle,
                                    border: Border.all(
                                      color: _headerBg == p.headerBg ? DawalColors.brand : palette.border,
                                      width: _headerBg == p.headerBg ? 2.5 : 1,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                    // En-tête et zébrage
                    FilterChip(
                      label: const Text('En-tête'),
                      selected: _headerRow,
                      visualDensity: VisualDensity.compact,
                      onSelected: (v) => setState(() => _headerRow = v),
                    ),
                    FilterChip(
                      label: const Text('Zébrage'),
                      selected: _zebra,
                      visualDensity: VisualDensity.compact,
                      onSelected: (v) => setState(() => _zebra = v),
                    ),
                    // Police + taille + B/I/U
                    DropdownButton<String>(
                      value: _fontFamily,
                      isDense: true,
                      underline: const SizedBox.shrink(),
                      items: [
                        for (final f in fontOptions)
                          DropdownMenuItem(value: f, child: Text(f, style: const TextStyle(fontSize: 13))),
                      ],
                      onChanged: (v) {
                        if (v != null) setState(() => _fontFamily = v);
                      },
                    ),
                    DropdownButton<double>(
                      value: _fontSize,
                      isDense: true,
                      underline: const SizedBox.shrink(),
                      items: [
                        for (final s in _tableFontSizes)
                          DropdownMenuItem(value: s, child: Text('${s.toInt()} pt')),
                      ],
                      onChanged: (v) {
                        if (v != null) setState(() => _fontSize = v);
                      },
                    ),
                    DropdownButton<double>(
                      value: _borderWidth,
                      isDense: true,
                      underline: const SizedBox.shrink(),
                      items: const [
                        DropdownMenuItem(value: 0.5, child: Text('Bord 0,5 pt', style: TextStyle(fontSize: 12.5))),
                        DropdownMenuItem(value: 0.75, child: Text('Bord 0,75 pt', style: TextStyle(fontSize: 12.5))),
                        DropdownMenuItem(value: 1.0, child: Text('Bord 1,0 pt', style: TextStyle(fontSize: 12.5))),
                        DropdownMenuItem(value: 1.5, child: Text('Bord 1,5 pt', style: TextStyle(fontSize: 12.5))),
                      ],
                      onChanged: (v) {
                        if (v != null) setState(() => _borderWidth = v);
                      },
                    ),
                    PopupMenuButton<int>(
                      tooltip: 'Couleur du texte des cellules',
                      onSelected: (c) => setState(() => _textColor = c),
                      itemBuilder: (_) => [
                        for (final c in const [0x111827, 0x334155, 0x1E3A8A, 0x0F766E, 0x991B1B, 0x6B21A8])
                          PopupMenuItem<int>(
                            value: c,
                            child: Row(
                              children: [
                                Container(
                                  width: 16,
                                  height: 16,
                                  decoration: BoxDecoration(
                                    color: Color(0xFF000000 | c),
                                    shape: BoxShape.circle,
                                    border: Border.all(color: palette.border),
                                  ),
                                ),
                                const SizedBox(width: 8),
                                Text('#${c.toRadixString(16).toUpperCase().padLeft(6, '0')}'),
                              ],
                            ),
                          ),
                      ],
                      child: Container(
                        width: 26,
                        height: 26,
                        padding: const EdgeInsets.all(4),
                        decoration: BoxDecoration(
                          color: palette.surface,
                          borderRadius: BorderRadius.circular(6),
                          border: Border.all(color: palette.border),
                        ),
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            color: Color(0xFF000000 | _textColor),
                            borderRadius: BorderRadius.circular(3),
                          ),
                        ),
                      ),
                    ),
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        _MiniToggle(
                          tooltip: 'Gras',
                          active: _bold,
                          onTap: () => setState(() => _bold = !_bold),
                          child: const Text('B', style: TextStyle(fontWeight: FontWeight.w800)),
                        ),
                        _MiniToggle(
                          tooltip: 'Italique',
                          active: _italic,
                          onTap: () => setState(() => _italic = !_italic),
                          child: const Text('I', style: TextStyle(fontStyle: FontStyle.italic, fontWeight: FontWeight.w600)),
                        ),
                        _MiniToggle(
                          tooltip: 'Souligné',
                          active: _underline,
                          onTap: () => setState(() => _underline = !_underline),
                          child: const Text(
                            'U',
                            style: TextStyle(decoration: TextDecoration.underline, fontWeight: FontWeight.w600),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 14),
              // Grille interactive éditable
              Expanded(
                child: Container(
                  decoration: BoxDecoration(
                    color: Colors.white,
                    borderRadius: BorderRadius.circular(8),
                    border: Border.all(color: palette.border),
                  ),
                  child: SingleChildScrollView(
                    padding: const EdgeInsets.all(14),
                    child: SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(minWidth: 740),
                        child: Table(
                          border: TableBorder.all(color: Color(0xFF000000 | _borderColor), width: _borderWidth.clamp(0.5, 2.0)),
                          defaultVerticalAlignment: TableCellVerticalAlignment.middle,
                          children: [
                            for (var r = 0; r < _rows; r++)
                              TableRow(
                                decoration: BoxDecoration(
                                  color: _headerRow && r == 0
                                      ? Color(0xFF000000 | _headerBg)
                                      : (_zebra && r.isEven ? Color(0xFF000000 | _zebraBg) : Colors.white),
                                ),
                                children: [
                                  for (var c = 0; c < _cols; c++)
                                    Padding(
                                      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                                      child: TextField(
                                        controller: _grid[r][c],
                                        maxLines: null,
                                        style: TextStyle(
                                          fontFamily: _fontFamily,
                                          fontSize: (_fontSize + 1.5).clamp(11.0, 17.0),
                                          fontWeight: (_headerRow && r == 0) || _bold ? FontWeight.w700 : FontWeight.w400,
                                          fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                          decoration: _underline ? TextDecoration.underline : TextDecoration.none,
                                          color: _headerRow && r == 0
                                              ? Color(0xFF000000 | _headerText)
                                              : Color(0xFF000000 | _textColor),
                                        ),
                                        decoration: InputDecoration.collapsed(
                                          hintText: r == 0 && _headerRow ? 'En-tête' : 'Cellule…',
                                          hintStyle: TextStyle(
                                            color: (_headerRow && r == 0
                                                    ? Color(0xFF000000 | _headerText)
                                                    : const Color(0xFF94A3B8))
                                                .withValues(alpha: 0.55),
                                          ),
                                        ),
                                      ),
                                    ),
                                ],
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 14),
              Row(
                children: [
                  Text(
                    'Largeur : ${_widthPt.round()} pt',
                    style: TextStyle(fontSize: 12.5, color: palette.muted),
                  ),
                  SizedBox(
                    width: 150,
                    child: Slider(
                      value: _widthPt,
                      min: 160,
                      max: math.max(200, widget.maxPageWidthPt),
                      onChanged: (v) => setState(() => _widthPt = v),
                    ),
                  ),
                  const Spacer(),
                  TextButton(
                    onPressed: () => Navigator.pop(context),
                    child: const Text('Annuler'),
                  ),
                  if (!widget.isEditingExisting) ...[
                    const SizedBox(width: 8),
                    OutlinedButton.icon(
                      onPressed: () => Navigator.pop(
                        context,
                        TableBuilderResult(draft: _buildDraft(), placeInteractive: true),
                      ),
                      icon: const Icon(LucideIcons.mousePointerClick, size: 17),
                      label: const Text('Placer à la souris'),
                    ),
                  ],
                  const SizedBox(width: 8),
                  FilledButton.icon(
                    onPressed: () => Navigator.pop(
                      context,
                      TableBuilderResult(draft: _buildDraft(), placeInteractive: false),
                    ),
                    icon: const Icon(LucideIcons.check, size: 17),
                    label: Text(widget.isEditingExisting ? 'Appliquer les modifications' : 'Insérer sur la page'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _StepperChip extends StatelessWidget {
  const _StepperChip({
    required this.label,
    required this.value,
    required this.onMinus,
    required this.onPlus,
  });
  final String label;
  final int value;
  final VoidCallback onMinus;
  final VoidCallback onPlus;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: palette.border),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text('$label : ', style: TextStyle(fontSize: 12.5, color: palette.muted)),
          IconButton(
            onPressed: onMinus,
            icon: const Icon(LucideIcons.minus, size: 14),
            visualDensity: VisualDensity.compact,
            padding: EdgeInsets.zero,
            constraints: const BoxConstraints(minWidth: 26, minHeight: 26),
          ),
          Text('$value', style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 13.5)),
          IconButton(
            onPressed: onPlus,
            icon: const Icon(LucideIcons.plus, size: 14),
            visualDensity: VisualDensity.compact,
            padding: EdgeInsets.zero,
            constraints: const BoxConstraints(minWidth: 26, minHeight: 26),
          ),
        ],
      ),
    );
  }
}

class _MiniToggle extends StatelessWidget {
  const _MiniToggle({required this.tooltip, required this.active, required this.onTap, required this.child});
  final String tooltip;
  final bool active;
  final VoidCallback onTap;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: InkWell(
        borderRadius: BorderRadius.circular(6),
        onTap: onTap,
        child: Container(
          width: 28,
          height: 28,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: active ? DawalColors.brand.withValues(alpha: 0.18) : Colors.transparent,
            borderRadius: BorderRadius.circular(6),
            border: active ? Border.all(color: DawalColors.brand) : null,
          ),
          child: DefaultTextStyle.merge(
            style: TextStyle(color: active ? DawalColors.brand : null, fontSize: 13.5),
            child: child,
          ),
        ),
      ),
    );
  }
}

// ===========================================================================
// Atelier de signature (Dessiner / Saisir / Importer une image)
// ===========================================================================

/// Ouvre l'atelier « Signer » (dessiner à la souris, saisir son nom ou importer une image).
Future<SavedSignature?> showSignatureStudioDialog(
  BuildContext context, {
  required List<SavedSignature> savedSignatures,
  required ValueChanged<String> onDeleteSaved,
}) {
  return showDialog<SavedSignature>(
    context: context,
    builder: (_) => _SignatureStudioDialog(
      savedSignatures: savedSignatures,
      onDeleteSaved: onDeleteSaved,
    ),
  );
}

class _SignatureStudioDialog extends StatefulWidget {
  const _SignatureStudioDialog({
    required this.savedSignatures,
    required this.onDeleteSaved,
  });

  final List<SavedSignature> savedSignatures;
  final ValueChanged<String> onDeleteSaved;

  @override
  State<_SignatureStudioDialog> createState() => _SignatureStudioDialogState();
}

class _SignatureStudioDialogState extends State<_SignatureStudioDialog> {
  SignatureKind _mode = SignatureKind.drawn;
  int _color = 0x1D4ED8; // Bleu stylo classique
  double _strokeWidth = 2.6;

  // Mode Dessiner
  final List<List<Offset>> _strokes = [];
  List<Offset>? _currentStroke;
  Size _padSize = const Size(560, 180);

  // Mode Saisir
  final _nameCtrl = TextEditingController();
  String _typedFont = 'Times New Roman';

  // Mode Image
  String? _imagePath;
  double _imageAspect = 2.5;

  late List<SavedSignature> _saved;

  static const _sigColors = [0x111827, 0x1D4ED8, 0xDC2626, 0x0F766E, 0x7C3AED];

  @override
  void initState() {
    super.initState();
    _saved = List.of(widget.savedSignatures);
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    super.dispose();
  }

  bool get _canSave => switch (_mode) {
        SignatureKind.drawn => _strokes.any((s) => s.isNotEmpty),
        SignatureKind.typed => _nameCtrl.text.trim().isNotEmpty,
        SignatureKind.image => _imagePath != null && _imagePath!.isNotEmpty,
      };

  Future<void> _pickImage() async {
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp']),
      ],
    );
    if (file == null || !mounted) return;
    var ratio = 2.5;
    try {
      final bytes = await File(file.path).readAsBytes();
      final codec = await ui.instantiateImageCodec(bytes);
      final frame = await codec.getNextFrame();
      if (frame.image.height > 0) {
        ratio = (frame.image.width / frame.image.height).clamp(0.25, 8.0);
      }
      frame.image.dispose();
      codec.dispose();
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _imagePath = file.path;
      _imageAspect = ratio;
    });
  }

  SavedSignature _buildSignature() {
    final id = 'sig_${DateTime.now().microsecondsSinceEpoch}';
    switch (_mode) {
      case SignatureKind.drawn:
        var minX = double.infinity;
        var maxX = double.negativeInfinity;
        var minY = double.infinity;
        var maxY = double.negativeInfinity;
        for (final s in _strokes) {
          for (final p in s) {
            if (p.dx < minX) minX = p.dx;
            if (p.dx > maxX) maxX = p.dx;
            if (p.dy < minY) minY = p.dy;
            if (p.dy > maxY) maxY = p.dy;
          }
        }
        final w = math.max(12.0, maxX - minX);
        final h = math.max(12.0, maxY - minY);
        final norm = [
          for (final s in _strokes)
            if (s.isNotEmpty) [for (final p in s) Offset((p.dx - minX) / w, (p.dy - minY) / h)],
        ];
        return SavedSignature(
          id: id,
          label: 'Signature manuscrite',
          kind: SignatureKind.drawn,
          color: _color,
          strokes: norm,
          strokeWidth: _strokeWidth,
          aspectRatio: (w / h).clamp(0.8, 5.0),
        );
      case SignatureKind.typed:
        final txt = _nameCtrl.text.trim();
        return SavedSignature(
          id: id,
          label: txt,
          kind: SignatureKind.typed,
          color: _color,
          typedText: txt,
          fontFamily: _typedFont,
          aspectRatio: (txt.length * 0.55).clamp(1.8, 6.0),
        );
      case SignatureKind.image:
        final path = _imagePath!;
        final name = path.split(RegExp(r'[\\/]')).last;
        return SavedSignature(
          id: id,
          label: name,
          kind: SignatureKind.image,
          color: _color,
          imagePath: path,
          aspectRatio: _imageAspect,
        );
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 680, maxHeight: 600),
        child: Padding(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Icon(LucideIcons.signature, color: DawalColors.brand, size: 22),
                  const SizedBox(width: 10),
                  const Expanded(
                    child: Text(
                      'Créer ou choisir une signature',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 19, fontWeight: FontWeight.w700),
                    ),
                  ),
                  const SizedBox(width: 8),
                  IconButton(onPressed: () => Navigator.pop(context), icon: const Icon(LucideIcons.x)),
                ],
              ),
              const SizedBox(height: 12),
              SegmentedButton<SignatureKind>(
                segments: const [
                  ButtonSegment(value: SignatureKind.drawn, icon: Icon(LucideIcons.penTool), label: Text('Dessiner')),
                  ButtonSegment(value: SignatureKind.typed, icon: Icon(LucideIcons.type), label: Text('Saisir')),
                  ButtonSegment(value: SignatureKind.image, icon: Icon(LucideIcons.image), label: Text('Image')),
                ],
                selected: {_mode},
                onSelectionChanged: (s) => setState(() => _mode = s.first),
              ),
              const SizedBox(height: 14),
              if (_mode != SignatureKind.image)
                Row(
                  children: [
                    Text('Encre : ', style: TextStyle(fontSize: 13, color: palette.muted)),
                    for (final c in _sigColors)
                      Padding(
                        padding: const EdgeInsets.only(right: 8),
                        child: InkWell(
                          borderRadius: BorderRadius.circular(14),
                          onTap: () => setState(() => _color = c),
                          child: Container(
                            width: 24,
                            height: 24,
                            decoration: BoxDecoration(
                              color: Color(0xFF000000 | c),
                              shape: BoxShape.circle,
                              border: Border.all(
                                color: _color == c ? DawalColors.brand : palette.border,
                                width: _color == c ? 2.5 : 1,
                              ),
                            ),
                          ),
                        ),
                      ),
                    if (_mode == SignatureKind.drawn) ...[
                      const Spacer(),
                      Text('Trait : ', style: TextStyle(fontSize: 13, color: palette.muted)),
                      SizedBox(
                        width: 100,
                        child: Slider(
                          value: _strokeWidth,
                          min: 1.2,
                          max: 6.0,
                          onChanged: (v) => setState(() => _strokeWidth = v),
                        ),
                      ),
                      TextButton.icon(
                        onPressed: _strokes.isEmpty ? null : () => setState(() => _strokes.clear()),
                        icon: const Icon(LucideIcons.eraser, size: 16),
                        label: const Text('Effacer'),
                      ),
                    ],
                  ],
                ),
              const SizedBox(height: 10),
              // Zone principale de création
              Expanded(
                child: switch (_mode) {
                  SignatureKind.drawn => _buildDrawPad(palette),
                  SignatureKind.typed => _buildTypedPad(palette),
                  SignatureKind.image => _buildImagePad(palette),
                },
              ),
              if (_saved.isNotEmpty) ...[
                const SizedBox(height: 12),
                Text('Signatures enregistrées (clic pour utiliser)', style: TextStyle(fontSize: 12.5, color: palette.muted)),
                const SizedBox(height: 6),
                SizedBox(
                  height: 64,
                  child: ListView.separated(
                    scrollDirection: Axis.horizontal,
                    itemCount: _saved.length,
                    separatorBuilder: (_, _) => const SizedBox(width: 8),
                    itemBuilder: (context, i) {
                      final sig = _saved[i];
                      return InkWell(
                        borderRadius: BorderRadius.circular(8),
                        onTap: () => Navigator.pop(context, sig),
                        child: Container(
                          width: 150,
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                          decoration: BoxDecoration(
                            color: Colors.white,
                            borderRadius: BorderRadius.circular(8),
                            border: Border.all(color: palette.border),
                          ),
                          child: Row(
                            children: [
                              Expanded(child: SignaturePreview(signature: sig)),
                              IconButton(
                                tooltip: 'Supprimer',
                                visualDensity: VisualDensity.compact,
                                padding: EdgeInsets.zero,
                                constraints: const BoxConstraints(minWidth: 24, minHeight: 24),
                                icon: const Icon(LucideIcons.trash2, size: 14, color: Colors.black54),
                                onPressed: () {
                                  widget.onDeleteSaved(sig.id);
                                  setState(() => _saved.removeAt(i));
                                },
                              ),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
              const SizedBox(height: 14),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
                  const SizedBox(width: 8),
                  FilledButton.icon(
                    onPressed: _canSave ? () => Navigator.pop(context, _buildSignature()) : null,
                    icon: const Icon(LucideIcons.check, size: 17),
                    label: const Text('Utiliser cette signature'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildDrawPad(DawalPalette palette) {
    return LayoutBuilder(
      builder: (context, constraints) {
        _padSize = constraints.biggest;
        return Container(
          decoration: BoxDecoration(
            color: Colors.white,
            borderRadius: BorderRadius.circular(10),
            border: Border.all(color: palette.border, width: 1.5),
          ),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(9),
            child: Stack(
              children: [
                // Ligne de base discrète pour guider la signature
                Positioned(
                  left: 28,
                  right: 28,
                  bottom: 42,
                  child: Container(height: 1, color: const Color(0xFFE2E8F0)),
                ),
                if (_strokes.isEmpty)
                  const Center(
                    child: Text(
                      'Dessinez votre signature ici à la souris ou au stylet',
                      style: TextStyle(color: Color(0xFF94A3B8), fontSize: 14),
                    ),
                  ),
                Positioned.fill(
                  child: GestureDetector(
                    onPanStart: (d) {
                      final p = _clampToPad(d.localPosition);
                      setState(() {
                        _currentStroke = [p];
                        _strokes.add(_currentStroke!);
                      });
                    },
                    onPanUpdate: (d) {
                      final cur = _currentStroke;
                      if (cur == null) return;
                      final p = _clampToPad(d.localPosition);
                      if (cur.isEmpty || (cur.last - p).distance >= 1.5) {
                        setState(() => cur.add(p));
                      }
                    },
                    onPanEnd: (_) => _currentStroke = null,
                    child: CustomPaint(
                      painter: _RawStrokesPainter(
                        strokes: _strokes,
                        color: Color(0xFF000000 | _color),
                        strokeWidth: _strokeWidth,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Offset _clampToPad(Offset p) => Offset(
        p.dx.clamp(4.0, math.max(4.0, _padSize.width - 4.0)),
        p.dy.clamp(4.0, math.max(4.0, _padSize.height - 4.0)),
      );

  Widget _buildTypedPad(DawalPalette palette) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: TextField(
                controller: _nameCtrl,
                autofocus: true,
                decoration: const InputDecoration(
                  labelText: 'Votre nom ou vos initiales',
                  hintText: 'Ex. M. Diop',
                  border: OutlineInputBorder(),
                ),
                onChanged: (_) => setState(() {}),
              ),
            ),
            const SizedBox(width: 12),
            DropdownButton<String>(
              value: _typedFont,
              items: const [
                DropdownMenuItem(value: 'Times New Roman', child: Text('Élégante (Serif)')),
                DropdownMenuItem(value: 'Palatino', child: Text('Calligraphie (Palatino)')),
                DropdownMenuItem(value: 'Arial', child: Text('Moderne (Sans)')),
                DropdownMenuItem(value: 'Courier New', child: Text('Machine à écrire')),
              ],
              onChanged: (v) {
                if (v != null) setState(() => _typedFont = v);
              },
            ),
          ],
        ),
        const SizedBox(height: 14),
        Expanded(
          child: Container(
            alignment: Alignment.center,
            padding: const EdgeInsets.all(20),
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(10),
              border: Border.all(color: palette.border),
            ),
            child: Text(
              _nameCtrl.text.trim().isEmpty ? 'Aperçu de votre signature' : _nameCtrl.text.trim(),
              style: TextStyle(
                fontFamily: _typedFont,
                fontSize: 36,
                fontStyle: FontStyle.italic,
                fontWeight: FontWeight.w600,
                color: _nameCtrl.text.trim().isEmpty ? const Color(0xFF94A3B8) : Color(0xFF000000 | _color),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildImagePad(DawalPalette palette) {
    return Container(
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      child: _imagePath == null
          ? Center(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(LucideIcons.imagePlus, size: 48, color: Color(0xFF94A3B8)),
                  const SizedBox(height: 10),
                  const Text(
                    'Importez une image de votre signature (PNG transparent conseillé)',
                    style: TextStyle(color: Color(0xFF475569)),
                  ),
                  const SizedBox(height: 14),
                  FilledButton.icon(
                    onPressed: _pickImage,
                    icon: const Icon(LucideIcons.folderOpen, size: 17),
                    label: const Text('Choisir une image…'),
                  ),
                ],
              ),
            )
          : Stack(
              children: [
                Center(
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: Image.file(File(_imagePath!), fit: BoxFit.contain),
                  ),
                ),
                Positioned(
                  right: 10,
                  top: 10,
                  child: OutlinedButton.icon(
                    onPressed: _pickImage,
                    icon: const Icon(LucideIcons.refreshCw, size: 15),
                    label: const Text('Changer'),
                  ),
                ),
              ],
            ),
    );
  }
}

class _RawStrokesPainter extends CustomPainter {
  const _RawStrokesPainter({
    required this.strokes,
    required this.color,
    required this.strokeWidth,
  });

  final List<List<Offset>> strokes;
  final Color color;
  final double strokeWidth;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = color
      ..strokeWidth = strokeWidth
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..style = PaintingStyle.stroke;
    for (final s in strokes) {
      if (s.isEmpty) continue;
      if (s.length == 1) {
        canvas.drawCircle(s.first, strokeWidth / 2, paint..style = PaintingStyle.fill);
        paint.style = PaintingStyle.stroke;
        continue;
      }
      final path = Path()..moveTo(s.first.dx, s.first.dy);
      for (var i = 1; i < s.length; i++) {
        path.lineTo(s[i].dx, s[i].dy);
      }
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(covariant _RawStrokesPainter old) => true;
}

/// Petit aperçu visuel d'une [SavedSignature] (utilisé dans le panneau latéral et la liste).
class SignaturePreview extends StatelessWidget {
  const SignaturePreview({super.key, required this.signature});
  final SavedSignature signature;

  @override
  Widget build(BuildContext context) {
    switch (signature.kind) {
      case SignatureKind.drawn:
        return CustomPaint(
          painter: _NormalizedSignaturePainter(signature),
          child: const SizedBox.expand(),
        );
      case SignatureKind.typed:
        return FittedBox(
          fit: BoxFit.scaleDown,
          child: Text(
            signature.typedText,
            style: TextStyle(
              fontFamily: signature.fontFamily,
              fontSize: 22,
              fontStyle: FontStyle.italic,
              fontWeight: FontWeight.w600,
              color: Color(0xFF000000 | signature.color),
            ),
          ),
        );
      case SignatureKind.image:
        final file = File(signature.imagePath);
        if (!file.existsSync()) {
          return const Center(child: Icon(LucideIcons.imageOff, size: 18, color: Colors.black38));
        }
        return Image.file(file, fit: BoxFit.contain);
    }
  }
}

class _NormalizedSignaturePainter extends CustomPainter {
  const _NormalizedSignaturePainter(this.sig);
  final SavedSignature sig;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = Color(0xFF000000 | sig.color)
      ..strokeWidth = (sig.strokeWidth * 0.75).clamp(1.2, 3.5)
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..style = PaintingStyle.stroke;
    const pad = 4.0;
    final w = math.max(1.0, size.width - pad * 2);
    final h = math.max(1.0, size.height - pad * 2);
    for (final s in sig.strokes) {
      if (s.isEmpty) continue;
      if (s.length == 1) {
        final pt = Offset(pad + s.first.dx * w, pad + s.first.dy * h);
        canvas.drawCircle(pt, paint.strokeWidth / 2, paint..style = PaintingStyle.fill);
        paint.style = PaintingStyle.stroke;
        continue;
      }
      final path = Path()..moveTo(pad + s.first.dx * w, pad + s.first.dy * h);
      for (var i = 1; i < s.length; i++) {
        path.lineTo(pad + s[i].dx * w, pad + s[i].dy * h);
      }
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(covariant _NormalizedSignaturePainter old) => old.sig != sig;
}

// ===========================================================================
// En-têtes et pieds de page normalisés (normes PDF)
// ===========================================================================

/// Action renvoyée par le dialogue d'en-têtes et pieds de page.
sealed class HeaderFooterDialogResult {
  const HeaderFooterDialogResult();
}

class ApplyHeaderFooter extends HeaderFooterDialogResult {
  const ApplyHeaderFooter(this.spec);
  final HeaderFooterSpecDto spec;
}

class RemoveHeaderFooter extends HeaderFooterDialogResult {
  const RemoveHeaderFooter();
}

/// Ouvre l'éditeur d'en-têtes et pieds de page (avec aperçu visuel et variables dynamiques).
Future<HeaderFooterDialogResult?> showHeaderFooterDialog(
  BuildContext context, {
  required List<String> fonts,
  required PageMarginSettings margins,
  required int pageCount,
  HeaderFooterSpecDto? initial,
}) {
  return showDialog<HeaderFooterDialogResult>(
    context: context,
    builder: (_) => _HeaderFooterDialog(
      fonts: fonts,
      margins: margins,
      pageCount: pageCount,
      initial: initial,
    ),
  );
}

class _HeaderFooterDialog extends StatefulWidget {
  const _HeaderFooterDialog({
    required this.fonts,
    required this.margins,
    required this.pageCount,
    required this.initial,
  });

  final List<String> fonts;
  final PageMarginSettings margins;
  final int pageCount;
  final HeaderFooterSpecDto? initial;

  @override
  State<_HeaderFooterDialog> createState() => _HeaderFooterDialogState();
}

class _HeaderFooterDialogState extends State<_HeaderFooterDialog> {
  late final TextEditingController _hLeft;
  late final TextEditingController _hCenter;
  late final TextEditingController _hRight;
  late final TextEditingController _fLeft;
  late final TextEditingController _fCenter;
  late final TextEditingController _fRight;
  late TextEditingController _activeCtrl;

  late String _fontFamily;
  late double _fontSize;
  late int _color;
  late bool _bold;
  late bool _italic;
  late bool _headerRule;
  late bool _footerRule;
  late bool _skipFirstPage;
  late int _startPageNumber;
  late String _dateText;

  @override
  void initState() {
    super.initState();
    final now = DateTime.now();
    final today = '${now.day.toString().padLeft(2, '0')}/${now.month.toString().padLeft(2, '0')}/${now.year}';
    final init = widget.initial;

    _hLeft = TextEditingController(text: init?.headerLeft ?? '');
    _hCenter = TextEditingController(text: init?.headerCenter ?? '');
    _hRight = TextEditingController(text: init?.headerRight ?? '');
    _fLeft = TextEditingController(text: init?.footerLeft ?? '');
    _fCenter = TextEditingController(text: init?.footerCenter ?? (init == null ? 'Page {page} / {total}' : ''));
    _fRight = TextEditingController(text: init?.footerRight ?? '');
    _activeCtrl = _fCenter;

    for (final c in [_hLeft, _hCenter, _hRight, _fLeft, _fCenter, _fRight]) {
      c.addListener(_onTextChanged);
    }

    _fontFamily = init?.fontFamily ?? (widget.fonts.isNotEmpty ? widget.fonts.first : 'Arial');
    _fontSize = (init?.fontSize ?? 9.5).clamp(6.0, 24.0);
    _color = init?.color ?? 0x475569;
    _bold = init?.bold ?? false;
    _italic = init?.italic ?? false;
    _headerRule = init?.headerRule ?? false;
    _footerRule = init?.footerRule ?? true;
    _skipFirstPage = init?.skipFirstPage ?? false;
    _startPageNumber = math.max(1, init?.startPageNumber ?? 1);
    _dateText = (init?.dateText.isNotEmpty ?? false) ? init!.dateText : today;
  }

  void _onTextChanged() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    for (final c in [_hLeft, _hCenter, _hRight, _fLeft, _fCenter, _fRight]) {
      c.removeListener(_onTextChanged);
      c.dispose();
    }
    super.dispose();
  }

  void _insertToken(String token) {
    final c = _activeCtrl;
    final sel = c.selection;
    final start = sel.isValid ? sel.start : c.text.length;
    final end = sel.isValid ? sel.end : c.text.length;
    final next = c.text.replaceRange(start, end, token);
    c.value = TextEditingValue(
      text: next,
      selection: TextSelection.collapsed(offset: start + token.length),
    );
  }

  String _preview(String raw) => raw
      .replaceAll('{page}', '$_startPageNumber')
      .replaceAll('{total}', '${widget.pageCount}')
      .replaceAll('{date}', _dateText);

  HeaderFooterSpecDto _buildSpec() => HeaderFooterSpecDto(
        headerLeft: _hLeft.text,
        headerCenter: _hCenter.text,
        headerRight: _hRight.text,
        footerLeft: _fLeft.text,
        footerCenter: _fCenter.text,
        footerRight: _fRight.text,
        fontFamily: _fontFamily,
        fontSize: _fontSize,
        color: _color,
        bold: _bold,
        italic: _italic,
        marginTopPt: widget.margins.topPt,
        marginBottomPt: widget.margins.bottomPt,
        marginXPt: math.max(widget.margins.leftPt, widget.margins.rightPt),
        headerRule: _headerRule,
        footerRule: _footerRule,
        skipFirstPage: _skipFirstPage,
        startPageNumber: _startPageNumber,
        dateText: _dateText,
      );

  bool get _hasAnyContent =>
      _hLeft.text.trim().isNotEmpty ||
      _hCenter.text.trim().isNotEmpty ||
      _hRight.text.trim().isNotEmpty ||
      _fLeft.text.trim().isNotEmpty ||
      _fCenter.text.trim().isNotEmpty ||
      _fRight.text.trim().isNotEmpty ||
      _headerRule ||
      _footerRule;

  Widget _slotField(String hint, TextEditingController ctrl) {
    return Expanded(
      child: Focus(
        onFocusChange: (focused) {
          if (focused) _activeCtrl = ctrl;
        },
        child: TextField(
          controller: ctrl,
          onTap: () => _activeCtrl = ctrl,
          style: const TextStyle(fontSize: 12.5),
          decoration: InputDecoration(
            isDense: true,
            hintText: hint,
            contentPadding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            border: OutlineInputBorder(borderRadius: BorderRadius.circular(7)),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final fontOptions = widget.fonts.contains(_fontFamily) ? widget.fonts : [_fontFamily, ...widget.fonts];
    const sizeChoices = [8.0, 9.0, 9.5, 10.0, 11.0, 12.0, 14.0];
    final activeSize = sizeChoices.reduce((a, b) => (a - _fontSize).abs() < (b - _fontSize).abs() ? a : b);

    return Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 740, maxHeight: 670),
        child: Padding(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Icon(LucideIcons.panelTop, color: DawalColors.brand, size: 22),
                  const SizedBox(width: 10),
                  const Expanded(
                    child: Text(
                      'En-tête et pied de page',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 18.5, fontWeight: FontWeight.w700),
                    ),
                  ),
                  IconButton(onPressed: () => Navigator.pop(context), icon: const Icon(LucideIcons.x)),
                ],
              ),
              const SizedBox(height: 12),
              Expanded(
                child: SingleChildScrollView(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      // Variables rapides à insérer dans le champ actif
                      Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text('Insérer dans le champ actif :', style: TextStyle(fontSize: 12, color: palette.muted)),
                          ActionChip(
                            visualDensity: VisualDensity.compact,
                            label: const Text('{page}  Numéro de page', style: TextStyle(fontSize: 12)),
                            onPressed: () => _insertToken('{page}'),
                          ),
                          ActionChip(
                            visualDensity: VisualDensity.compact,
                            label: const Text('{total}  Total pages', style: TextStyle(fontSize: 12)),
                            onPressed: () => _insertToken('{total}'),
                          ),
                          ActionChip(
                            visualDensity: VisualDensity.compact,
                            label: Text('{date}  ($_dateText)', style: const TextStyle(fontSize: 12)),
                            onPressed: () => _insertToken('{date}'),
                          ),
                        ],
                      ),
                      const SizedBox(height: 14),
                      Text('En-tête (haut de page)', style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w700, color: palette.muted)),
                      const SizedBox(height: 6),
                      Row(
                        children: [
                          _slotField('Gauche (ex. Titre…)', _hLeft),
                          const SizedBox(width: 8),
                          _slotField('Centre', _hCenter),
                          const SizedBox(width: 8),
                          _slotField('Droite (ex. {date})', _hRight),
                        ],
                      ),
                      const SizedBox(height: 14),
                      Text('Pied de page (bas de page)', style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w700, color: palette.muted)),
                      const SizedBox(height: 6),
                      Row(
                        children: [
                          _slotField('Gauche (ex. Confidentiel)', _fLeft),
                          const SizedBox(width: 8),
                          _slotField('Centre (ex. Page {page} / {total})', _fCenter),
                          const SizedBox(width: 8),
                          _slotField('Droite', _fRight),
                        ],
                      ),
                      const SizedBox(height: 14),
                      // Style typographique et options normalisées
                      Container(
                        padding: const EdgeInsets.all(12),
                        decoration: BoxDecoration(
                          color: palette.surfaceHigh,
                          borderRadius: BorderRadius.circular(10),
                          border: Border.all(color: palette.border),
                        ),
                        child: Wrap(
                          spacing: 14,
                          runSpacing: 10,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [
                            DropdownButton<String>(
                              value: _fontFamily,
                              isDense: true,
                              underline: const SizedBox.shrink(),
                              items: [
                                for (final f in fontOptions)
                                  DropdownMenuItem(value: f, child: Text(f, style: const TextStyle(fontSize: 13))),
                              ],
                              onChanged: (v) {
                                if (v != null) setState(() => _fontFamily = v);
                              },
                            ),
                            DropdownButton<double>(
                              value: activeSize,
                              isDense: true,
                              underline: const SizedBox.shrink(),
                              items: [
                                for (final s in sizeChoices)
                                  DropdownMenuItem(
                                    value: s,
                                    child: Text(
                                      s % 1 == 0 ? '${s.toInt()} pt' : '${s.toStringAsFixed(1).replaceAll('.', ',')} pt',
                                      style: const TextStyle(fontSize: 13),
                                    ),
                                  ),
                              ],
                              onChanged: (v) {
                                if (v != null) setState(() => _fontSize = v);
                              },
                            ),
                            Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                _MiniToggle(
                                  tooltip: 'Gras',
                                  active: _bold,
                                  onTap: () => setState(() => _bold = !_bold),
                                  child: const Text('B', style: TextStyle(fontWeight: FontWeight.w800)),
                                ),
                                const SizedBox(width: 4),
                                _MiniToggle(
                                  tooltip: 'Italique',
                                  active: _italic,
                                  onTap: () => setState(() => _italic = !_italic),
                                  child: const Text('I', style: TextStyle(fontStyle: FontStyle.italic, fontWeight: FontWeight.w600)),
                                ),
                              ],
                            ),
                            Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                for (final c in const [0x111827, 0x475569, 0x1E3A8A, 0x0F766E, 0x991B1B])
                                  Padding(
                                    padding: const EdgeInsets.only(right: 5),
                                    child: InkWell(
                                      borderRadius: BorderRadius.circular(11),
                                      onTap: () => setState(() => _color = c),
                                      child: Container(
                                        width: 20,
                                        height: 20,
                                        decoration: BoxDecoration(
                                          color: Color(0xFF000000 | c),
                                          shape: BoxShape.circle,
                                          border: Border.all(
                                            color: c == _color ? DawalColors.brand : palette.border,
                                            width: c == _color ? 2.5 : 1,
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                              ],
                            ),
                            FilterChip(
                              label: const Text('Filet en-tête'),
                              selected: _headerRule,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => setState(() => _headerRule = v),
                            ),
                            FilterChip(
                              label: const Text('Filet pied de page'),
                              selected: _footerRule,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => setState(() => _footerRule = v),
                            ),
                            FilterChip(
                              label: const Text('Masquer sur page 1'),
                              selected: _skipFirstPage,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => setState(() => _skipFirstPage = v),
                            ),
                            _StepperChip(
                              label: 'Début',
                              value: _startPageNumber,
                              onMinus: () => setState(() => _startPageNumber = math.max(1, _startPageNumber - 1)),
                              onPlus: () => setState(() => _startPageNumber = math.min(999, _startPageNumber + 1)),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 14),
                      // Aperçu miniature en direct d'une page A4
                      Container(
                        height: 148,
                        padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
                        decoration: BoxDecoration(
                          color: Colors.white,
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(color: palette.border),
                        ),
                        child: Column(
                          children: [
                            Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    _preview(_hLeft.text),
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Text(
                                    _preview(_hCenter.text),
                                    textAlign: TextAlign.center,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Text(
                                    _preview(_hRight.text),
                                    textAlign: TextAlign.right,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            if (_headerRule)
                              Padding(
                                padding: const EdgeInsets.only(top: 4),
                                child: Divider(height: 1, color: Color(0xFF000000 | _color).withValues(alpha: 0.45)),
                              ),
                            Expanded(
                              child: Center(
                                child: Text(
                                  'Zone utile du document · Marges ${widget.margins.label}',
                                  style: const TextStyle(fontSize: 11.5, color: Color(0xFF94A3B8)),
                                ),
                              ),
                            ),
                            if (_footerRule)
                              Padding(
                                padding: const EdgeInsets.only(bottom: 4),
                                child: Divider(height: 1, color: Color(0xFF000000 | _color).withValues(alpha: 0.45)),
                              ),
                            Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    _preview(_fLeft.text),
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Text(
                                    _preview(_fCenter.text),
                                    textAlign: TextAlign.center,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Text(
                                    _preview(_fRight.text),
                                    textAlign: TextAlign.right,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: _fontFamily,
                                      fontSize: (_fontSize + 1).clamp(9.0, 14.0),
                                      fontWeight: _bold ? FontWeight.w700 : FontWeight.w400,
                                      fontStyle: _italic ? FontStyle.italic : FontStyle.normal,
                                      color: Color(0xFF000000 | _color),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 14),
              Row(
                children: [
                  if (widget.initial != null)
                    TextButton.icon(
                      onPressed: () => Navigator.pop(context, const RemoveHeaderFooter()),
                      icon: const Icon(LucideIcons.trash2, size: 16, color: DawalColors.brand),
                      label: const Text('Supprimer', style: TextStyle(color: DawalColors.brand)),
                    ),
                  const Spacer(),
                  TextButton(
                    onPressed: () => Navigator.pop(context),
                    child: const Text('Annuler'),
                  ),
                  const SizedBox(width: 8),
                  FilledButton.icon(
                    onPressed: (!_hasAnyContent && widget.initial == null)
                        ? null
                        : () => Navigator.pop(
                              context,
                              _hasAnyContent ? ApplyHeaderFooter(_buildSpec()) : const RemoveHeaderFooter(),
                            ),
                    icon: const Icon(LucideIcons.check, size: 17),
                    label: Text(_hasAnyContent ? 'Appliquer au document' : 'Supprimer'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
