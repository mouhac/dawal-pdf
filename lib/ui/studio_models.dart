import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../src/rust/api/document.dart';

/// Outil actif dans l'atelier d'édition et de création (panneau latéral façon Acrobat Pro).
enum StudioTool {
  /// Modifier le texte existant en place et déplacer/redimensionner les images.
  selectEdit,

  /// Ajouter une zone de texte riche (police, taille, gras, italique, souligné, barré, couleur).
  addText,

  /// Surligner (bande semi-transparente en mode produit).
  highlight,

  /// Souligner une zone ou un texte.
  underline,

  /// Barrer une zone ou un texte.
  strikethrough,

  /// Dessin à main levée / coloriage au pinceau.
  draw,

  /// Rectangle (contour et/ou remplissage coloré).
  rectangle,

  /// Cercle / ellipse (contour et/ou remplissage coloré).
  ellipse,

  /// Segment de droite.
  line,

  /// Flèche.
  arrow,

  /// Insérer un tableau complet (en-tête, couleurs, cellules).
  table,

  /// Signer (signature manuscrite, saisie ou image).
  signature,

  /// Insérer une image sur la page.
  addImage,
}

/// Palette rapide de couleurs d'encre et de texte.
const studioInkPalette = <int>[
  0x111827, // Noir profond
  0x475569, // Ardoise
  0xE5483B, // Rouge Dawal
  0xDC2626, // Rouge vif
  0xEA580C, // Orange
  0xCA8A04, // Or foncé
  0x16A34A, // Vert
  0x0D9488, // Sarcelle
  0x2563EB, // Bleu stylo
  0x1D4ED8, // Bleu marine
  0x7C3AED, // Violet
  0xDB2777, // Rose
  0xFFFFFF, // Blanc
];

/// Palette dédiée au surligneur et aux fonds pastel.
const studioHighlightPalette = <int>[
  0xFFE63B, // Jaune fluo
  0x86EFAC, // Vert pastel
  0x7DD3FC, // Bleu ciel
  0xF9A8D4, // Rose
  0xFDBA74, // Orange doux
  0xD8B4FE, // Lavande
  0xFCA5A5, // Corail clair
  0xE2E8F0, // Gris doux
];

/// Type de signature enregistrée.
enum SignatureKind { drawn, typed, image }

/// Une signature réutilisable (dessinée en vecteurs normalisés 0..1, tapée ou image).
class SavedSignature {
  const SavedSignature({
    required this.id,
    required this.label,
    required this.kind,
    required this.color,
    this.strokes = const [],
    this.strokeWidth = 2.4,
    this.typedText = '',
    this.fontFamily = 'Times New Roman',
    this.imagePath = '',
    this.aspectRatio = 2.6,
  });

  final String id;
  final String label;
  final SignatureKind kind;
  final int color;

  /// Traits normalisés dans `[0..1] × [0..1]` pour `SignatureKind.drawn`.
  final List<List<Offset>> strokes;
  final double strokeWidth;

  /// Texte + police pour `SignatureKind.typed`.
  final String typedText;
  final String fontFamily;

  /// Chemin de fichier pour `SignatureKind.image`.
  final String imagePath;

  /// Rapport largeur / hauteur naturel de la signature.
  final double aspectRatio;

  Map<String, Object?> toJson() => {
        'id': id,
        'label': label,
        'kind': kind.name,
        'color': color,
        'strokes': [
          for (final s in strokes)
            [
              for (final p in s) [p.dx, p.dy],
            ],
        ],
        'strokeWidth': strokeWidth,
        'typedText': typedText,
        'fontFamily': fontFamily,
        'imagePath': imagePath,
        'aspectRatio': aspectRatio,
      };

