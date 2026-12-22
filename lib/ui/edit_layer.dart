import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'page_guides_layer.dart';
import 'studio_models.dart';
import 'studio_panel.dart';

/// Calque « Modifier le texte » posé sur une page (façon Adobe Acrobat Pro).
///
/// Chaque paragraphe existant ou nouvellement ajouté est cliquable :
/// - Un clic l'ouvre en édition directe en conservant exactement sa police, sa taille et sa couleur.
/// - Les changements de style dans le panneau gauche s'affichent **en direct (WYSIWYG)** sans
///   fermer la saisie, puis sont validés en **une seule étape d'annulation** (Ctrl+Entrée ou clic hors cadre).
/// - Sa barre d'actions flottante permet de le **déplacer**, le **valider** ou le **supprimer**.
class TextEditLayer extends StatefulWidget {
  const TextEditLayer({
    super.key,
    required this.document,
    required this.page,
    required this.pageWidthPt,
    required this.pageHeightPt,
    required this.pxPerPt,
    required this.revision,
    required this.studio,
    required this.styleRevision,
    required this.onCommit,
    required this.onRestyle,
    required this.onMove,
    required this.onDelete,
    required this.onSelectionChanged,
    this.siblingRectsPt = const [],
    this.onSmartGuidesChanged,
    this.onBlocksCountLoaded,
  });

  final DawalDocument document;
  final int page;
  final double pageWidthPt;
  final double pageHeightPt;
  final double pxPerPt;
  final int revision;
  final StudioState studio;
  final int styleRevision;

  final Future<bool> Function(
    TextBlockDto block,
    String newText, {
    double? maxWidthPt,
    double? dxPt,
  }) onCommit;
  final Future<void> Function(TextBlockDto block, RichTextBoxDto spec) onRestyle;
  final Future<void> Function(TextBlockDto block, double dxPt, double dyPt) onMove;
  final Future<void> Function(TextBlockDto block) onDelete;
  final void Function(TextBlockDto? block, String currentText) onSelectionChanged;
  final List<Rect> siblingRectsPt;
  final ValueChanged<List<SmartGuideLine>>? onSmartGuidesChanged;
  final void Function(int page, int count)? onBlocksCountLoaded;

  @override
  State<TextEditLayer> createState() => _TextEditLayerState();
}

class _TextEditLayerState extends State<TextEditLayer> {
  List<TextBlockDto>? _lines;
  int? _hover;
  TextBlockDto? _editing;
  Offset? _rawDragDeltaPx;
  Offset? _dragDeltaPx;
  double? _customLeftPx;
  double? _customWidthPx;
  double _lastUnshiftedLeftPx = 0.0;
  double _lastEditorWidthPx = 120.0;
  bool _resizing = false;
  bool _styleDirty = false;
  bool _prevBullet = false;
  bool _prevNumbered = false;
  double _lastPageW = 800.0;
  String _lastText = '';
  bool _busy = false;
  final _controller = TextEditingController();
  final _focus = FocusNode();

  @override
  void initState() {
    super.initState();
    _controller.addListener(_notifySelection);
    _load();
  }

