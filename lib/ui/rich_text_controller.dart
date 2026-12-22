import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../src/rust/api/document.dart';

/// Style typographique d'un fragment de texte (`RichSpanRun`) au sein d'un paragraphe.
@immutable
class RichSpanStyle {
  const RichSpanStyle({
    required this.fontFamily,
    required this.fontSize,
    this.bold = false,
    this.italic = false,
    this.underline = false,
    this.strikethrough = false,
    this.color = 0x111827,
    this.backgroundColor,
    this.charSpacing = 0.0,
  });

  factory RichSpanStyle.fromDto(RichTextSpanDto d) => RichSpanStyle(
        fontFamily: d.fontFamily,
        fontSize: d.fontSize,
        bold: d.bold,
        italic: d.italic,
        underline: d.underline,
        strikethrough: d.strikethrough,
        color: d.color,
        backgroundColor: d.backgroundColor,
        charSpacing: d.charSpacing,
      );

  factory RichSpanStyle.fromBlock(TextBlockDto block) {
    var family = block.fontName;
    final dash = family.indexOf('-');
    if (dash > 0) family = family.substring(0, dash);
    family = family.replaceAll(RegExp(r'(MT|PS|PSMT)$'), '').trim();
    if (family.isEmpty) {
      family = switch (block.family) {
        1 => 'Times New Roman',
        2 => 'Courier New',
        _ => 'Arial',
      };
    }
    return RichSpanStyle(
      fontFamily: family,
      fontSize: block.fontSize.clamp(4.0, 200.0).toDouble(),
      bold: block.bold,
      italic: block.italic,
      underline: block.underline,
      strikethrough: block.strikethrough,
      color: block.color,
      backgroundColor: null, // Le fond de bloc appartient au cadre, pas aux fragments individuels.
      charSpacing: block.charSpacing.clamp(-2.0, 20.0).toDouble(),
    );
  }

  final String fontFamily;
  final double fontSize;
  final bool bold;
  final bool italic;
  final bool underline;
  final bool strikethrough;
  final int color;
  final int? backgroundColor;
  final double charSpacing;

  RichSpanStyle copyWith({
    String? fontFamily,
    double? fontSize,
    bool? bold,
    bool? italic,
    bool? underline,
    bool? strikethrough,
    int? color,
    int? backgroundColor,
    bool clearBackgroundColor = false,
    double? charSpacing,
  }) {
    return RichSpanStyle(
      fontFamily: fontFamily ?? this.fontFamily,
      fontSize: fontSize ?? this.fontSize,
      bold: bold ?? this.bold,
      italic: italic ?? this.italic,
      underline: underline ?? this.underline,
      strikethrough: strikethrough ?? this.strikethrough,
      color: color ?? this.color,
      backgroundColor: clearBackgroundColor ? null : (backgroundColor ?? this.backgroundColor),
      charSpacing: charSpacing ?? this.charSpacing,
    );
  }

  static List<String> fallbackForFamily(String family) {
    final low = family.toLowerCase();
    if (low.contains('courier') || low.contains('mono') || low.contains('consolas') || low.contains('cousine')) {
      return const ['Courier New', 'Liberation Mono', 'monospace'];
    }
    if ((low.contains('times') ||
            low.contains('serif') ||
            low.contains('georgia') ||
            low.contains('cambria') ||
            low.contains('palatino') ||
            low.contains('garamond') ||
            low.contains('tinos') ||
            low.contains('bookman') ||
            low.contains('schoolbook')) &&
        !low.contains('sans')) {
      return const ['Times New Roman', 'Liberation Serif', 'serif'];
    }
    return const ['Arial', 'Liberation Sans', 'sans-serif'];
  }