  static SavedSignature? fromJson(Map<String, Object?> m) {
    final kindName = m['kind'] as String?;
    final kind = SignatureKind.values.where((k) => k.name == kindName).firstOrNull;
    if (kind == null) return null;
    final rawStrokes = m['strokes'] as List<Object?>? ?? const [];
    final strokes = <List<Offset>>[];
    for (final rs in rawStrokes) {
      if (rs is! List) continue;
      final pts = <Offset>[];
      for (final pt in rs) {
        if (pt is List && pt.length >= 2) {
          final x = (pt[0] as num?)?.toDouble();
          final y = (pt[1] as num?)?.toDouble();
          if (x != null && y != null) pts.add(Offset(x, y));
        }
      }
      if (pts.isNotEmpty) strokes.add(pts);
    }
    return SavedSignature(
      id: (m['id'] as String?) ?? '${DateTime.now().microsecondsSinceEpoch}',
      label: (m['label'] as String?) ?? 'Signature',
      kind: kind,
      color: (m['color'] as num?)?.toInt() ?? 0x1D4ED8,
      strokes: strokes,
      strokeWidth: (m['strokeWidth'] as num?)?.toDouble() ?? 2.4,
      typedText: (m['typedText'] as String?) ?? '',
      fontFamily: (m['fontFamily'] as String?) ?? 'Times New Roman',
      imagePath: (m['imagePath'] as String?) ?? '',
      aspectRatio: (m['aspectRatio'] as num?)?.toDouble() ?? 2.6,
    );
  }
}

/// Facteur de conversion millimètres → points PDF (1 pouce = 25,4 mm = 72 pt).
const double mmToPt = 72.0 / 25.4;

/// Norme de marges PDF prédéfinie (ou personnalisée).
enum PageMarginPreset {
  /// Standard ISO / PDF : 20 mm sur les 4 côtés.
  standard,

  /// Normale (style Word) : 25 mm sur les 4 côtés.
  wordNormal,

  /// Étroite : 12,7 mm (0,5 pouce) sur les 4 côtés.
  narrow,

  /// Large : 30 mm sur les 4 côtés.
  wide,

  /// Réglage personnalisé par côté (en mm).
  custom,
}

/// Délimitations (marges) d'une page PDF exprimées en millimètres.
class PageMarginSettings {
  const PageMarginSettings({
    required this.preset,
    required this.topMm,
    required this.bottomMm,
    required this.leftMm,
    required this.rightMm,
  });

  factory PageMarginSettings.standard() =>
      const PageMarginSettings(preset: PageMarginPreset.standard, topMm: 20, bottomMm: 20, leftMm: 20, rightMm: 20);

  factory PageMarginSettings.fromPreset(PageMarginPreset preset) => switch (preset) {
        PageMarginPreset.standard => PageMarginSettings.standard(),
        PageMarginPreset.wordNormal =>
          const PageMarginSettings(preset: PageMarginPreset.wordNormal, topMm: 25, bottomMm: 25, leftMm: 25, rightMm: 25),
        PageMarginPreset.narrow =>
          const PageMarginSettings(preset: PageMarginPreset.narrow, topMm: 12.7, bottomMm: 12.7, leftMm: 12.7, rightMm: 12.7),
        PageMarginPreset.wide =>
          const PageMarginSettings(preset: PageMarginPreset.wide, topMm: 30, bottomMm: 30, leftMm: 30, rightMm: 30),
        PageMarginPreset.custom =>
          const PageMarginSettings(preset: PageMarginPreset.custom, topMm: 20, bottomMm: 20, leftMm: 20, rightMm: 20),
      };

  final PageMarginPreset preset;
  final double topMm;
  final double bottomMm;
  final double leftMm;
  final double rightMm;

  double get topPt => topMm * mmToPt;
  double get bottomPt => bottomMm * mmToPt;
  double get leftPt => leftMm * mmToPt;
  double get rightPt => rightMm * mmToPt;

  String get label => switch (preset) {
        PageMarginPreset.standard => 'Standard (20 mm)',
        PageMarginPreset.wordNormal => 'Normale (25 mm)',
        PageMarginPreset.narrow => 'Étroite (12,7 mm)',
        PageMarginPreset.wide => 'Large (30 mm)',
        PageMarginPreset.custom => 'Personnalisée',
      };

