import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'page_guides_layer.dart';
import 'rich_text_controller.dart';
import 'studio_models.dart';
import 'studio_panel.dart';

/// Calque interactif posé sur chaque page PDF pour l'ajout de nouveaux éléments
/// (texte riche WYSIWYG avec formatage partiel, surlignage, soulignement, barré, pinceau,
/// formes, tableau, signature, image).
class StudioCanvasLayer extends StatefulWidget {
  const StudioCanvasLayer({
    super.key,
    required this.page,
    required this.pageWidthPt,
    required this.pageHeightPt,
    required this.pxPerPt,
    required this.revision,
    this.formatCommand,
    required this.activeTool,
    required this.studio,
    required this.onAddTextBox,
    required this.onAddShape,
    required this.onAddTable,
    required this.onPlaceSignature,
    required this.onPlaceImage,
    required this.onNeedTable,
    required this.onNeedSignature,
    required this.onNeedImage,
    this.onTextDraftActiveChanged,
    this.onActiveStyleChanged,
    this.siblingRectsPt = const [],
    this.onSmartGuidesChanged,
    this.onCancelFocus,
  });

  final int page;
  final double pageWidthPt;
  final double pageHeightPt;
  final double pxPerPt;
  final int revision;
  final TextFormatCommand? formatCommand;
  final StudioTool activeTool;
  final StudioState studio;

  final Future<void> Function(RichTextBoxDto spec) onAddTextBox;
  final Future<void> Function(ShapeSpecDto spec) onAddShape;
  final Future<void> Function(TableSpecDto spec) onAddTable;
  final Future<void> Function(int page, TextRectDto rect, SavedSignature sig) onPlaceSignature;
  final Future<void> Function(int page, TextRectDto rect, String imagePath) onPlaceImage;

  final VoidCallback onNeedTable;
  final VoidCallback onNeedSignature;
  final VoidCallback onNeedImage;
  final ValueChanged<bool>? onTextDraftActiveChanged;
  final void Function(
    RichSpanStyle activeStyle,
    int selectedCharCount,
    int? blockBg,
    TextAlignDto align,
    double lineSpacing,
  )? onActiveStyleChanged;
  final List<Rect> siblingRectsPt;
  final ValueChanged<List<SmartGuideLine>>? onSmartGuidesChanged;
  final VoidCallback? onCancelFocus;

  @override
  State<StudioCanvasLayer> createState() => _StudioCanvasLayerState();
}

class _StudioCanvasLayerState extends State<StudioCanvasLayer> {
  Offset? _dragStart;
  Offset? _dragCurrent;
  List<Offset>? _freehandPoints;

  /// Boîte de texte WYSIWYG en cours de saisie (coordonnées exactes en points PDF).
  Rect? _textBoxPt;
  Offset? _rawDragPosPt;
  late RichSpanTextController _textCtrl;
  UndoHistoryController _undoCtrl = UndoHistoryController();
  final _textFocus = FocusNode();
  bool _submitting = false;
  int? _draftBlockBg;
  TextAlignDto _draftAlign = TextAlignDto.left;
  double _draftLineSpacing = 1.32;
  int _lastHandledFormatRev = -1;
  int _lastSelectedChars = -1;
  RichSpanStyle? _lastReportedStyle;

  @override
  void initState() {
    super.initState();
    _textCtrl = RichSpanTextController(
      initialStyle: _styleFromStudio(),
      pxPerPt: widget.pxPerPt,
      lineHeight: widget.studio.lineSpacing,
    );
    _textCtrl.addListener(_onTextChanged);
    _lastHandledFormatRev = widget.formatCommand?.revision ?? -1;
  }

  RichSpanStyle _styleFromStudio() => RichSpanStyle(
        fontFamily: widget.studio.fontFamily,
        fontSize: widget.studio.fontSize,
        bold: widget.studio.bold,
        italic: widget.studio.italic,
        underline: widget.studio.underline,
        strikethrough: widget.studio.strikethrough,
        color: widget.studio.textColor,
        backgroundColor: null,
        charSpacing: widget.studio.charSpacing,
      );