  TextStyle toTextStyle(double pxPerPt, {required double lineHeight}) {
    final deco = TextDecoration.combine([
      if (underline) TextDecoration.underline,
      if (strikethrough) TextDecoration.lineThrough,
    ]);
    return TextStyle(
      fontFamily: fontFamily.isEmpty ? 'Arial' : fontFamily,
      fontFamilyFallback: fallbackForFamily(fontFamily),
      fontSize: fontSize * pxPerPt,
      fontWeight: bold ? FontWeight.w700 : FontWeight.w400,
      fontStyle: italic ? FontStyle.italic : FontStyle.normal,
      decoration: deco,
      decorationColor: Color(0xFF000000 | color),
      letterSpacing: charSpacing * pxPerPt,
      color: Color(0xFF000000 | color),
      backgroundColor: backgroundColor != null ? Color(0xFF000000 | backgroundColor!) : null,
      height: lineHeight,
    );
  }

  RichTextSpanDto toDto(String text) => RichTextSpanDto(
        text: text,
        fontFamily: fontFamily,
        fontSize: fontSize,
        bold: bold,
        italic: italic,
        underline: underline,
        strikethrough: strikethrough,
        color: color,
        backgroundColor: backgroundColor,
        charSpacing: charSpacing,
      );

  @override
  bool operator ==(Object other) =>
      other is RichSpanStyle &&
      other.fontFamily == fontFamily &&
      (other.fontSize - fontSize).abs() < 0.01 &&
      other.bold == bold &&
      other.italic == italic &&
      other.underline == underline &&
      other.strikethrough == strikethrough &&
      other.color == color &&
      other.backgroundColor == backgroundColor &&
      (other.charSpacing - charSpacing).abs() < 0.01;

  @override
  int get hashCode => Object.hash(
        fontFamily,
        (fontSize * 100).round(),
        bold,
        italic,
        underline,
        strikethrough,
        color,
        backgroundColor,
        (charSpacing * 100).round(),
      );
}

/// Un fragment de texte continu partageant le même [RichSpanStyle].
@immutable
class RichSpanRun {
  const RichSpanRun({required this.text, required this.style});

  final String text;
  final RichSpanStyle style;

  @override
  bool operator ==(Object other) => other is RichSpanRun && other.text == text && other.style == style;

  @override
  int get hashCode => Object.hash(text, style);
}

/// Presse-papiers interne riche pour conserver les fragments multi-styles lors d'un
/// Copier (`Ctrl+C`) → Coller (`Ctrl+V`) entre blocs de texte ou sur la page.
class DawalRichClipboard {
  DawalRichClipboard._();

  static String? plainText;
  static List<RichSpanRun>? spans;
  static RichTextBoxDto? copiedBlock;

  static void storeSelection(String text, List<RichSpanRun> selectedSpans) {
    plainText = text;
    spans = List<RichSpanRun>.unmodifiable(selectedSpans);
    copiedBlock = null;
  }

  static void storeBlock(RichTextBoxDto spec, List<RichSpanRun> blockSpans) {
    plainText = spec.text;
    spans = List<RichSpanRun>.unmodifiable(blockSpans);
    copiedBlock = spec;
  }
}

/// Action typographique atomique émise par le panneau gauche ou un raccourci clavier
/// (`Ctrl+B/I/U`). Permet de modifier **uniquement la propriété cliquée** sur les mots
/// sélectionnés sans jamais écraser les autres styles du paragraphe.
sealed class TextFormatAction {
  const TextFormatAction();
}

final class SetFontFamilyAction extends TextFormatAction {
  const SetFontFamilyAction(this.family);
  final String family;
}

final class SetFontSizeAction extends TextFormatAction {
  const SetFontSizeAction(this.size);
  final double size;
}

final class SetBoldAction extends TextFormatAction {
  const SetBoldAction(this.value);
  final bool value;
}

final class SetItalicAction extends TextFormatAction {
  const SetItalicAction(this.value);
  final bool value;
}

final class SetUnderlineAction extends TextFormatAction {
  const SetUnderlineAction(this.value);
  final bool value;
}

final class SetStrikethroughAction extends TextFormatAction {
  const SetStrikethroughAction(this.value);
  final bool value;
}