  PageMarginSettings copyWith({
    PageMarginPreset? preset,
    double? topMm,
    double? bottomMm,
    double? leftMm,
    double? rightMm,
  }) =>
      PageMarginSettings(
        preset: preset ?? this.preset,
        topMm: (topMm ?? this.topMm).clamp(5.0, 60.0),
        bottomMm: (bottomMm ?? this.bottomMm).clamp(5.0, 60.0),
        leftMm: (leftMm ?? this.leftMm).clamp(5.0, 60.0),
        rightMm: (rightMm ?? this.rightMm).clamp(5.0, 60.0),
      );

  @override
  bool operator ==(Object other) =>
      other is PageMarginSettings &&
      other.preset == preset &&
      other.topMm == topMm &&
      other.bottomMm == bottomMm &&
      other.leftMm == leftMm &&
      other.rightMm == rightMm;

  @override
  int get hashCode => Object.hash(preset, topMm, bottomMm, leftMm, rightMm);
}

/// Configuration d'un tableau prêt à être inséré sur la page.
class TableDraft {
  const TableDraft({
    required this.rows,
    this.colWeights = const [],
    this.headerRow = true,
    this.headerBg = 0x1E3A5F,
    this.headerTextColor = 0xFFFFFF,
    this.cellBg = 0xFFFFFF,
    this.zebraBg = 0xF1F5F9,
    this.borderColor = 0x94A3B8,
    this.borderWidth = 0.75,
    this.fontFamily = 'Arial',
    this.fontSize = 11.0,
    this.textColor = 0x111827,
    this.bold = false,
    this.italic = false,
    this.underline = false,
    this.cellPadding = 6.0,
    this.widthPt = 480.0,
  });

  final List<List<String>> rows;
  final List<double> colWeights;
  final bool headerRow;
  final int headerBg;
  final int headerTextColor;
  final int? cellBg;
  final int? zebraBg;
  final int borderColor;
  final double borderWidth;
  final String fontFamily;
  final double fontSize;
  final int textColor;
  final bool bold;
  final bool italic;
  final bool underline;
  final double cellPadding;
  final double widthPt;

  int get rowCount => rows.length;
  int get colCount => rows.isEmpty ? 0 : rows.first.length;

  factory TableDraft.fromSpec(TableSpecDto s) => TableDraft(
        rows: [for (final r in s.rows) List<String>.from(r)],
        colWeights: s.colWeights.toList(),
        headerRow: s.headerRow,
        headerBg: s.headerBg,
        headerTextColor: s.headerTextColor,
        cellBg: s.cellBg,
        zebraBg: s.zebraBg,
        borderColor: s.borderColor,
        borderWidth: s.borderWidth,
        fontFamily: s.fontFamily,
        fontSize: s.fontSize,
        textColor: s.textColor,
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        cellPadding: s.cellPadding,
        widthPt: s.width,
      );

  TableSpecDto toSpec({required int page, required double x, required double y, double? width}) {
    return TableSpecDto(
      page: page,
      x: x,
      y: y,
      width: width ?? widthPt,
      rows: rows,
      colWeights: Float64List.fromList(colWeights),
      headerRow: headerRow,
      headerBg: headerBg,
      headerTextColor: headerTextColor,
      cellBg: cellBg,
      zebraBg: zebraBg,
      borderColor: borderColor,
      borderWidth: borderWidth,
      fontFamily: fontFamily,
      fontSize: fontSize,
      textColor: textColor,
      bold: bold,
      italic: italic,
      underline: underline,
      cellPadding: cellPadding,
    );
  }
}

/// Préférences et état courant des outils de l'atelier Acrobat (partagés entre création et édition).
class StudioState {
  StudioTool tool = StudioTool.selectEdit;