  @override
  void didUpdateWidget(covariant TextEditLayer old) {
    super.didUpdateWidget(old);
    if (old.revision != widget.revision || old.page != widget.page || old.document != widget.document) {
      if (_editing != null) {
        _editing = null;
        _dragDeltaPx = null;
        _customLeftPx = null;
        _customWidthPx = null;
        _resizing = false;
        _styleDirty = false;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) widget.onSelectionChanged(null, '');
        });
      }
      _hover = null;
      _load();
    } else {
      if (old.pxPerPt != widget.pxPerPt && old.pxPerPt > 0) {
        final ratio = widget.pxPerPt / old.pxPerPt;
        if (_customLeftPx != null) _customLeftPx = _customLeftPx! * ratio;
        if (_customWidthPx != null) _customWidthPx = _customWidthPx! * ratio;
      }
      if (old.styleRevision != widget.styleRevision && _editing != null) {
        _styleDirty = true;
        final s = widget.studio;
        if (s.bulletList != _prevBullet || s.numberedList != _prevNumbered) {
          final formatted = applyListFormatting(
            _controller.text,
            bullet: s.bulletList,
            numbered: s.numberedList,
            stripIfOff: true,
          );
          _prevBullet = s.bulletList;
          _prevNumbered = s.numberedList;
          if (formatted != _controller.text) {
            _controller.value = TextEditingValue(
              text: formatted,
              selection: TextSelection.collapsed(offset: formatted.length),
            );
          }
        }
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted && _editing != null) _focus.requestFocus();
        });
      }
    }
  }

  @override
  void dispose() {
    _controller.removeListener(_notifySelection);
    _focus.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _notifySelection() {
    final editing = _editing;
    if (editing != null) {
      widget.onSelectionChanged(editing, _controller.text);
      if (editing.lineCount == 1 && _customWidthPx == null && _controller.text != _lastText) {
        _lastText = _controller.text;
        if (mounted) setState(() {});
      }
    }
  }

  void _load() {
    final page = widget.page;
    final revision = widget.revision;
    widget.document.textBlocks(page: page).then(
      (lines) {
        if (mounted && widget.page == page && widget.revision == revision) {
          setState(() => _lines = lines);
          widget.onBlocksCountLoaded?.call(page, lines.length);
        }
      },
      onError: (Object _) {
        if (mounted) {
          setState(() => _lines = const []);
          widget.onBlocksCountLoaded?.call(page, 0);
        }
      },
    );
  }

  void _start(TextBlockDto line) {
    if (_busy) return;
    widget.onSelectionChanged(line, line.text);
    setState(() {
      _editing = line;
      _dragDeltaPx = null;
      _customLeftPx = null;
      _customWidthPx = null;
      _resizing = false;
      _styleDirty = false;
      _prevBullet = widget.studio.bulletList;
      _prevNumbered = widget.studio.numberedList;
      _lastText = line.text;
      _controller.text = line.text;
      _controller.selection = TextSelection.collapsed(offset: line.text.length);
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => _focus.requestFocus());
  }

  void _cancel() {
    setState(() {
      _editing = null;
      _dragDeltaPx = null;
      _customLeftPx = null;
      _customWidthPx = null;
      _resizing = false;
      _styleDirty = false;
    });
    widget.onSelectionChanged(null, '');
  }

  RichTextBoxDto _buildRestyleSpec(TextBlockDto line, String text, {double dxPt = 0.0, double dyPt = 0.0}) {
    final s = widget.studio;
    final f = widget.pxPerPt;
    final boxX = (_lastUnshiftedLeftPx + 2.0) / f + dxPt;
    final boxW = math.max(36.0, (_lastEditorWidthPx - 4.0) / f);
    return RichTextBoxDto(
      page: line.page,
      rect: TextRectDto(
        x: boxX.clamp(0.0, math.max(0.0, _lastPageW / f - 24.0)).toDouble(),
        y: (line.rect.y + dyPt).clamp(0.0, double.infinity).toDouble(),
        width: boxW,
        height: 0.0,
      ),
      text: text,
      fontFamily: s.fontFamily,
      fontSize: s.fontSize,
      bold: s.bold,
      italic: s.italic,
      underline: s.underline,
      strikethrough: s.strikethrough,
      color: s.textColor,
      backgroundColor: s.textBgColor,
      align: s.textAlign,
      lineSpacing: s.lineSpacing,
      charSpacing: s.charSpacing,
    );
  }

  Future<void> _commit() async {
    final line = _editing;
    if (line == null || _busy) return;
    final text = _controller.text;
    final resized = _customWidthPx != null;
    final baseLeft = (_rectOf(line).left - 2.0).clamp(0.0, math.max(0.0, _lastPageW - 36.0)).toDouble();
    final dxPt = _customLeftPx != null ? ((_customLeftPx! - baseLeft) / widget.pxPerPt) : 0.0;
    final double? maxWidthPt =
        resized ? ((_customWidthPx! - 4.0).clamp(24.0, _lastPageW) / widget.pxPerPt) : null;
    if (!_styleDirty && text == line.text && !resized && dxPt.abs() < 0.5) {
      _cancel();
      return;
    }
    setState(() => _busy = true);
    try {
      if (text.trim().isEmpty || isListPrefixOnly(text)) {
        await widget.onDelete(line);
      } else if (_styleDirty) {
        await widget.onRestyle(line, _buildRestyleSpec(line, text));
      } else {
        await widget.onCommit(
          line,
          text,
          maxWidthPt: maxWidthPt,
          dxPt: dxPt.abs() >= 0.5 ? dxPt : null,
        );
      }
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
          _dragDeltaPx = null;
          _customLeftPx = null;
          _customWidthPx = null;
          _resizing = false;
          _styleDirty = false;
        });
        widget.onSelectionChanged(null, '');
      }
    }
  }

  Future<void> _deleteCurrent() async {
    final line = _editing;
    if (line == null || _busy) return;
    setState(() => _busy = true);
    try {
      await widget.onDelete(line);
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
          _dragDeltaPx = null;
          _customLeftPx = null;
          _customWidthPx = null;
          _resizing = false;
          _styleDirty = false;
        });
        widget.onSelectionChanged(null, '');
      }
    }
  }

  Future<void> _commitMove(TextBlockDto line, Offset deltaPx) async {
    final f = widget.pxPerPt;
    final dxPt = deltaPx.dx / f;
    final dyPt = deltaPx.dy / f;
    if (dxPt.abs() < 0.25 && dyPt.abs() < 0.25) {
      setState(() => _dragDeltaPx = null);
      return;
    }
    setState(() => _busy = true);
    try {
      if (_styleDirty || _controller.text != line.text || _customWidthPx != null || _customLeftPx != null) {
        final text = _controller.text;
        if (text.trim().isEmpty || isListPrefixOnly(text)) {
          await widget.onDelete(line);
        } else {
          await widget.onRestyle(line, _buildRestyleSpec(line, text, dxPt: dxPt, dyPt: dyPt));
        }
      } else {
        await widget.onMove(line, dxPt, dyPt);
      }
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
          _dragDeltaPx = null;
          _customLeftPx = null;
          _customWidthPx = null;
          _resizing = false;
          _styleDirty = false;
        });
        widget.onSelectionChanged(null, '');
      }
    }
  }

  double _measureMaxLineWidthPx(String text, TextStyle style) {
    var maxW = 0.0;
    for (final part in text.split('\n')) {
      final tp = TextPainter(
        text: TextSpan(text: part.isEmpty ? ' ' : part, style: style),
        textDirection: TextDirection.ltr,
        maxLines: 1,
      )..layout();
      if (tp.width > maxW) maxW = tp.width;
    }
    return maxW;
  }

  Rect _rectOf(TextBlockDto l) {
    final f = widget.pxPerPt;
    return Rect.fromLTWH(l.rect.x * f, l.rect.y * f, l.rect.width * f, l.rect.height * f);
  }

  TextStyle _styleOf(TextBlockDto l) {
    var family = l.fontName;
    final dash = family.indexOf('-');
    if (dash > 0) family = family.substring(0, dash);
    family = family.replaceAll(RegExp(r'(MT|PS|PSMT)$'), '');
    final generic = switch (l.family) {
      1 => const ['Times New Roman', 'Liberation Serif', 'serif'],
      2 => const ['Courier New', 'Liberation Mono', 'monospace'],
      _ => const ['Arial', 'Liberation Sans', 'sans-serif'],
    };
    return TextStyle(
      fontFamily: family.isEmpty ? generic.first : family,
      fontFamilyFallback: generic,
      fontSize: l.fontSize * widget.pxPerPt,
      fontWeight: l.bold ? FontWeight.w700 : FontWeight.w400,
      fontStyle: l.italic ? FontStyle.italic : FontStyle.normal,
      color: Color(0xFF000000 | l.color),
      height: 1.0,
    );
  }

  @override
  Widget build(BuildContext context) {
    final lines = _lines;
    if (lines == null) return const SizedBox.expand();
    final editing = _editing;
    return LayoutBuilder(
      builder: (context, constraints) => Stack(
        clipBehavior: Clip.none,
        children: [
          for (var i = 0; i < lines.length; i++)
            if (editing == null || editing.index != lines[i].index) _box(lines[i], i),
          if (editing != null) ..._editorWidgets(context, editing, constraints.maxWidth, constraints.maxHeight),
        ],
      ),
    );
  }

  Widget _box(TextBlockDto line, int i) {
    final r = _rectOf(line).inflate(2);
    final hovered = _hover == i;
    return Positioned.fromRect(
      rect: r,
      child: MouseRegion(
        cursor: SystemMouseCursors.text,
        onEnter: (_) => setState(() => _hover = i),
        onExit: (_) {
          if (_hover == i) setState(() => _hover = null);
        },
        child: Tooltip(
          message: hovered
              ? 'Cliquer pour modifier ou déplacer · ${line.fontName} ${line.fontSize.toStringAsFixed(1)} pt'
              : '',
          waitDuration: const Duration(milliseconds: 900),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () => _start(line),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: hovered ? const Color(0xFF1473E6).withValues(alpha: 0.08) : null,
                border: Border.all(
                  color: hovered
                      ? const Color(0xFF1473E6)
                      : DawalColors.brand.withValues(alpha: 0.25),
                  width: hovered ? 1.5 : 1,
                ),
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _editorWidgets(BuildContext context, TextBlockDto line, double pageW, double pageH) {
    _lastPageW = pageW;
    const padH = 2.0;
    const padV = 1.0;
    const handleHit = 14.0;
    const handleHalf = handleHit / 2;
    const minBoxW = 36.0;

    final base = _rectOf(line);
    final delta = _dragDeltaPx ?? Offset.zero;
    final r = base.shift(delta);
    final s = widget.studio;

    final activeFontSizePt = _styleDirty ? s.fontSize : line.fontSize;
    final activeBold = _styleDirty ? s.bold : line.bold;
    final activeItalic = _styleDirty ? s.italic : line.italic;
    final activeUnderline = _styleDirty ? s.underline : line.underline;
    final activeStrike = _styleDirty ? s.strikethrough : line.strikethrough;
    final activeColor = _styleDirty ? s.textColor : line.color;
    final activeBg = _styleDirty ? s.textBgColor : line.backgroundColor;
    final activeAlignDto = _styleDirty ? s.textAlign : line.align;
    final activeCharSpacingPt = _styleDirty ? s.charSpacing : line.charSpacing;
    final multi = line.lineCount > 1 || _controller.text.contains('\n');
    final activeLineHeight = _styleDirty
        ? s.lineSpacing.clamp(0.95, 3.0)
        : (line.isDawalBox
            ? line.lineSpacing.clamp(0.95, 3.0)
            : (multi ? (line.leading / math.max(1.0, line.fontSize)).clamp(1.0, 2.2) : 1.18));

    final baseStyle = _styleOf(line);
    final deco = TextDecoration.combine([
      if (activeUnderline) TextDecoration.underline,
      if (activeStrike) TextDecoration.lineThrough,
    ]);
    final editStyle = baseStyle.copyWith(
      fontFamily: _styleDirty ? s.fontFamily : baseStyle.fontFamily,
      fontSize: activeFontSizePt * widget.pxPerPt,
      fontWeight: activeBold ? FontWeight.w700 : FontWeight.w400,
      fontStyle: activeItalic ? FontStyle.italic : FontStyle.normal,
      decoration: deco,
      letterSpacing: activeCharSpacingPt * widget.pxPerPt,
      color: Color(0xFF000000 | activeColor),
      height: activeLineHeight,
    );
    final strut = StrutStyle(fontSize: editStyle.fontSize, height: activeLineHeight, forceStrutHeight: true);
    final textAlign = switch (activeAlignDto) {
      TextAlignDto.left => TextAlign.left,
      TextAlignDto.center => TextAlign.center,
      TextAlignDto.right => TextAlign.right,
      TextAlignDto.justify => TextAlign.justify,
    };

    final unshiftedBaseLeft = (base.left - padH).clamp(0.0, math.max(0.0, pageW - minBoxW)).toDouble();
    final sizeGrow = (activeFontSizePt / math.max(6.0, line.fontSize)).clamp(1.0, 3.0);
    final isSingleLineDawal = line.isDawalBox && line.lineCount <= 1 && !_controller.text.contains('\n');
    final double defaultWidth = line.isDawalBox
        ? (isSingleLineDawal ? math.max(base.width + padH * 2, base.width * sizeGrow + padH * 2) : base.width + padH * 2)
        : (multi
            ? math.max(base.width * sizeGrow + padH * 2 + editStyle.fontSize! * 0.45, 90.0)
            : math.max(
                base.width * sizeGrow + padH * 2 + editStyle.fontSize! * 0.65,
                _measureMaxLineWidthPx(_controller.text, editStyle) + padH * 2 + editStyle.fontSize! * 0.9,
              ));
    final unshiftedLeft = (_customLeftPx ?? unshiftedBaseLeft).clamp(0.0, math.max(0.0, pageW - minBoxW)).toDouble();
    final maxAllowedW = math.max(minBoxW, pageW - unshiftedLeft + 8.0);
    final editorWidth = (_customWidthPx ?? defaultWidth).clamp(minBoxW, maxAllowedW).toDouble();
    _lastUnshiftedLeftPx = unshiftedLeft;
    _lastEditorWidthPx = editorWidth;

    final editorLeft = (unshiftedLeft + delta.dx).clamp(0.0, math.max(0.0, pageW - minBoxW)).toDouble();
    final toolbarLeft = editorLeft.clamp(4.0, math.max(4.0, pageW - 216.0)).toDouble();
    final toolbarTop = r.top >= 44 ? r.top - 40 : math.min(r.bottom + 8, math.max(4.0, pageH - 40.0));

    // Contraste automatique : si le bloc a un fond choisi on l'affiche en WYSIWYG,
    // sinon fond sombre si texte très clair (ex. blanc sur bandeau noir).
    final cr = (activeColor >> 16) & 0xFF;
    final cg = (activeColor >> 8) & 0xFF;
    final cb = activeColor & 0xFF;
    final textLum = 0.299 * cr + 0.587 * cg + 0.114 * cb;
    final isLightText = textLum > 175;
    final editorBg = activeBg != null
        ? Color(0xFF000000 | activeBg).withValues(alpha: _dragDeltaPx == null ? 0.98 : 0.85)
        : (isLightText
            ? const Color(0xFF14141A).withValues(alpha: _dragDeltaPx == null ? 0.98 : 0.85)
            : Colors.white.withValues(alpha: _dragDeltaPx == null ? 0.98 : 0.85));

    Widget sideHandle({required bool isLeft}) {
      return Tooltip(
        message: 'Glisser pour allonger ou rétrécir le cadre de texte',
        waitDuration: const Duration(milliseconds: 700),
        child: MouseRegion(
          cursor: SystemMouseCursors.resizeLeftRight,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onPanStart: (_) {
              setState(() {
                _resizing = true;
                _customLeftPx ??= unshiftedLeft;
                _customWidthPx ??= editorWidth;
              });
            },
            onPanUpdate: (d) {
              setState(() {
                final curLeft = _customLeftPx ?? unshiftedLeft;
                final curW = _customWidthPx ?? editorWidth;
                if (isLeft) {
                  final rightEdge = curLeft + curW;
                  final newLeft = (curLeft + d.delta.dx).clamp(0.0, rightEdge - minBoxW).toDouble();
                  _customLeftPx = newLeft;
                  _customWidthPx = rightEdge - newLeft;
                } else {
                  final newW = (curW + d.delta.dx).clamp(minBoxW, math.max(minBoxW, pageW - curLeft + 8.0)).toDouble();
                  _customWidthPx = newW;
                }
              });
            },
            onPanEnd: (_) {
              setState(() => _resizing = false);
              _focus.requestFocus();
            },
            onPanCancel: () {
              setState(() => _resizing = false);
            },
            child: Center(
              child: Container(
                width: 9,
                height: 9,
                decoration: BoxDecoration(
                  color: Colors.white,
                  shape: BoxShape.circle,
                  border: Border.all(color: const Color(0xFF1473E6), width: 1.6),
                  boxShadow: [
                    BoxShadow(
                      color: Colors.black.withValues(alpha: 0.22),
                      blurRadius: 2,
                      offset: const Offset(0, 1),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
    }

    return [
      Positioned(
        left: editorLeft - handleHalf,
        top: r.top - padV - 1,
        width: editorWidth + handleHit,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          onTapOutside: (_) {
            // Ne jamais fermer l'éditeur lors d'un clic dans un menu déroulant / PopupMenuButton
            // du panneau gauche (qui ouvre une route modale au-dessus du lecteur).
            if (ModalRoute.of(context)?.isCurrent != true) return;
            if (_editing != null && !_busy && _dragDeltaPx == null && !_resizing) {
              _commit();
            }
          },
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: handleHalf),
                child: CallbackShortcuts(
                  bindings: {
                    const SingleActivator(LogicalKeyboardKey.escape): _cancel,
                    const SingleActivator(LogicalKeyboardKey.enter, control: true): _commit,
                    const SingleActivator(LogicalKeyboardKey.numpadEnter, control: true): _commit,
                  },
                  child: Material(
                    color: editorBg,
                    elevation: 0,
                    shape: const RoundedRectangleBorder(
                      side: BorderSide(color: Color(0xFF1473E6), width: 1.35),
                    ),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: padH, vertical: padV),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Expanded(
                            child: TextField(
                              controller: _controller,
                              focusNode: _focus,
                              enabled: !_busy,
                              textAlign: textAlign,
                              style: editStyle,
                              strutStyle: strut,
                              minLines: line.lineCount,
                              maxLines: null,
                              inputFormatters: [
                                ListAutoContinueFormatter(bullet: s.bulletList, numbered: s.numberedList),
                              ],
                              keyboardType: TextInputType.multiline,
                              textInputAction: TextInputAction.newline,
                              cursorColor: isLightText ? Colors.white : const Color(0xFF1473E6),
                              cursorHeight: editStyle.fontSize! * 1.05,
                              decoration: const InputDecoration.collapsed(hintText: ''),
                            ),
                          ),
                          if (_busy)
                            const Padding(
                              padding: EdgeInsets.only(left: 4, top: 2),
                              child: SizedBox.square(
                                dimension: 12,
                                child: CircularProgressIndicator(strokeWidth: 1.5),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              // Poignée gauche du délimiteur de texte (style Adobe Acrobat Pro)
              Positioned(
                left: 0,
                top: 0,
                bottom: 0,
                width: handleHit,
                child: sideHandle(isLeft: true),
              ),
              // Poignée droite du délimiteur de texte (style Adobe Acrobat Pro)
              Positioned(
                right: 0,
                top: 0,
                bottom: 0,
                width: handleHit,
                child: sideHandle(isLeft: false),
              ),
            ],
          ),
        ),
      ),
      // Barre flottante d'actions sur le bloc sélectionné : Déplacer, Valider, Supprimer, Annuler
      Positioned(
        left: toolbarLeft,
        top: toolbarTop,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          child: Material(
            elevation: 4,
            borderRadius: BorderRadius.circular(8),
            color: DawalPalette.of(context).surface,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Tooltip(
                  message: 'Glisser pour déplacer ce texte (Alt = sans aimantation)',
                  child: MouseRegion(
                    cursor: SystemMouseCursors.move,
                    child: GestureDetector(
                      onPanStart: (_) {
                        _rawDragDeltaPx = Offset.zero;
                      },
                      onPanUpdate: (d) {
                        final raw = (_rawDragDeltaPx ?? Offset.zero) + d.delta;
                        _rawDragDeltaPx = raw;
                        final f = widget.pxPerPt;
                        final curW = (_lastEditorWidthPx - 4.0) / f;
                        final curX = (_lastUnshiftedLeftPx + 2.0) / f;
                        final candidatePt = Rect.fromLTWH(
                          curX + raw.dx / f,
                          line.rect.y + raw.dy / f,
                          math.max(12.0, curW),
                          math.max(12.0, line.rect.height),
                        );
                        final siblings = <Rect>[
                          ...widget.siblingRectsPt,
                          if (_lines != null)
                            for (final other in _lines!)
                              if (other.index != line.index)
                                Rect.fromLTWH(other.rect.x, other.rect.y, other.rect.width, other.rect.height),
                        ];
                        final snap = computeMagneticSnap(
                          movingPt: candidatePt,
                          pageWidthPt: widget.pageWidthPt,
                          pageHeightPt: widget.pageHeightPt,
                          margins: widget.studio.margins,
                          siblingRectsPt: siblings,
                          enabled: widget.studio.magneticSnap && !HardwareKeyboard.instance.isAltPressed,
                        );
                        widget.onSmartGuidesChanged?.call(snap.guides);
                        setState(() {
                          _dragDeltaPx = Offset(
                            (snap.rectPt.left - curX) * f,
                            (snap.rectPt.top - line.rect.y) * f,
                          );
                        });
                      },
                      onPanEnd: (_) {
                        final delta = _dragDeltaPx ?? Offset.zero;
                        _rawDragDeltaPx = null;
                        widget.onSmartGuidesChanged?.call(const []);
                        _commitMove(line, delta);
                      },
                      onPanCancel: () {
                        _rawDragDeltaPx = null;
                        widget.onSmartGuidesChanged?.call(const []);
                        setState(() => _dragDeltaPx = null);
                      },
                      child: const Padding(
                        padding: EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(LucideIcons.move, size: 15, color: Color(0xFF1473E6)),
                            SizedBox(width: 4),
                            Text('Déplacer', style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 2, height: 18, child: VerticalDivider(width: 1)),
                IconButton(
                  tooltip: 'Valider (Ctrl+Entrée ou clic hors cadre)',
                  visualDensity: VisualDensity.compact,
                  iconSize: 16,
                  color: const Color(0xFF16A34A),
                  onPressed: _busy ? null : _commit,
                  icon: const Icon(LucideIcons.check),
                ),
                IconButton(
                  tooltip: 'Supprimer ce texte',
                  visualDensity: VisualDensity.compact,
                  iconSize: 16,
                  color: DawalColors.brand,
                  onPressed: _busy ? null : _deleteCurrent,
                  icon: const Icon(LucideIcons.trash2),
                ),
                IconButton(
                  tooltip: 'Annuler (Échap)',
                  visualDensity: VisualDensity.compact,
                  iconSize: 16,
                  onPressed: _busy ? null : _cancel,
                  icon: const Icon(LucideIcons.x),
                ),
              ],
            ),
          ),
        ),
      ),
    ];
  }
}

/// Calque « Modifier » des images d'une page : clic pour sélectionner, glisser pour
/// déplacer, poignées d'angle pour redimensionner (proportions conservées, Maj pour les
/// libérer), Suppr pour supprimer. Correctif C3 dans Rust : l'image ne se masque plus
/// lorsqu'elle sort de son cadre d'origine !
class ImageEditLayer extends StatefulWidget {
  const ImageEditLayer({
    super.key,
    required this.images,
    required this.pageWidthPt,
    required this.pageHeightPt,
    required this.pxPerPt,
    required this.studio,
    required this.onTransform,
    required this.onReplace,
    this.siblingRectsPt = const [],
    this.onSmartGuidesChanged,
    this.onSelectionActive,
  });

  final List<PageImageDto> images;
  final double pageWidthPt;
  final double pageHeightPt;
  final double pxPerPt;
  final StudioState studio;
  final Future<void> Function(PageImageDto image, TextRectDto? target) onTransform;
  final Future<void> Function(PageImageDto image) onReplace;
  final List<Rect> siblingRectsPt;
  final ValueChanged<List<SmartGuideLine>>? onSmartGuidesChanged;

  /// Notifie le parent lorsqu'une image est sélectionnée (pour l'élever au-dessus du texte — correctif H9).
  final ValueChanged<bool>? onSelectionActive;

  @override
  State<ImageEditLayer> createState() => _ImageEditLayerState();
}

class _ImageEditLayerState extends State<ImageEditLayer> {
  int? _selected;
  Rect? _rawDraft;
  Rect? _draft;
  (String, TextRectDto)? _moved;
  final _focus = FocusNode();

  void _setSelected(int? placement) {
    final wasActive = _selected != null;
    final nowActive = placement != null;
    setState(() => _selected = placement);
    if (wasActive != nowActive) {
      widget.onSelectionActive?.call(nowActive);
    }
  }

  @override
  void didUpdateWidget(covariant ImageEditLayer old) {
    super.didUpdateWidget(old);
    if (old.images != widget.images) {
      _draft = null;
      final moved = _moved;
      if (moved != null) {
        for (final im in widget.images) {
          if (im.name == moved.$1 &&
              (im.rect.x - moved.$2.x).abs() < 1.0 &&
              (im.rect.y - moved.$2.y).abs() < 1.0) {
            _selected = im.placement;
          }
        }
        _moved = null;
      }
      if (!widget.images.any((i) => i.placement == _selected)) {
        if (_selected != null) {
          _selected = null;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted) widget.onSelectionActive?.call(false);
          });
        }
      }
    }
  }

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  Rect _rectOf(PageImageDto im) {
    final f = widget.pxPerPt;
    return Rect.fromLTWH(im.rect.x * f, im.rect.y * f, im.rect.width * f, im.rect.height * f);
  }

  PageImageDto? get _current {
    for (final im in widget.images) {
      if (im.placement == _selected) return im;
    }
    return null;
  }

  Future<void> _commit(PageImageDto im, Rect r) async {
    final f = widget.pxPerPt;
    final old = _rectOf(im);
    if ((r.left - old.left).abs() < 0.5 &&
        (r.top - old.top).abs() < 0.5 &&
        (r.width - old.width).abs() < 0.5 &&
        (r.height - old.height).abs() < 0.5) {
      setState(() => _draft = null);
      return;
    }
    final target = TextRectDto(x: r.left / f, y: r.top / f, width: r.width / f, height: r.height / f);
    _moved = (im.name, target);
    await widget.onTransform(im, target);
    if (mounted) setState(() => _draft = null);
  }

  Future<void> _delete() async {
    final im = _current;
    if (im == null) return;
    _setSelected(null);
    await widget.onTransform(im, null);
  }

  @override
  Widget build(BuildContext context) {
    final images = widget.images.where((i) => i.coverage < 0.85).toList();
    if (images.isEmpty) return const SizedBox.shrink();
    final current = _current;
    return TapRegion(
      onTapOutside: (_) {
        if (_selected != null) _setSelected(null);
      },
      child: CallbackShortcuts(
        bindings: {
          const SingleActivator(LogicalKeyboardKey.delete): _delete,
          const SingleActivator(LogicalKeyboardKey.backspace): _delete,
          const SingleActivator(LogicalKeyboardKey.escape): () => _setSelected(null),
        },
        child: Focus(
          focusNode: _focus,
          child: LayoutBuilder(
            builder: (context, constraints) => Stack(
              clipBehavior: Clip.none,
              children: [
                for (final im in images)
                  if (im.placement != _selected) _idle(im),
                if (current != null) ..._selectedWidgets(current, constraints.maxWidth),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _idle(PageImageDto im) {
    return Positioned.fromRect(
      rect: _rectOf(im),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Tooltip(
          message: 'Image ${im.pixelWidth}×${im.pixelHeight} px · cliquer pour déplacer ou redimensionner',
          waitDuration: const Duration(milliseconds: 900),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () {
              _setSelected(im.placement);
              _focus.requestFocus();
            },
            child: DecoratedBox(
              decoration: BoxDecoration(
                border: Border.all(color: DawalColors.brand.withValues(alpha: 0.35)),
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _selectedWidgets(PageImageDto im, double pageW) {
    final base = _rectOf(im);
    final r = _draft ?? base;
    const handle = 10.0;
    final toolbarTop = r.top >= 44 ? r.top - 40 : r.bottom + 8;
    final toolbarLeft = r.left.clamp(4.0, math.max(4.0, pageW - 148.0)).toDouble();

    Widget corner(Alignment a) {
      return Positioned(
        left: (a.x < 0 ? r.left : r.right) - handle / 2,
        top: (a.y < 0 ? r.top : r.bottom) - handle / 2,
        width: handle,
        height: handle,
        child: MouseRegion(
          cursor: a.x == a.y ? SystemMouseCursors.resizeUpLeftDownRight : SystemMouseCursors.resizeUpRightDownLeft,
          child: GestureDetector(
            onPanUpdate: (d) {
              final cur = _draft ?? base;
              final fixed = Offset(a.x < 0 ? cur.right : cur.left, a.y < 0 ? cur.bottom : cur.top);
              final moving = Offset(a.x < 0 ? cur.left : cur.right, a.y < 0 ? cur.top : cur.bottom) + d.delta;
              var w = (moving.dx - fixed.dx).abs().clamp(8.0, double.infinity).toDouble();
              var h = (moving.dy - fixed.dy).abs().clamp(8.0, double.infinity).toDouble();
              if (!HardwareKeyboard.instance.isShiftPressed && base.height > 0.1 && base.width > 0.1) {
                final ratio = base.width / base.height;
                if (w / h > ratio) {
                  h = w / ratio;
                } else {
                  w = h * ratio;
                }
              }
              final left = a.x < 0 ? fixed.dx - w : fixed.dx;
              final top = a.y < 0 ? fixed.dy - h : fixed.dy;
              setState(() => _draft = Rect.fromLTWH(left, top, w, h));
            },
            onPanEnd: (_) => _commit(im, _draft ?? base),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: Colors.white,
                border: Border.all(color: const Color(0xFF1473E6), width: 1.5),
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),
        ),
      );
    }

    return [
      Positioned.fromRect(
        rect: r,
        child: MouseRegion(
          cursor: SystemMouseCursors.move,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onPanStart: (_) => _rawDraft = _draft ?? base,
            onPanUpdate: (d) {
              final raw = (_rawDraft ?? base).shift(d.delta);
              _rawDraft = raw;
              final f = widget.pxPerPt;
              final candPt = Rect.fromLTWH(raw.left / f, raw.top / f, raw.width / f, raw.height / f);
              final siblings = <Rect>[
                ...widget.siblingRectsPt,
                for (final other in widget.images)
                  if (other.placement != im.placement && other.coverage < 0.85)
                    Rect.fromLTWH(other.rect.x, other.rect.y, other.rect.width, other.rect.height),
              ];
              final snap = computeMagneticSnap(
                movingPt: candPt,
                pageWidthPt: widget.pageWidthPt,
                pageHeightPt: widget.pageHeightPt,
                margins: widget.studio.margins,
                siblingRectsPt: siblings,
                enabled: widget.studio.magneticSnap && !HardwareKeyboard.instance.isAltPressed,
              );
              widget.onSmartGuidesChanged?.call(snap.guides);
              setState(() {
                _draft = Rect.fromLTWH(
                  snap.rectPt.left * f,
                  snap.rectPt.top * f,
                  snap.rectPt.width * f,
                  snap.rectPt.height * f,
                );
              });
            },
            onPanEnd: (_) {
              _rawDraft = null;
              widget.onSmartGuidesChanged?.call(const []);
              _commit(im, _draft ?? base);
            },
            onPanCancel: () {
              _rawDraft = null;
              widget.onSmartGuidesChanged?.call(const []);
              setState(() => _draft = null);
            },
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: _draft == null ? null : const Color(0xFF1473E6).withValues(alpha: 0.12),
                border: Border.all(color: const Color(0xFF1473E6), width: 1.8),
              ),
            ),
          ),
        ),
      ),
      for (final a in const [Alignment.topLeft, Alignment.topRight, Alignment.bottomLeft, Alignment.bottomRight])
        corner(a),
      Positioned(
        left: toolbarLeft,
        top: toolbarTop,
        child: Material(
          elevation: 4,
          borderRadius: BorderRadius.circular(8),
          color: DawalPalette.of(context).surface,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              IconButton(
                tooltip: 'Remplacer l\'image…',
                visualDensity: VisualDensity.compact,
                iconSize: 18,
                onPressed: () => widget.onReplace(im),
                icon: const Icon(LucideIcons.imageUp),
              ),
              IconButton(
                tooltip: 'Supprimer l\'image (Suppr)',
                visualDensity: VisualDensity.compact,
                iconSize: 18,
                color: DawalColors.brand,
                onPressed: _delete,
                icon: const Icon(LucideIcons.trash2),
              ),
              IconButton(
                tooltip: 'Désélectionner (Échap)',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                onPressed: () => _setSelected(null),
                icon: const Icon(LucideIcons.x),
              ),
            ],
          ),
        ),
      ),
    ];
  }
}

/// Calque « Modifier » des annotations graphiques et tableaux ajoutés dans Dawal (`/DawalObj`) :
/// clic pour sélectionner, glisser pour déplacer, Suppr / poubelle pour supprimer.
class AnnotationEditLayer extends StatefulWidget {
  const AnnotationEditLayer({
    super.key,
    required this.annotations,
    required this.pageWidthPt,
    required this.pageHeightPt,
    required this.pxPerPt,
    required this.studio,
    required this.selectedIndex,
    required this.onSelectIndex,
    required this.onMove,
    required this.onDelete,
    this.onEditTable,
    this.siblingRectsPt = const [],
    this.onSmartGuidesChanged,
  });

  final List<PageAnnotationDto> annotations;
  final double pageWidthPt;
  final double pageHeightPt;
  final double pxPerPt;
  final StudioState studio;
  final int? selectedIndex;
  final ValueChanged<int?> onSelectIndex;
  final Future<void> Function(PageAnnotationDto annot, double dxPt, double dyPt) onMove;
  final Future<void> Function(PageAnnotationDto annot) onDelete;
  final Future<void> Function(PageAnnotationDto annot)? onEditTable;
  final List<Rect> siblingRectsPt;
  final ValueChanged<List<SmartGuideLine>>? onSmartGuidesChanged;

  @override
  State<AnnotationEditLayer> createState() => _AnnotationEditLayerState();
}

String annotationKindLabel(String kind) => switch (kind) {
      'highlight' => 'Surlignage',
      'underline' => 'Soulignement',
      'strikethrough' => 'Barré',
      'rectangle' => 'Rectangle',
      'ellipse' => 'Cercle / Ellipse',
      'line' => 'Ligne',
      'arrow' => 'Flèche',
      'freehand' => 'Dessin / Signature',
      'table' => 'Tableau',
      _ => 'Annotation',
    };

class _AnnotationEditLayerState extends State<AnnotationEditLayer> {
  int? _hover;
  Offset? _rawDragDeltaPx;
  Offset? _dragDeltaPx;
  final _focus = FocusNode();

  @override
  void didUpdateWidget(covariant AnnotationEditLayer old) {
    super.didUpdateWidget(old);
    if (old.annotations != widget.annotations) {
      _dragDeltaPx = null;
      if (widget.selectedIndex != null && !widget.annotations.any((a) => a.index == widget.selectedIndex)) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) widget.onSelectIndex(null);
        });
      }
    }
    if (old.selectedIndex != widget.selectedIndex && widget.selectedIndex != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _focus.requestFocus();
      });
    }
  }

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  Rect _rectOf(PageAnnotationDto a) {
    final f = widget.pxPerPt;
    return Rect.fromLTWH(a.rect.x * f, a.rect.y * f, math.max(12.0, a.rect.width * f), math.max(12.0, a.rect.height * f));
  }

  PageAnnotationDto? get _current {
    final sel = widget.selectedIndex;
    if (sel == null) return null;
    for (final a in widget.annotations) {
      if (a.index == sel) return a;
    }
    return null;
  }

  Future<void> _commitMove(PageAnnotationDto a, Offset deltaPx) async {
    final dxPt = deltaPx.dx / widget.pxPerPt;
    final dyPt = deltaPx.dy / widget.pxPerPt;
    if (dxPt.abs() < 0.25 && dyPt.abs() < 0.25) {
      setState(() => _dragDeltaPx = null);
      return;
    }
    await widget.onMove(a, dxPt, dyPt);
    if (mounted) setState(() => _dragDeltaPx = null);
  }

  Future<void> _delete() async {
    final a = _current;
    if (a == null) return;
    widget.onSelectIndex(null);
    await widget.onDelete(a);
  }

  @override
  Widget build(BuildContext context) {
    if (widget.annotations.isEmpty) return const SizedBox.shrink();
    final current = _current;
    return TapRegion(
      groupId: dawalTextEditTapGroup,
      onTapOutside: (_) {
        if (ModalRoute.of(context)?.isCurrent != true) return;
        if (widget.selectedIndex != null) widget.onSelectIndex(null);
      },
      child: CallbackShortcuts(
        bindings: {
          const SingleActivator(LogicalKeyboardKey.delete): _delete,
          const SingleActivator(LogicalKeyboardKey.backspace): _delete,
          const SingleActivator(LogicalKeyboardKey.escape): () => widget.onSelectIndex(null),
        },
        child: Focus(
          focusNode: _focus,
          child: LayoutBuilder(
            builder: (context, constraints) => Stack(
              clipBehavior: Clip.none,
              children: [
                for (final a in widget.annotations)
                  if (a.index != widget.selectedIndex) _idle(a),
                if (current != null) ..._selectedWidgets(current, constraints.maxWidth),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _idle(PageAnnotationDto a) {
    final hovered = _hover == a.index;
    return Positioned.fromRect(
      rect: _rectOf(a).inflate(2),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = a.index),
        onExit: (_) {
          if (_hover == a.index) setState(() => _hover = null);
        },
        child: Tooltip(
          message: a.kind == 'table'
              ? 'Tableau · cliquer pour déplacer/supprimer · double-cliquer pour modifier'
              : '${annotationKindLabel(a.kind)} · cliquer pour déplacer ou supprimer',
          waitDuration: const Duration(milliseconds: 800),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () {
              widget.onSelectIndex(a.index);
              _focus.requestFocus();
            },
            onDoubleTap: a.kind == 'table' && widget.onEditTable != null
                ? () {
                    widget.onSelectIndex(a.index);
                    widget.onEditTable!(a);
                  }
                : null,
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: hovered ? const Color(0xFF1473E6).withValues(alpha: 0.08) : null,
                border: Border.all(
                  color: hovered ? const Color(0xFF1473E6) : Colors.transparent,
                  width: 1.4,
                ),
                borderRadius: BorderRadius.circular(3),
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _selectedWidgets(PageAnnotationDto a, double pageW) {
    final base = _rectOf(a);
    final r = base.shift(_dragDeltaPx ?? Offset.zero);
    final toolbarTop = r.top >= 44 ? r.top - 40 : r.bottom + 8;
    final toolbarLeft = r.left.clamp(4.0, math.max(4.0, pageW - 240.0)).toDouble();

    return [
      Positioned.fromRect(
        rect: r.inflate(2),
        child: MouseRegion(
          cursor: SystemMouseCursors.move,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: a.kind == 'table' && widget.onEditTable != null ? () => widget.onEditTable!(a) : null,
            onPanStart: (_) => _rawDragDeltaPx = Offset.zero,
            onPanUpdate: (d) {
              final raw = (_rawDragDeltaPx ?? Offset.zero) + d.delta;
              _rawDragDeltaPx = raw;
              final f = widget.pxPerPt;
              final candPt = Rect.fromLTWH(
                a.rect.x + raw.dx / f,
                a.rect.y + raw.dy / f,
                math.max(12.0, a.rect.width),
                math.max(12.0, a.rect.height),
              );
              final siblings = <Rect>[
                ...widget.siblingRectsPt,
                for (final other in widget.annotations)
                  if (other.index != a.index)
                    Rect.fromLTWH(other.rect.x, other.rect.y, other.rect.width, other.rect.height),
              ];
              final snap = computeMagneticSnap(
                movingPt: candPt,
                pageWidthPt: widget.pageWidthPt,
                pageHeightPt: widget.pageHeightPt,
                margins: widget.studio.margins,
                siblingRectsPt: siblings,
                enabled: widget.studio.magneticSnap && !HardwareKeyboard.instance.isAltPressed,
              );
              widget.onSmartGuidesChanged?.call(snap.guides);
              setState(() {
                _dragDeltaPx = Offset((snap.rectPt.left - a.rect.x) * f, (snap.rectPt.top - a.rect.y) * f);
              });
            },
            onPanEnd: (_) {
              final delta = _dragDeltaPx ?? Offset.zero;
              _rawDragDeltaPx = null;
              widget.onSmartGuidesChanged?.call(const []);
              _commitMove(a, delta);
            },
            onPanCancel: () {
              _rawDragDeltaPx = null;
              widget.onSmartGuidesChanged?.call(const []);
              setState(() => _dragDeltaPx = null);
            },
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: const Color(0xFF1473E6).withValues(alpha: _dragDeltaPx == null ? 0.07 : 0.14),
                border: Border.all(color: const Color(0xFF1473E6), width: 1.8),
                borderRadius: BorderRadius.circular(3),
              ),
            ),
          ),
        ),
      ),
      Positioned(
        left: toolbarLeft,
        top: toolbarTop,
        child: Material(
          elevation: 4,
          borderRadius: BorderRadius.circular(8),
          color: DawalPalette.of(context).surface,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const Icon(LucideIcons.move, size: 14, color: Color(0xFF1473E6)),
                    const SizedBox(width: 5),
                    Text(annotationKindLabel(a.kind), style: const TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
                  ],
                ),
              ),
              const SizedBox(width: 2, height: 18, child: VerticalDivider(width: 1)),
              if (a.kind == 'table' && widget.onEditTable != null)
                IconButton(
                  tooltip: 'Modifier ce tableau (remplacer en place)',
                  visualDensity: VisualDensity.compact,
                  iconSize: 16,
                  color: const Color(0xFF1473E6),
                  onPressed: () => widget.onEditTable!(a),
                  icon: const Icon(LucideIcons.pencil),
                ),
              IconButton(
                tooltip: 'Supprimer (Suppr)',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                color: DawalColors.brand,
                onPressed: _delete,
                icon: const Icon(LucideIcons.trash2),
              ),
              IconButton(
                tooltip: 'Désélectionner (Échap)',
                visualDensity: VisualDensity.compact,
                iconSize: 16,
                onPressed: () => widget.onSelectIndex(null),
                icon: const Icon(LucideIcons.x),
              ),
            ],
          ),
        ),
      ),
    ];
  }
}

/// Poignées discrètes d'angle au-dessus du texte permettant de sélectionner un surlignage,
/// un soulignement, un trait barré ou une forme posés sur du texte sans bloquer l'édition du texte.
class AnnotationCornerHandlesLayer extends StatelessWidget {
  const AnnotationCornerHandlesLayer({
    super.key,
    required this.annotations,
    required this.pxPerPt,
    required this.selectedIndex,
    required this.onSelect,
  });

  final List<PageAnnotationDto> annotations;
  final double pxPerPt;
  final int? selectedIndex;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    if (annotations.isEmpty) return const SizedBox.shrink();
    return Stack(
      clipBehavior: Clip.none,
      children: [
        for (final a in annotations)
          if (a.index != selectedIndex)
            Positioned(
              left: math.max(0.0, (a.rect.x + a.rect.width) * pxPerPt - 6.0),
              top: math.max(0.0, a.rect.y * pxPerPt - 8.0),
              width: 16,
              height: 16,
              child: Tooltip(
                message: 'Sélectionner ${annotationKindLabel(a.kind).toLowerCase()} (déplacer / supprimer)',
                waitDuration: const Duration(milliseconds: 500),
                child: MouseRegion(
                  cursor: SystemMouseCursors.click,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTap: () => onSelect(a.index),
                    child: Center(
                      child: Container(
                        width: 12,
                        height: 12,
                        decoration: BoxDecoration(
                          color: const Color(0xFF1473E6).withValues(alpha: 0.88),
                          shape: BoxShape.circle,
                          border: Border.all(color: Colors.white, width: 1.5),
                          boxShadow: [
                            BoxShadow(
                              color: Colors.black.withValues(alpha: 0.2),
                              blurRadius: 2,
                              offset: const Offset(0, 1),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
      ],
    );
  }
}