final class SetTextColorAction extends TextFormatAction {
  const SetTextColorAction(this.color);
  final int color;
}

final class SetBackgroundColorAction extends TextFormatAction {
  const SetBackgroundColorAction(this.color);
  final int? color;
}

final class SetTextAlignAction extends TextFormatAction {
  const SetTextAlignAction(this.align);
  final TextAlignDto align;
}

final class SetLineSpacingAction extends TextFormatAction {
  const SetLineSpacingAction(this.spacing);
  final double spacing;
}

final class SetCharSpacingAction extends TextFormatAction {
  const SetCharSpacingAction(this.spacing);
  final double spacing;
}

final class SetListModeAction extends TextFormatAction {
  const SetListModeAction({required this.bullet, required this.numbered});
  final bool bullet;
  final bool numbered;
}

final class ApplyTextPresetAction extends TextFormatAction {
  const ApplyTextPresetAction({required this.size, required this.bold, required this.lineSpacing});
  final double size;
  final bool bold;
  final double lineSpacing;
}

/// Commande versionnée de formatage envoyée par `ViewerPage` au bloc actif.
@immutable
class TextFormatCommand {
  const TextFormatCommand({required this.revision, required this.action});
  final int revision;
  final TextFormatAction action;
}

/// Comportement vertical exact : supprime le faux demi-interligne au-dessus de la 1re ligne
/// et sous la dernière ligne dans `TextField`, afin que le texte affiché pendant la saisie
/// corresponde au pixel près au rendu PDF Rust.
const dawalTextHeightBehavior = TextHeightBehavior(
  applyHeightToFirstAscent: false,
  applyHeightToLastDescent: false,
);

/// Contrôleur de texte riche WYSIWYG basé sur des fragments (`RichSpanRun`).
///
/// Permet :
/// - de formater **uniquement les mots sélectionnés** (couleur, police, taille, gras,
///   italique, souligné, barré, surlignage, espacement) sans jamais altérer le reste du paragraphe ;
/// - d'éditer, effacer (`Backspace`/`Suppr`), coller et annuler en préservant intact le style
///   de chaque caractère environnant ;
/// - d'afficher le résultat en direct dans `TextField` via [buildTextSpan].
class RichSpanTextController extends TextEditingController {
  RichSpanTextController({
    required RichSpanStyle initialStyle,
    required this.pxPerPt,
    required this.lineHeight,
    List<RichSpanRun> initialSpans = const [],
    String? initialText,
  })  : _typingStyle = initialStyle,
        _spans = const [],
        super(
          text: initialSpans.isNotEmpty
              ? initialSpans.map((s) => s.text).join()
              : (initialText ?? ''),
        ) {
    if (initialSpans.isNotEmpty) {
      _spans = normalizeSpans(initialSpans);
      if (_spans.isNotEmpty) _typingStyle = _spans.first.style;
    } else if (text.isNotEmpty) {
      _spans = [RichSpanRun(text: text, style: initialStyle)];
    }
  }

  factory RichSpanTextController.fromBlock(
    TextBlockDto block, {
    required double pxPerPt,
    required double lineHeight,
  }) {
    final baseStyle = RichSpanStyle.fromBlock(block);
    if (block.spans.isNotEmpty) {
      final runs = [
        for (final s in block.spans)
          if (s.text.isNotEmpty) RichSpanRun(text: s.text, style: RichSpanStyle.fromDto(s)),
      ];
      final joined = runs.map((r) => r.text).join();
      if (joined == block.text && runs.isNotEmpty) {
        return RichSpanTextController(
          initialStyle: runs.first.style,
          pxPerPt: pxPerPt,
          lineHeight: lineHeight,
          initialSpans: runs,
        );
      }
    }
    return RichSpanTextController(
      initialStyle: baseStyle,
      pxPerPt: pxPerPt,
      lineHeight: lineHeight,
      initialText: block.text,
    );
  }

  double pxPerPt;
  double lineHeight;
  List<RichSpanRun> _spans;
  RichSpanStyle _typingStyle;
  bool _suppressSync = false;