  // Typographie (zone de texte riche)
  String fontFamily = 'Arial';
  double fontSize = 14.0;
  bool bold = false;
  bool italic = false;
  bool underline = false;
  bool strikethrough = false;
  bool bulletList = false;
  bool numberedList = false;
  double lineSpacing = 1.32;
  double charSpacing = 0.0;
  int textColor = 0x111827;
  int? textBgColor;
  TextAlignDto textAlign = TextAlignDto.left;

  // Surlignage, soulignement, formes et coloriage
  int highlightColor = 0xFFE63B;
  double highlightOpacity = 0.40;
  int strokeColor = 0xE5483B;
  int fillColor = 0xFEE2E2;
  bool useFill = false;
  double strokeWidth = 2.5;
  double opacity = 1.0;

  static const fontSizeChoices = <double>[6, 8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 32, 36, 48, 64, 72];
  static const lineSpacingChoices = <double>[1.0, 1.15, 1.32, 1.5, 1.8, 2.0, 2.5];
  static const charSpacingChoices = <double>[-0.5, 0.0, 0.5, 1.0, 2.0, 4.0];

  // Normes de page : marges, repères visuels et aimantation magnétique
  PageMarginSettings margins = PageMarginSettings.standard();
  bool showMarginGuides = false;
  bool magneticSnap = true;

  // Tableau, signature et image prêts à poser
  TableDraft? pendingTable;
  SavedSignature? activeSignature;
  List<SavedSignature> savedSignatures = [];
  String? pendingImagePath;
  double pendingImageAspectRatio = 4 / 3;

  static const _sigsKey = 'dawal_saved_signatures_v1';

  Future<void> loadSignatures() async {
    final prefs = await SharedPreferences.getInstance();
    final raw = prefs.getString(_sigsKey);
    if (raw == null || raw.isEmpty) return;
    try {
      final list = jsonDecode(raw);
      if (list is! List) return;
      savedSignatures = [
        for (final item in list)
          if (item is Map<String, Object?>) ?SavedSignature.fromJson(item),
      ];
      if (activeSignature == null && savedSignatures.isNotEmpty) {
        activeSignature = savedSignatures.first;
      }
    } catch (_) {
      // Cache corrompu ignoré sans bloquer l'éditeur.
    }
  }

  Future<void> saveSignature(SavedSignature sig) async {
    savedSignatures.removeWhere((s) => s.id == sig.id);
    savedSignatures.insert(0, sig);
    if (savedSignatures.length > 12) {
      savedSignatures = savedSignatures.sublist(0, 12);
    }
    activeSignature = sig;
    await _persistSignatures();
  }

  Future<void> deleteSignature(String id) async {
    savedSignatures.removeWhere((s) => s.id == id);
    if (activeSignature?.id == id) {
      activeSignature = savedSignatures.firstOrNull;
    }
    await _persistSignatures();
  }

  Future<void> _persistSignatures() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_sigsKey, jsonEncode([for (final s in savedSignatures) s.toJson()]));
  }
}

/// Vrai si le texte ne contient que des préfixes de liste vides (`•`, `1.`) sans contenu réel.
bool isListPrefixOnly(String raw) {
  final lines = raw.replaceAll('\r\n', '\n').split('\n');
  for (final l in lines) {
    final stripped = l.replaceFirst(RegExp(r'^\s*(?:•|\d+\.)\s*'), '').trim();
    if (stripped.isNotEmpty) return false;
  }
  return true;
}

/// Retire les préfixes de liste à puces (`• `) ou numérotées (`1. `) de chaque ligne.
String stripListPrefixes(String raw) {
  return raw
      .replaceAll('\r\n', '\n')
      .split('\n')
      .map((l) => l.replaceFirst(RegExp(r'^\s*(?:•\s*|\d+\.\s*)'), ''))
      .join('\n');
}