  @override
  void didUpdateWidget(covariant StudioCanvasLayer old) {
    super.didUpdateWidget(old);
    if (old.pxPerPt != widget.pxPerPt) {
      _textCtrl.pxPerPt = widget.pxPerPt;
    }
    if (old.revision != widget.revision && _textBoxPt != null) {
      _textBoxPt = null;
      _textCtrl.clear();
      _lastSelectedChars = -1;
      _lastReportedStyle = null;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.onTextDraftActiveChanged?.call(false);
      });
      return;
    }
    if (old.activeTool != widget.activeTool && widget.activeTool != StudioTool.addText && _textBoxPt != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || _textBoxPt == null) return;
        if (!isListPrefixOnly(_textCtrl.text)) {
          _commitTextBox();
        } else {
          _cancelTextBox();
        }
      });
      return;
    }
    if (widget.formatCommand != null &&
        widget.formatCommand!.revision != _lastHandledFormatRev &&
        _textBoxPt != null) {
      _lastHandledFormatRev = widget.formatCommand!.revision;
      final action = widget.formatCommand!.action;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _textBoxPt != null) _applyFormatAction(action);
      });
    } else if (widget.formatCommand != null) {
      _lastHandledFormatRev = widget.formatCommand!.revision;
    }
  }

  @override
  void dispose() {
    _textCtrl.removeListener(_onTextChanged);
    _undoCtrl.dispose();
    _textCtrl.dispose();
    _textFocus.dispose();
    super.dispose();
  }

  void _onTextChanged() {
    if (_textBoxPt == null) return;
    final selCount = _textCtrl.selectedLength;
    final active = _textCtrl.activeStyle;
    if (selCount != _lastSelectedChars || active != _lastReportedStyle) {
      _lastSelectedChars = selCount;
      _lastReportedStyle = active;
      widget.onActiveStyleChanged?.call(active, selCount, _draftBlockBg, _draftAlign, _draftLineSpacing);
    }
  }

  void _applyFormatAction(TextFormatAction action) {
    if (_textBoxPt == null) return;
    switch (action) {
      case SetFontFamilyAction(:final family):
        _textCtrl.applyStyle((s) => s.copyWith(fontFamily: family), applyToAllWhenCollapsed: true);
      case SetFontSizeAction(:final size):
        _textCtrl.applyStyle((s) => s.copyWith(fontSize: size), applyToAllWhenCollapsed: true);
      case SetBoldAction(:final value):
        _textCtrl.applyStyle((s) => s.copyWith(bold: value), applyToAllWhenCollapsed: true);
      case SetItalicAction(:final value):
        _textCtrl.applyStyle((s) => s.copyWith(italic: value), applyToAllWhenCollapsed: true);
      case SetUnderlineAction(:final value):
        _textCtrl.applyStyle((s) => s.copyWith(underline: value), applyToAllWhenCollapsed: true);
      case SetStrikethroughAction(:final value):
        _textCtrl.applyStyle((s) => s.copyWith(strikethrough: value), applyToAllWhenCollapsed: true);
      case SetTextColorAction(:final color):
        _textCtrl.applyStyle((s) => s.copyWith(color: color), applyToAllWhenCollapsed: true);
      case SetCharSpacingAction(:final spacing):
        _textCtrl.applyStyle((s) => s.copyWith(charSpacing: spacing), applyToAllWhenCollapsed: true);
      case SetBackgroundColorAction(:final color):
        if (_textCtrl.hasNonEmptySelection) {
          _textCtrl.applyStyle(
            (s) => color == null ? s.copyWith(clearBackgroundColor: true) : s.copyWith(backgroundColor: color),
            applyToAllWhenCollapsed: false,
          );
        } else {
          setState(() => _draftBlockBg = color);
        }
      case SetTextAlignAction(:final align):
        setState(() => _draftAlign = align);
      case SetLineSpacingAction(:final spacing):
        setState(() {
          _draftLineSpacing = spacing.clamp(0.85, 3.5);
          _textCtrl.lineHeight = _draftLineSpacing;
        });
      case SetListModeAction(:final bullet, :final numbered):
        _textCtrl.applyListTransform(
          (raw) => applyListFormatting(raw, bullet: bullet, numbered: numbered, stripIfOff: true),
        );
      case ApplyTextPresetAction(:final size, :final bold, :final lineSpacing):
        final hasSel = _textCtrl.hasNonEmptySelection;
        _textCtrl.applyStyle(
          (s) => s.copyWith(fontSize: size, bold: bold, italic: false),
          applyToAllWhenCollapsed: !hasSel && _textCtrl.text.isNotEmpty,
        );
        if (!hasSel) {
          setState(() {
            _draftLineSpacing = lineSpacing.clamp(0.85, 3.5);
            _textCtrl.lineHeight = _draftLineSpacing;
          });
        }
    }
    _lastSelectedChars = _textCtrl.selectedLength;
    _lastReportedStyle = _textCtrl.activeStyle;
    widget.onActiveStyleChanged?.call(
      _textCtrl.activeStyle,
      _textCtrl.selectedLength,
      _draftBlockBg,
      _draftAlign,
      _draftLineSpacing,
    );
    setState(() {});
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _textBoxPt != null) _textFocus.requestFocus();
    });
  }

  double get _f => widget.pxPerPt;

  Offset _clampPx(Offset p) => Offset(
        p.dx.clamp(0.0, math.max(1.0, widget.pageWidthPt * _f)).toDouble(),
        p.dy.clamp(0.0, math.max(1.0, widget.pageHeightPt * _f)).toDouble(),
      );

  MouseCursor get _cursor => switch (widget.activeTool) {
        StudioTool.selectEdit => SystemMouseCursors.basic,
        StudioTool.addText => SystemMouseCursors.text,
        StudioTool.highlight ||
        StudioTool.underline ||
        StudioTool.strikethrough ||
        StudioTool.draw ||
        StudioTool.rectangle ||
        StudioTool.ellipse ||
        StudioTool.line ||
        StudioTool.arrow =>
          SystemMouseCursors.precise,
        StudioTool.table || StudioTool.signature || StudioTool.addImage => SystemMouseCursors.copy,
      };

  void _openTextBoxAt(Offset localPx, {double? widthPx}) {
    final p = _clampPx(localPx);
    final xPt = (p.dx / _f).clamp(8.0, math.max(8.0, widget.pageWidthPt - 80.0)).toDouble();
    final yPt = (p.dy / _f).clamp(8.0, math.max(8.0, widget.pageHeightPt - 30.0)).toDouble();
    final wPt = widthPx != null
        ? (widthPx / _f).clamp(80.0, math.max(80.0, widget.pageWidthPt - xPt - 8.0)).toDouble()
        : math.min(280.0, math.max(80.0, widget.pageWidthPt - xPt - 12.0));
    final initialStyle = _styleFromStudio();
    final initialPrefix = widget.studio.bulletList
        ? '• '
        : widget.studio.numberedList
            ? '1. '
            : '';
    _undoCtrl.dispose();
    _undoCtrl = UndoHistoryController();
    _draftBlockBg = widget.studio.textBgColor;
    _draftAlign = widget.studio.textAlign;
    _draftLineSpacing = widget.studio.lineSpacing;
    _textCtrl.pxPerPt = _f;
    _textCtrl.lineHeight = _draftLineSpacing;
    _textCtrl.resetWithSpans(
      spans: initialPrefix.isEmpty ? const [] : [RichSpanRun(text: initialPrefix, style: initialStyle)],
      defaultStyle: initialStyle,
      initialSelection: TextSelection.collapsed(offset: initialPrefix.length),
    );
    _lastSelectedChars = 0;
    _lastReportedStyle = initialStyle;
    setState(() {
      _textBoxPt = Rect.fromLTWH(xPt, yPt, wPt, widget.studio.fontSize * 1.6);
    });
    widget.onTextDraftActiveChanged?.call(true);
    widget.onActiveStyleChanged?.call(initialStyle, 0, _draftBlockBg, _draftAlign, _draftLineSpacing);
    WidgetsBinding.instance.addPostFrameCallback((_) => _textFocus.requestFocus());
  }

  void _cancelTextBox() {
    setState(() {
      _textBoxPt = null;
      _textCtrl.clear();
      _lastSelectedChars = -1;
      _lastReportedStyle = null;
    });
    widget.onTextDraftActiveChanged?.call(false);
    widget.onCancelFocus?.call();
  }

  Future<void> _copyRichToClipboard() async {
    if (_textCtrl.hasNonEmptySelection) {
      final (s, e) = _textCtrl.normalizedSelection;
      final selectedText = _textCtrl.text.substring(s, e);
      DawalRichClipboard.storeSelection(selectedText, _textCtrl.sliceRange(s, e));
      await Clipboard.setData(ClipboardData(text: selectedText));
    } else if (_textCtrl.text.isNotEmpty) {
      DawalRichClipboard.storeSelection(_textCtrl.text, _textCtrl.spans);
      await Clipboard.setData(ClipboardData(text: _textCtrl.text));
    }
  }

  Future<void> _cutRichToClipboard() async {
    if (_textBoxPt == null || !_textCtrl.hasNonEmptySelection) return;
    final (s, e) = _textCtrl.normalizedSelection;
    final selectedText = _textCtrl.text.substring(s, e);
    DawalRichClipboard.storeSelection(selectedText, _textCtrl.sliceRange(s, e));
    await Clipboard.setData(ClipboardData(text: selectedText));
    if (!mounted || _textBoxPt == null) return;
    _textCtrl.deleteSelection();
  }

  Future<void> _pasteFromClipboard() async {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final raw = data?.text;
    if (raw == null || raw.isEmpty || !mounted || _textBoxPt == null) return;
    final normalized = raw.replaceAll('\r\n', '\n').replaceAll('\r', '\n');
    if (DawalRichClipboard.plainText == normalized &&
        DawalRichClipboard.spans != null &&
        DawalRichClipboard.spans!.isNotEmpty) {
      _textCtrl.pasteRichSpans(DawalRichClipboard.spans!);
    } else {
      final (s, e) = _textCtrl.selection.isValid
          ? _textCtrl.normalizedSelection
          : (_textCtrl.text.length, _textCtrl.text.length);
      final next = '${_textCtrl.text.substring(0, s)}$normalized${_textCtrl.text.substring(e)}';
      _textCtrl.value = TextEditingValue(
        text: next,
        selection: TextSelection.collapsed(offset: s + normalized.length),
      );
    }
  }

  Future<void> _commitTextBox() async {
    final box = _textBoxPt;
    if (box == null || _submitting) return;
    if (isListPrefixOnly(_textCtrl.text)) {
      _cancelTextBox();
      return;
    }
    final formatted = _textCtrl.text;
    if (formatted.trim().isEmpty) {
      _cancelTextBox();
      return;
    }
    final rootStyle = _textCtrl.spans.isNotEmpty ? _textCtrl.spans.first.style : _textCtrl.typingStyle;
    setState(() => _submitting = true);
    try {
      await widget.onAddTextBox(
        RichTextBoxDto(
          page: widget.page,
          rect: TextRectDto(x: box.left, y: box.top, width: box.width, height: 0.0),
          text: formatted,
          fontFamily: rootStyle.fontFamily,
          fontSize: rootStyle.fontSize,
          bold: rootStyle.bold,
          italic: rootStyle.italic,
          underline: rootStyle.underline,
          strikethrough: rootStyle.strikethrough,
          color: rootStyle.color,
          backgroundColor: _draftBlockBg,
          align: _draftAlign,
          lineSpacing: _draftLineSpacing,
          charSpacing: rootStyle.charSpacing,
          spans: _textCtrl.toDtoSpans(),
        ),
      );
      if (mounted) _cancelTextBox();
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  void _onTapUp(TapUpDetails d) {
    if (_submitting) return;
    final p = _clampPx(d.localPosition);
    switch (widget.activeTool) {
      case StudioTool.addText:
        if (_textBoxPt != null) {
          _commitTextBox();
        } else {
          _openTextBoxAt(p);
        }
      case StudioTool.table:
        final draft = widget.studio.pendingTable;
        if (draft == null) {
          widget.onNeedTable();
          return;
        }
        final xPt = (p.dx / _f).clamp(12.0, math.max(12.0, widget.pageWidthPt - 100.0)).toDouble();
        final yPt = (p.dy / _f).clamp(12.0, math.max(12.0, widget.pageHeightPt - 40.0)).toDouble();
        final wPt = math.min(draft.widthPt, math.max(100.0, widget.pageWidthPt - xPt - 12.0));
        widget.onAddTable(draft.toSpec(page: widget.page, x: xPt, y: yPt, width: wPt));
      case StudioTool.signature:
        final sig = widget.studio.activeSignature;
        if (sig == null) {
          widget.onNeedSignature();
          return;
        }
        const defaultW = 150.0;
        final defaultH = (defaultW / sig.aspectRatio).clamp(24.0, 110.0).toDouble();
        final xPt = (p.dx / _f - defaultW / 2)
            .clamp(8.0, math.max(8.0, widget.pageWidthPt - defaultW))
            .toDouble();
        final yPt = (p.dy / _f - defaultH / 2)
            .clamp(8.0, math.max(8.0, widget.pageHeightPt - defaultH))
            .toDouble();
        widget.onPlaceSignature(
          widget.page,
          TextRectDto(x: xPt, y: yPt, width: defaultW, height: defaultH),
          sig,
        );
      case StudioTool.addImage:
        final path = widget.studio.pendingImagePath;
        if (path == null) {
          widget.onNeedImage();
          return;
        }
        final ratio = widget.studio.pendingImageAspectRatio.clamp(0.25, 4.0).toDouble();
        const defaultW = 180.0;
        final defaultH = (defaultW / ratio).clamp(40.0, 260.0).toDouble();
        final xPt = (p.dx / _f - defaultW / 2)
            .clamp(8.0, math.max(8.0, widget.pageWidthPt - defaultW))
            .toDouble();
        final yPt = (p.dy / _f - defaultH / 2)
            .clamp(8.0, math.max(8.0, widget.pageHeightPt - defaultH))
            .toDouble();
        widget.onPlaceImage(widget.page, TextRectDto(x: xPt, y: yPt, width: defaultW, height: defaultH), path);
      default:
        break;
    }
  }

  void _onPanStart(DragStartDetails d) {
    if (_submitting) return;
    // Correctif M4 : ne jamais perdre une boîte texte en cours lors d'un glisser.
    if (widget.activeTool == StudioTool.addText && _textBoxPt != null) {
      _commitTextBox();
      return;
    }
    final p = _clampPx(d.localPosition);
    if (widget.activeTool == StudioTool.draw) {
      setState(() => _freehandPoints = [p]);
      return;
    }
    setState(() {
      _dragStart = p;
      _dragCurrent = p;
    });
  }

  void _onPanUpdate(DragUpdateDetails d) {
    final p = _clampPx(d.localPosition);
    if (widget.activeTool == StudioTool.draw) {
      final pts = _freehandPoints;
      if (pts != null && (pts.isEmpty || (pts.last - p).distance >= 1.5)) {
        setState(() => pts.add(p));
      }
      return;
    }
    if (_dragStart != null) {
      setState(() => _dragCurrent = p);
    }
  }

  Future<void> _onPanEnd(DragEndDetails _) async {
    final tool = widget.activeTool;
    if (tool == StudioTool.draw) {
      final pts = _freehandPoints;
      setState(() => _freehandPoints = null);
      if (pts == null || pts.isEmpty) return;
      final ptPoints = [for (final p in pts) StrokePointDto(x: p.dx / _f, y: p.dy / _f)];
      var minX = ptPoints.first.x;
      var maxX = minX;
      var minY = ptPoints.first.y;
      var maxY = minY;
      for (final p in ptPoints) {
        if (p.x < minX) minX = p.x;
        if (p.x > maxX) maxX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.y > maxY) maxY = p.y;
      }
      await widget.onAddShape(
        ShapeSpecDto(
          page: widget.page,
          kind: ShapeKindDto.freehand,
          rect: TextRectDto(x: minX, y: minY, width: math.max(1, maxX - minX), height: math.max(1, maxY - minY)),
          strokes: [ShapeStrokeDto(points: ptPoints)],
          strokeColor: widget.studio.strokeColor,
          fillColor: null,
          strokeWidth: widget.studio.strokeWidth,
          opacity: widget.studio.opacity,
        ),
      );
      return;
    }

    final a = _dragStart;
    final b = _dragCurrent;
    setState(() {
      _dragStart = null;
      _dragCurrent = null;
    });
    if (a == null || b == null) return;
    final rectPx = Rect.fromPoints(a, b);
    if (rectPx.width < 4 && rectPx.height < 4) return;

    final rectPt = TextRectDto(
      x: rectPx.left / _f,
      y: rectPx.top / _f,
      width: math.max(2.0, rectPx.width / _f),
      height: math.max(2.0, rectPx.height / _f),
    );

    switch (tool) {
      case StudioTool.addText:
        _openTextBoxAt(rectPx.topLeft, widthPx: math.max(120.0, rectPx.width));
      case StudioTool.highlight:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: ShapeKindDto.highlight,
            rect: rectPt,
            strokes: const [],
            strokeColor: null,
            fillColor: widget.studio.highlightColor,
            strokeWidth: 1.0,
            opacity: widget.studio.highlightOpacity.clamp(0.15, 0.85),
          ),
        );
      case StudioTool.underline:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: ShapeKindDto.underline,
            rect: rectPt,
            strokes: const [],
            strokeColor: widget.studio.strokeColor,
            fillColor: null,
            strokeWidth: widget.studio.strokeWidth,
            opacity: widget.studio.opacity,
          ),
        );
      case StudioTool.strikethrough:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: ShapeKindDto.strikethrough,
            rect: rectPt,
            strokes: const [],
            strokeColor: widget.studio.strokeColor,
            fillColor: null,
            strokeWidth: widget.studio.strokeWidth,
            opacity: widget.studio.opacity,
          ),
        );
      case StudioTool.rectangle:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: ShapeKindDto.rectangle,
            rect: rectPt,
            strokes: const [],
            strokeColor: widget.studio.strokeColor,
            fillColor: widget.studio.useFill ? widget.studio.fillColor : null,
            strokeWidth: widget.studio.strokeWidth,
            opacity: widget.studio.opacity,
          ),
        );
      case StudioTool.ellipse:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: ShapeKindDto.ellipse,
            rect: rectPt,
            strokes: const [],
            strokeColor: widget.studio.strokeColor,
            fillColor: widget.studio.useFill ? widget.studio.fillColor : null,
            strokeWidth: widget.studio.strokeWidth,
            opacity: widget.studio.opacity,
          ),
        );
      case StudioTool.line || StudioTool.arrow:
        await widget.onAddShape(
          ShapeSpecDto(
            page: widget.page,
            kind: tool == StudioTool.line ? ShapeKindDto.line : ShapeKindDto.arrow,
            rect: rectPt,
            strokes: [
              ShapeStrokeDto(points: [
                StrokePointDto(x: a.dx / _f, y: a.dy / _f),
                StrokePointDto(x: b.dx / _f, y: b.dy / _f),
              ]),
            ],
            strokeColor: widget.studio.strokeColor,
            fillColor: null,
            strokeWidth: widget.studio.strokeWidth,
            opacity: widget.studio.opacity,
          ),
        );
      case StudioTool.table:
        final draft = widget.studio.pendingTable;
        if (draft == null) {
          widget.onNeedTable();
          return;
        }
        await widget.onAddTable(
          draft.toSpec(
            page: widget.page,
            x: rectPt.x,
            y: rectPt.y,
            width: math.max(120.0, rectPt.width),
          ),
        );
      case StudioTool.signature:
        final sig = widget.studio.activeSignature;
        if (sig == null) {
          widget.onNeedSignature();
          return;
        }
        await widget.onPlaceSignature(
          widget.page,
          TextRectDto(
            x: rectPt.x,
            y: rectPt.y,
            width: math.max(40.0, rectPt.width),
            height: math.max(20.0, rectPt.height),
          ),
          sig,
        );
      case StudioTool.addImage:
        final path = widget.studio.pendingImagePath;
        if (path == null) {
          widget.onNeedImage();
          return;
        }
        await widget.onPlaceImage(
          widget.page,
          TextRectDto(
            x: rectPt.x,
            y: rectPt.y,
            width: math.max(24.0, rectPt.width),
            height: math.max(24.0, rectPt.height),
          ),
          path,
        );
      case StudioTool.selectEdit || StudioTool.draw:
        break;
    }
  }

  @override
  Widget build(BuildContext context) {
    if (widget.activeTool == StudioTool.selectEdit) {
      return const SizedBox.shrink();
    }

    return Stack(
      clipBehavior: Clip.none,
      children: [
        Positioned.fill(
          child: MouseRegion(
            cursor: _cursor,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTapUp: _onTapUp,
              onPanStart: _onPanStart,
              onPanUpdate: _onPanUpdate,
              onPanEnd: _onPanEnd,
              child: CustomPaint(
                painter: _DraftOverlayPainter(
                  tool: widget.activeTool,
                  studio: widget.studio,
                  pxPerPt: _f,
                  dragStart: _dragStart,
                  dragCurrent: _dragCurrent,
                  freehandPoints: _freehandPoints,
                ),
              ),
            ),
          ),
        ),
        if (_textBoxPt != null) ..._buildTextEditorWidgets(context, _textBoxPt!),
      ],
    );
  }

  /// Le champ de texte est placé EXACTEMENT à `(left, top)` avec la bordure compensée à
  /// l'extérieur et `StrutStyle.disabled` + `dawalTextHeightBehavior` → zéro saut vertical ou
  /// horizontal à la validation.
  List<Widget> _buildTextEditorWidgets(BuildContext context, Rect boxPt) {
    final s = widget.studio;
    const borderW = 1.6;
    const handleHit = 14.0;
    const handleHalf = handleHit / 2;
    const minWidthPt = 64.0;

    final left = boxPt.left * _f;
    final top = boxPt.top * _f;
    final boxWidthPx = math.max(minWidthPt * _f, boxPt.width * _f);
    final innerPad = _draftBlockBg != null ? 4.0 * _f : 0.0;
    final align = switch (_draftAlign) {
      TextAlignDto.left => TextAlign.left,
      TextAlignDto.center => TextAlign.center,
      TextAlignDto.right => TextAlign.right,
      TextAlignDto.justify => TextAlign.justify,
    };
    final activeStyle = _textCtrl.activeStyle;
    final editStyle = activeStyle.toTextStyle(_f, lineHeight: _draftLineSpacing);
    final estLines = math.max(1, _textCtrl.text.split('\n').length);
    final estHeightPx = math.max(36.0, estLines * activeStyle.fontSize * _draftLineSpacing * _f + 12.0);
    final toolbarTop = top >= 42 ? top - 38 : top + estHeightPx + 8;

    Widget resizeHandle({required bool isLeft}) {
      return Tooltip(
        message: 'Glisser pour ajuster la largeur du cadre',
        waitDuration: const Duration(milliseconds: 700),
        child: MouseRegion(
          cursor: SystemMouseCursors.resizeLeftRight,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onPanUpdate: (d) {
              final cur = _textBoxPt;
              if (cur == null) return;
              final dxPt = d.delta.dx / _f;
              setState(() {
                if (isLeft) {
                  final rightEdge = cur.right;
                  final newLeft = (cur.left + dxPt).clamp(4.0, rightEdge - minWidthPt).toDouble();
                  _textBoxPt = Rect.fromLTWH(newLeft, cur.top, rightEdge - newLeft, cur.height);
                } else {
                  final maxW = math.max(minWidthPt, widget.pageWidthPt - cur.left - 4.0);
                  final newW = (cur.width + dxPt).clamp(minWidthPt, maxW).toDouble();
                  _textBoxPt = Rect.fromLTWH(cur.left, cur.top, newW, cur.height);
                }
              });
            },
            onPanEnd: (_) => _textFocus.requestFocus(),
            child: Center(
              child: Container(
                width: 9,
                height: 9,
                decoration: BoxDecoration(
                  color: Colors.white,
                  shape: BoxShape.circle,
                  border: Border.all(color: const Color(0xFF1473E6), width: 1.6),
                ),
              ),
            ),
          ),
        ),
      );
    }

    return [
      Positioned(
        left: left - handleHalf,
        top: top,
        width: boxWidthPx + handleHit,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          onTapOutside: (_) {
            if (ModalRoute.of(context)?.isCurrent != true) return;
            if (_textBoxPt != null && !_submitting) {
              _commitTextBox();
            }
          },
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: handleHalf),
                child: CallbackShortcuts(
                  bindings: {
                    const SingleActivator(LogicalKeyboardKey.escape): _cancelTextBox,
                    const SingleActivator(LogicalKeyboardKey.enter, control: true): _commitTextBox,
                    const SingleActivator(LogicalKeyboardKey.numpadEnter, control: true): _commitTextBox,
                    const SingleActivator(LogicalKeyboardKey.keyB, control: true): () =>
                        _applyFormatAction(SetBoldAction(!_textCtrl.activeStyle.bold)),
                    const SingleActivator(LogicalKeyboardKey.keyI, control: true): () =>
                        _applyFormatAction(SetItalicAction(!_textCtrl.activeStyle.italic)),
                    const SingleActivator(LogicalKeyboardKey.keyU, control: true): () =>
                        _applyFormatAction(SetUnderlineAction(!_textCtrl.activeStyle.underline)),
                    const SingleActivator(LogicalKeyboardKey.keyC, control: true): _copyRichToClipboard,
                    const SingleActivator(LogicalKeyboardKey.keyX, control: true): _cutRichToClipboard,
                    const SingleActivator(LogicalKeyboardKey.keyV, control: true): _pasteFromClipboard,
                  },
                  child: Material(
                    color: _draftBlockBg != null
                        ? Color(0xFF000000 | _draftBlockBg!)
                        : Colors.white.withValues(alpha: 0.94),
                    elevation: 1,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(2),
                      side: const BorderSide(color: Color(0xFF1473E6), width: borderW),
                    ),
                    child: Padding(
                      padding: EdgeInsets.all(innerPad),
                      child: DefaultTextHeightBehavior(
                        textHeightBehavior: dawalTextHeightBehavior,
                        child: TextField(
                          controller: _textCtrl,
                          undoController: _undoCtrl,
                          focusNode: _textFocus,
                          groupId: dawalTextEditTapGroup,
                          onTapOutside: (_) {},
                          enabled: !_submitting,
                          minLines: 1,
                          maxLines: null,
                          textAlign: align,
                          strutStyle: StrutStyle.disabled,
                          inputFormatters: [
                            ListAutoContinueFormatter(bullet: s.bulletList, numbered: s.numberedList),
                          ],
                          style: editStyle,
                          decoration: const InputDecoration.collapsed(
                            hintText: 'Saisissez votre texte… (Ctrl+Entrée pour valider)',
                            hintStyle: TextStyle(color: Color(0xFF94A3B8), fontSize: 13),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              Positioned(left: 0, top: 0, bottom: 0, width: handleHit, child: resizeHandle(isLeft: true)),
              Positioned(right: 0, top: 0, bottom: 0, width: handleHit, child: resizeHandle(isLeft: false)),
            ],
          ),
        ),
      ),
      Positioned(
        left: (left - 4).clamp(4.0, math.max(4.0, widget.pageWidthPt * _f - 240.0)).toDouble(),
        top: toolbarTop,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          child: Material(
            elevation: 4,
            borderRadius: BorderRadius.circular(8),
            color: DawalPalette.of(context).surface,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Tooltip(
                    message: 'Glisser pour repositionner (Alt = sans aimantation)',
                    child: MouseRegion(
                      cursor: SystemMouseCursors.move,
                      child: GestureDetector(
                        onPanStart: (_) {
                          final cur = _textBoxPt;
                          if (cur != null) _rawDragPosPt = cur.topLeft;
                        },
                        onPanUpdate: (d) {
                          final cur = _textBoxPt;
                          if (cur == null) return;
                          final raw = (_rawDragPosPt ?? cur.topLeft) + Offset(d.delta.dx / _f, d.delta.dy / _f);
                          _rawDragPosPt = raw;
                          final candidate = Rect.fromLTWH(
                            raw.dx.clamp(4.0, math.max(4.0, widget.pageWidthPt - cur.width - 4.0)).toDouble(),
                            raw.dy.clamp(4.0, math.max(4.0, widget.pageHeightPt - 20.0)).toDouble(),
                            cur.width,
                            cur.height,
                          );
                          final snap = computeMagneticSnap(
                            movingPt: candidate,
                            pageWidthPt: widget.pageWidthPt,
                            pageHeightPt: widget.pageHeightPt,
                            margins: widget.studio.margins,
                            siblingRectsPt: widget.siblingRectsPt,
                            enabled: widget.studio.magneticSnap && !HardwareKeyboard.instance.isAltPressed,
                          );
                          widget.onSmartGuidesChanged?.call(snap.guides);
                          setState(() => _textBoxPt = snap.rectPt);
                        },
                        onPanEnd: (_) {
                          _rawDragPosPt = null;
                          widget.onSmartGuidesChanged?.call(const []);
                        },
                        onPanCancel: () {
                          _rawDragPosPt = null;
                          widget.onSmartGuidesChanged?.call(const []);
                        },
                        child: const Padding(
                          padding: EdgeInsets.symmetric(horizontal: 4, vertical: 4),
                          child: Icon(LucideIcons.move, size: 14, color: Color(0xFF1473E6)),
                        ),
                      ),
                    ),
                  ),
                  Text(
                    '${s.fontFamily} · ${s.fontSize.toInt()} pt',
                    style: TextStyle(fontSize: 11.5, color: DawalPalette.of(context).muted),
                  ),
                  const SizedBox(width: 6),
                  IconButton(
                    tooltip: 'Valider (Ctrl+Entrée)',
                    visualDensity: VisualDensity.compact,
                    iconSize: 16,
                    color: const Color(0xFF16A34A),
                    onPressed: _submitting ? null : _commitTextBox,
                    icon: const Icon(LucideIcons.check),
                  ),
                  IconButton(
                    tooltip: 'Annuler (Échap)',
                    visualDensity: VisualDensity.compact,
                    iconSize: 16,
                    color: DawalColors.brand,
                    onPressed: _submitting ? null : _cancelTextBox,
                    icon: const Icon(LucideIcons.x),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    ];
  }
}

class _DraftOverlayPainter extends CustomPainter {
  const _DraftOverlayPainter({
    required this.tool,
    required this.studio,
    required this.pxPerPt,
    required this.dragStart,
    required this.dragCurrent,
    required this.freehandPoints,
  });

  final StudioTool tool;
  final StudioState studio;
  final double pxPerPt;
  final Offset? dragStart;
  final Offset? dragCurrent;
  final List<Offset>? freehandPoints;

  @override
  void paint(Canvas canvas, Size size) {
    final pts = freehandPoints;
    if (pts != null && pts.isNotEmpty) {
      final p = Paint()
        ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
        ..strokeWidth = studio.strokeWidth * pxPerPt
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..style = PaintingStyle.stroke;
      if (pts.length == 1) {
        canvas.drawCircle(pts.first, p.strokeWidth / 2, p..style = PaintingStyle.fill);
      } else {
        final path = Path()..moveTo(pts.first.dx, pts.first.dy);
        for (var i = 1; i < pts.length; i++) {
          path.lineTo(pts[i].dx, pts[i].dy);
        }
        canvas.drawPath(path, p);
      }
    }

    final a = dragStart;
    final b = dragCurrent;
    if (a == null || b == null) return;
    final rect = Rect.fromPoints(a, b);
    final sw = studio.strokeWidth * pxPerPt;

    switch (tool) {
      case StudioTool.highlight:
        canvas.drawRect(
          rect,
          Paint()..color = Color(0xFF000000 | studio.highlightColor).withValues(alpha: studio.highlightOpacity.clamp(0.15, 0.85)),
        );
      case StudioTool.underline:
        canvas.drawLine(
          Offset(rect.left, rect.bottom),
          Offset(rect.right, rect.bottom),
          Paint()
            ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
            ..strokeWidth = sw
            ..strokeCap = StrokeCap.round,
        );
      case StudioTool.strikethrough:
        final cy = rect.center.dy;
        canvas.drawLine(
          Offset(rect.left, cy),
          Offset(rect.right, cy),
          Paint()
            ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
            ..strokeWidth = sw
            ..strokeCap = StrokeCap.round,
        );
      case StudioTool.rectangle:
        if (studio.useFill) {
          canvas.drawRect(
            rect,
            Paint()..color = Color(0xFF000000 | studio.fillColor).withValues(alpha: studio.opacity),
          );
        }
        canvas.drawRect(
          rect,
          Paint()
            ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
            ..style = PaintingStyle.stroke
            ..strokeWidth = sw,
        );
      case StudioTool.ellipse:
        if (studio.useFill) {
          canvas.drawOval(
            rect,
            Paint()..color = Color(0xFF000000 | studio.fillColor).withValues(alpha: studio.opacity),
          );
        }
        canvas.drawOval(
          rect,
          Paint()
            ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
            ..style = PaintingStyle.stroke
            ..strokeWidth = sw,
        );
      case StudioTool.line || StudioTool.arrow:
        final paint = Paint()
          ..color = Color(0xFF000000 | studio.strokeColor).withValues(alpha: studio.opacity)
          ..strokeWidth = sw
          ..strokeCap = StrokeCap.round;
        canvas.drawLine(a, b, paint);
        if (tool == StudioTool.arrow) {
          final delta = b - a;
          final len = delta.distance;
          if (len > 4) {
            final u = delta / len;
            final head = (sw * 4.2).clamp(8.0, 24.0).min(len * 0.45);
            final wing = head * 0.55;
            final base = b - u * head;
            final left = Offset(base.dx - u.dy * wing, base.dy + u.dx * wing);
            final right = Offset(base.dx + u.dy * wing, base.dy - u.dx * wing);
            final tri = Path()
              ..moveTo(b.dx, b.dy)
              ..lineTo(left.dx, left.dy)
              ..lineTo(right.dx, right.dy)
              ..close();
            canvas.drawPath(tri, Paint()..color = paint.color);
          }
        }
      case StudioTool.addText || StudioTool.table || StudioTool.signature || StudioTool.addImage:
        canvas.drawRect(
          rect,
          Paint()..color = const Color(0xFF1473E6).withValues(alpha: 0.12),
        );
        canvas.drawRect(
          rect,
          Paint()
            ..color = const Color(0xFF1473E6)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.5,
        );
      case StudioTool.selectEdit || StudioTool.draw:
        break;
    }
  }

  @override
  bool shouldRepaint(covariant _DraftOverlayPainter old) => true;
}

extension on double {
  double min(double other) => this < other ? this : other;
}