  /// Vrai lorsqu'un style distinct a été saisi explicitement au curseur (ne pas écraser
  /// immédiatement au prochain notify sans déplacement de curseur).
  bool _explicitTypingStyle = false;

  List<RichSpanRun> get spans => List<RichSpanRun>.unmodifiable(_spans);
  RichSpanStyle get typingStyle => _typingStyle;

  bool get hasNonEmptySelection =>
      selection.isValid && !selection.isCollapsed && selection.baseOffset != selection.extentOffset;

  (int start, int end) get normalizedSelection {
    if (!selection.isValid) return (0, 0);
    final a = selection.baseOffset.clamp(0, text.length);
    final b = selection.extentOffset.clamp(0, text.length);
    return a <= b ? (a, b) : (b, a);
  }

  int get selectedLength {
    final (s, e) = normalizedSelection;
    return e - s;
  }

  /// Vrai si le paragraphe contient plusieurs styles différents (ou un surlignage partiel).
  bool get hasMixedStyles {
    if (_spans.length > 1) return true;
    if (_spans.length == 1 && _spans.first.style.backgroundColor != null) return true;
    return false;
  }

  /// Style actif à la position du curseur ou au début de la sélection (pour synchroniser le panneau gauche).
  RichSpanStyle get activeStyle {
    if (_spans.isEmpty || text.isEmpty) return _typingStyle;
    if (hasNonEmptySelection) {
      final (s, _) = normalizedSelection;
      return styleAtOffset(s);
    }
    if (_explicitTypingStyle) return _typingStyle;
    if (selection.isValid) {
      final off = selection.baseOffset.clamp(0, text.length);
      if (off > 0) return styleAtOffset(off - 1);
      return styleAtOffset(0);
    }
    return _typingStyle;
  }

  RichSpanStyle styleAtOffset(int offset) {
    if (_spans.isEmpty) return _typingStyle;
    final target = offset.clamp(0, math.max(0, text.length - 1));
    var pos = 0;
    for (final run in _spans) {
      final end = pos + run.text.length;
      if (target < end) return run.style;
      pos = end;
    }
    return _spans.last.style;
  }

  static List<RichSpanRun> normalizeSpans(List<RichSpanRun> input) {
    final out = <RichSpanRun>[];
    for (final run in input) {
      if (run.text.isEmpty) continue;
      if (out.isNotEmpty && out.last.style == run.style) {
        out[out.length - 1] = RichSpanRun(text: '${out.last.text}${run.text}', style: run.style);
      } else {
        out.add(run);
      }
    }
    return out;
  }

  /// Réinitialise complètement le contenu et les fragments (ex. lors du chargement d'un bloc).
  void resetWithSpans({
    required List<RichSpanRun> spans,
    required RichSpanStyle defaultStyle,
    TextSelection? initialSelection,
  }) {
    _suppressSync = true;
    try {
      _spans = normalizeSpans(spans);
      final joined = _spans.map((s) => s.text).join();
      _typingStyle = _spans.isNotEmpty ? _spans.last.style : defaultStyle;
      _explicitTypingStyle = false;
      super.value = TextEditingValue(
        text: joined,
        selection: initialSelection ?? TextSelection.collapsed(offset: joined.length),
      );
    } finally {
      _suppressSync = false;
    }
  }