/// Applique le mode liste (puces ou numérotée) ou le retire proprement si désactivé.
String applyListFormatting(String raw, {required bool bullet, required bool numbered, bool stripIfOff = false}) {
  final lines = raw.replaceAll('\r\n', '\n').split('\n');
  if (bullet) {
    return [
      for (final l in lines)
        if (l.trim().isEmpty)
          l
        else
          '• ${l.replaceFirst(RegExp(r'^\s*(?:•\s*|\d+\.\s*)'), '')}',
    ].join('\n');
  }
  if (numbered) {
    var n = 1;
    return [
      for (final l in lines)
        if (l.trim().isEmpty)
          l
        else
          '${n++}. ${l.replaceFirst(RegExp(r'^\s*(?:•\s*|\d+\.\s*)'), '')}',
    ].join('\n');
  }
  return stripIfOff ? stripListPrefixes(raw) : raw;
}

/// Détecte si un bloc existant est formaté en liste à puces ou numérotée.
(bool bullet, bool numbered) detectListMode(String raw) {
  final nonEmpty = raw.replaceAll('\r\n', '\n').split('\n').where((l) => l.trim().isNotEmpty).toList();
  if (nonEmpty.isEmpty) return (false, false);
  final allBullets = nonEmpty.every((l) => l.trimLeft().startsWith('•'));
  if (allBullets) return (true, false);
  final allNumbers = nonEmpty.every((l) => RegExp(r'^\s*\d+\.\s').hasMatch(l));
  if (allNumbers) return (false, true);
  return (false, false);
}

/// Continue automatiquement une liste à puces (`• `) ou numérotée (`N. `) à l'appui sur Entrée.
class ListAutoContinueFormatter extends TextInputFormatter {
  const ListAutoContinueFormatter({required this.bullet, required this.numbered});

  final bool bullet;
  final bool numbered;

  @override
  TextEditingValue formatEditUpdate(TextEditingValue oldValue, TextEditingValue newValue) {
    if (newValue.text.length != oldValue.text.length + 1) return newValue;
    final pos = newValue.selection.baseOffset;
    if (pos <= 0 || pos > newValue.text.length || newValue.text[pos - 1] != '\n') return newValue;

    final before = newValue.text.substring(0, pos - 1);
    final lineStart = before.lastIndexOf('\n') + 1;
    final prevLine = before.substring(lineStart);
    final after = newValue.text.substring(pos);

    String? prefix;
    final numMatch = RegExp(r'^(\s*)(\d+)\.\s+(.*)$').firstMatch(prevLine);
    final bulletMatch = RegExp(r'^(\s*)•\s+(.*)$').firstMatch(prevLine);

    if (numMatch != null) {
      if (numMatch.group(3)!.trim().isEmpty) {
        // Entrée sur un élément numéroté vide : termine la liste proprement.
        final trimmedBefore = newValue.text.substring(0, lineStart);
        return TextEditingValue(
          text: '$trimmedBefore$after',
          selection: TextSelection.collapsed(offset: trimmedBefore.length),
        );
      }
      final nextNum = (int.tryParse(numMatch.group(2)!) ?? 0) + 1;
      prefix = '${numMatch.group(1)}$nextNum. ';
    } else if (bulletMatch != null) {
      if (bulletMatch.group(2)!.trim().isEmpty) {
        final trimmedBefore = newValue.text.substring(0, lineStart);
        return TextEditingValue(
          text: '$trimmedBefore$after',
          selection: TextSelection.collapsed(offset: trimmedBefore.length),
        );
      }
      prefix = '${bulletMatch.group(1)}• ';
    } else if (bullet && prevLine.trim().isNotEmpty) {
      prefix = '• ';
    } else if (numbered && prevLine.trim().isNotEmpty) {
      final count = before.split('\n').where((l) => l.trim().isNotEmpty).length;
      prefix = '${count + 1}. ';
    }

    if (prefix == null) return newValue;
    final updated = '${newValue.text.substring(0, pos)}$prefix$after';
    return TextEditingValue(
      text: updated,
      selection: TextSelection.collapsed(offset: pos + prefix.length),
    );
  }
}