  /// Applique une transformation de style :
  /// - si une plage de texte est sélectionnée : modifie **UNIQUEMENT** la sélection ;
  /// - sinon si [applyToAllWhenCollapsed] est vrai : applique à tout le bloc ;
  /// - sinon : met à jour le style de saisie pour les prochains caractères tapés.
  bool applyStyle(
    RichSpanStyle Function(RichSpanStyle current) transform, {
    required bool applyToAllWhenCollapsed,
  }) {
    if (hasNonEmptySelection) {
      final (selStart, selEnd) = normalizedSelection;
      final rebuilt = <RichSpanRun>[];
      var pos = 0;
      for (final run in _spans) {
        final runEnd = pos + run.text.length;
        if (runEnd <= selStart || pos >= selEnd) {
          rebuilt.add(run);
        } else {
          if (pos < selStart) {
            rebuilt.add(RichSpanRun(text: run.text.substring(0, selStart - pos), style: run.style));
          }
          final midStart = math.max(pos, selStart) - pos;
          final midEnd = math.min(runEnd, selEnd) - pos;
          rebuilt.add(
            RichSpanRun(
              text: run.text.substring(midStart, midEnd),
              style: transform(run.style),
            ),
          );
          if (runEnd > selEnd) {
            rebuilt.add(RichSpanRun(text: run.text.substring(selEnd - pos), style: run.style));
          }
        }
        pos = runEnd;
      }
      _spans = normalizeSpans(rebuilt);
      _typingStyle = activeStyle;
      _explicitTypingStyle = false;
      notifyListeners();
      return true;
    }

    if (applyToAllWhenCollapsed && _spans.isNotEmpty) {
      _spans = normalizeSpans([
        for (final run in _spans) RichSpanRun(text: run.text, style: transform(run.style)),
      ]);
      _typingStyle = transform(_typingStyle);
      _explicitTypingStyle = false;
      notifyListeners();
      return true;
    }

    _typingStyle = transform(_typingStyle);
    _explicitTypingStyle = true;
    notifyListeners();
    return false;
  }

  /// Extrait les fragments stylés correspondant à la sélection courante (ou à tout le bloc).
  List<RichSpanRun> sliceRange(int start, int end) {
    final s = start.clamp(0, text.length);
    final e = end.clamp(s, text.length);
    if (s == e) return const [];
    final out = <RichSpanRun>[];
    var pos = 0;
    for (final run in _spans) {
      final runEnd = pos + run.text.length;
      if (runEnd > s && pos < e) {
        final a = math.max(pos, s) - pos;
        final b = math.min(runEnd, e) - pos;
        out.add(RichSpanRun(text: run.text.substring(a, b), style: run.style));
      }
      pos = runEnd;
    }
    return normalizeSpans(out);
  }

  /// Supprime la plage sélectionnée (utilisé par Couper `Ctrl+X`) en préservant les styles alentour.
  void deleteSelection() {
    if (!hasNonEmptySelection) return;
    final (selStart, selEnd) = normalizedSelection;
    final cutStyle = styleAtOffset(selStart);
    final before = sliceRange(0, selStart);
    final after = sliceRange(selEnd, text.length);
    final nextSpans = normalizeSpans([...before, ...after]);
    final nextText = nextSpans.map((r) => r.text).join();
    _suppressSync = true;
    try {
      _spans = nextSpans;
      _typingStyle = cutStyle;
      _explicitTypingStyle = true;
      super.value = TextEditingValue(
        text: nextText,
        selection: TextSelection.collapsed(offset: selStart.clamp(0, nextText.length)),
      );
    } finally {
      _suppressSync = false;
    }
  }

  /// Colle une liste de fragments riches à la position du curseur (en remplaçant la sélection).
  void pasteRichSpans(List<RichSpanRun> pasted) {
    if (pasted.isEmpty) return;
    final (selStart, selEnd) = selection.isValid ? normalizedSelection : (text.length, text.length);
    final before = sliceRange(0, selStart);
    final after = sliceRange(selEnd, text.length);
    final nextSpans = normalizeSpans([...before, ...pasted, ...after]);
    final insertedLen = pasted.fold<int>(0, (acc, r) => acc + r.text.length);
    final nextText = nextSpans.map((r) => r.text).join();
    _suppressSync = true;
    try {
      _spans = nextSpans;
      _typingStyle = pasted.last.style;
      _explicitTypingStyle = false;
      super.value = TextEditingValue(
        text: nextText,
        selection: TextSelection.collapsed(offset: selStart + insertedLen),
      );
    } finally {
      _suppressSync = false;
    }
  }

  /// Applique une mise en forme de liste (`• ` / `1. `) ligne par ligne tout en préservant
  /// les styles individuels de chaque caractère existant.
  void applyListTransform(String Function(String plainText) transform) {
    final oldText = text;
    final nextText = transform(oldText);
    if (nextText == oldText) return;
    final oldLines = oldText.split('\n');
    final newLines = nextText.split('\n');
    if (oldLines.length != newLines.length) {
      // Repli générique via diff standard.
      value = TextEditingValue(
        text: nextText,
        selection: TextSelection.collapsed(offset: nextText.length),
      );
      return;
    }
    final rebuilt = <RichSpanRun>[];
    var lineStart = 0;
    for (var i = 0; i < oldLines.length; i++) {
      if (i > 0) {
        final nlStyle = lineStart > 0 ? styleAtOffset(lineStart - 1) : _typingStyle;
        rebuilt.add(RichSpanRun(text: '\n', style: nlStyle));
      }
      final o = oldLines[i];
      final n = newLines[i];
      final lineSpans = sliceRange(lineStart, lineStart + o.length);
      final leadStyle = lineSpans.isNotEmpty ? lineSpans.first.style : _typingStyle;
      // Suffixe commun : on préserve tous les styles du texte après le préfixe de liste.
      var suf = 0;
      while (suf < o.length && suf < n.length && o.codeUnitAt(o.length - 1 - suf) == n.codeUnitAt(n.length - 1 - suf)) {
        suf++;
      }
      if (suf > 0 && _isLowSurrogate(o.codeUnitAt(o.length - suf))) {
        suf--;
      }
      final newPrefix = n.substring(0, n.length - suf);
      if (newPrefix.isNotEmpty) {
        rebuilt.add(RichSpanRun(text: newPrefix, style: leadStyle));
      }
      if (suf > 0) {
        rebuilt.addAll(sliceRange(lineStart + o.length - suf, lineStart + o.length));
      }
      lineStart += o.length + 1;
    }
    resetWithSpans(
      spans: rebuilt,
      defaultStyle: _typingStyle,
      initialSelection: TextSelection.collapsed(offset: nextText.length),
    );
  }

  List<RichTextSpanDto> toDtoSpans() => [for (final r in _spans) r.style.toDto(r.text)];

  @override
  set value(TextEditingValue newValue) {
    if (_suppressSync) {
      super.value = newValue;
      return;
    }
    final oldValue = value;
    final oldText = oldValue.text;
    final newText = newValue.text;
    if (oldText != newText) {
      _reconcileSpans(oldValue, newValue);
      _explicitTypingStyle = false;
    } else if (newValue.selection != oldValue.selection) {
      _explicitTypingStyle = false;
      if (newValue.selection.isValid && text.isNotEmpty) {
        final a = newValue.selection.baseOffset.clamp(0, text.length);
        final b = newValue.selection.extentOffset.clamp(0, text.length);
        final probe = a != b ? math.min(a, b) : (a > 0 ? a - 1 : 0);
        _typingStyle = styleAtOffset(probe);
      }
    }
    super.value = newValue;
  }

  static bool _isHighSurrogate(int cu) => cu >= 0xD800 && cu <= 0xDBFF;
  static bool _isLowSurrogate(int cu) => cu >= 0xDC00 && cu <= 0xDFFF;

  void _reconcileSpans(TextEditingValue oldVal, TextEditingValue newVal) {
    final oldText = oldVal.text;
    final newText = newVal.text;

    if (newText.isEmpty) {
      if (_spans.isNotEmpty) _typingStyle = _spans.first.style;
      _spans = const [];
      return;
    }
    if (oldText.isEmpty || _spans.isEmpty) {
      _spans = [RichSpanRun(text: newText, style: _typingStyle)];
      return;
    }

    // Calcule le préfixe et le suffixe communs, bornés par la position du curseur
    // pour cibler le bon caractère lors d'un Backspace dans des lettres identiques.
    var maxPrefix = math.min(oldText.length, newText.length);
    if (newVal.selection.isValid) {
      final newStart = math.min(newVal.selection.baseOffset, newVal.selection.extentOffset).clamp(0, newText.length);
      if (oldVal.selection.isValid) {
        final oldStart = math.min(oldVal.selection.baseOffset, oldVal.selection.extentOffset).clamp(0, oldText.length);
        maxPrefix = math.min(maxPrefix, math.min(oldStart, newStart));
      } else {
        maxPrefix = math.min(maxPrefix, newStart);
      }
    }
    var prefix = 0;
    while (prefix < maxPrefix && oldText.codeUnitAt(prefix) == newText.codeUnitAt(prefix)) {
      prefix++;
    }
    // Étend encore le préfixe si les caractères suivants coïncident et restent avant la fin de la modif.
    final hardPrefixCap = math.min(oldText.length, newText.length);
    while (prefix < hardPrefixCap &&
        oldText.codeUnitAt(prefix) == newText.codeUnitAt(prefix) &&
        (!newVal.selection.isValid ||
            prefix < math.min(newVal.selection.baseOffset, newVal.selection.extentOffset))) {
      prefix++;
    }
    // Ne jamais couper au milieu d'une paire de substitution UTF-16 (emojis, symboles hors BMP).
    if (prefix > 0 && _isHighSurrogate(oldText.codeUnitAt(prefix - 1))) {
      prefix--;
    }

    final maxSuffix = math.min(oldText.length, newText.length) - prefix;
    var suffix = 0;
    while (suffix < maxSuffix &&
        oldText.codeUnitAt(oldText.length - 1 - suffix) == newText.codeUnitAt(newText.length - 1 - suffix)) {
      suffix++;
    }
    if (suffix > 0 && _isLowSurrogate(oldText.codeUnitAt(oldText.length - suffix))) {
      suffix--;
    }

    final delStart = prefix;
    final delEnd = oldText.length - suffix;
    final inserted = newText.substring(prefix, newText.length - suffix);

    final insertStyle = _explicitTypingStyle
        ? _typingStyle
        : (delStart < delEnd
            ? styleAtOffset(delStart)
            : (delStart > 0 ? styleAtOffset(delStart - 1) : styleAtOffset(0)));

    final before = sliceRange(0, delStart);
    final after = sliceRange(delEnd, oldText.length);
    _spans = normalizeSpans([
      ...before,
      if (inserted.isNotEmpty) RichSpanRun(text: inserted, style: insertStyle),
      ...after,
    ]);
    _typingStyle = insertStyle;
  }

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    if (_spans.isEmpty || text.isEmpty) {
      return TextSpan(style: style, text: text);
    }
    final composing = withComposing && value.composing.isValid && !value.composing.isCollapsed
        ? value.composing
        : null;
    final children = <InlineSpan>[];
    var pos = 0;
    for (final run in _spans) {
      final runEnd = pos + run.text.length;
      final runStyle = run.style.toTextStyle(pxPerPt, lineHeight: lineHeight);
      if (composing == null || runEnd <= composing.start || pos >= composing.end) {
        children.add(TextSpan(text: run.text, style: runStyle));
      } else {
        if (pos < composing.start) {
          children.add(TextSpan(text: run.text.substring(0, composing.start - pos), style: runStyle));
        }
        final cStart = math.max(pos, composing.start) - pos;
        final cEnd = math.min(runEnd, composing.end) - pos;
        children.add(
          TextSpan(
            text: run.text.substring(cStart, cEnd),
            style: runStyle.copyWith(
              decoration: TextDecoration.combine([
                if (runStyle.decoration != null) runStyle.decoration!,
                TextDecoration.underline,
              ]),
            ),
          ),
        );
        if (runEnd > composing.end) {
          children.add(TextSpan(text: run.text.substring(composing.end - pos), style: runStyle));
        }
      }
      pos = runEnd;
    }
    return TextSpan(style: style, children: children);
  }
}
