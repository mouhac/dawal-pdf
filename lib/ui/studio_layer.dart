import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'studio_models.dart';
import 'studio_panel.dart';

/// Calque interactif posé sur chaque page PDF pour l'ajout de nouveaux éléments
/// (texte riche WYSIWYG, surlignage, soulignement, barré, pinceau, formes, tableau,
/// signature, image).
class StudioCanvasLayer extends StatefulWidget {
  const StudioCanvasLayer({
    super.key,
    required this.page,
    required this.pageWidthPt,
    required this.pageHeightPt,
    required this.pxPerPt,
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
  });

  final int page;
  final double pageWidthPt;
  final double pageHeightPt;
  final double pxPerPt;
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

  @override
  State<StudioCanvasLayer> createState() => _StudioCanvasLayerState();
}

class _StudioCanvasLayerState extends State<StudioCanvasLayer> {
  Offset? _dragStart;
  Offset? _dragCurrent;
  List<Offset>? _freehandPoints;

  /// Boîte de texte WYSIWYG en cours de saisie (coordonnées exactes en points PDF).
  Rect? _textBoxPt;
  final _textCtrl = TextEditingController();
  final _textFocus = FocusNode();
  bool _submitting = false;

  @override
  void didUpdateWidget(covariant StudioCanvasLayer old) {
    super.didUpdateWidget(old);
    // Correctif C7 : compare la prop immuable `activeTool` et valide/ferme proprement.
    if (old.activeTool != widget.activeTool && widget.activeTool != StudioTool.addText && _textBoxPt != null) {
      if (_textCtrl.text.trim().isNotEmpty) {
        _commitTextBox();
      } else {
        _cancelTextBox();
      }
    }
  }

  @override
  void dispose() {
    _textCtrl.dispose();
    _textFocus.dispose();
    super.dispose();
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
    setState(() {
      _textBoxPt = Rect.fromLTWH(xPt, yPt, wPt, widget.studio.fontSize * 1.6);
      _textCtrl.text = widget.studio.bulletList
          ? '• '
          : widget.studio.numberedList
              ? '1. '
              : '';
      _textCtrl.selection = TextSelection.collapsed(offset: _textCtrl.text.length);
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => _textFocus.requestFocus());
  }

  void _cancelTextBox() {
    setState(() {
      _textBoxPt = null;
      _textCtrl.clear();
    });
  }

  String _formatListText(String raw) {
    final lines = raw.replaceAll('\r\n', '\n').split('\n');
    if (widget.studio.bulletList) {
      return [
        for (final l in lines)
          if (l.trim().isEmpty) l else if (l.trimLeft().startsWith('•')) l else '• $l',
      ].join('\n');
    }
    if (widget.studio.numberedList) {
      var n = 1;
      return [
        for (final l in lines)
          if (l.trim().isEmpty)
            l
          else if (RegExp(r'^\s*\d+\.\s').hasMatch(l))
            () {
              n++;
              return l;
            }()
          else
            '${n++}. $l',
      ].join('\n');
    }
    return raw;
  }

  Future<void> _commitTextBox() async {
    final box = _textBoxPt;
    if (box == null || _submitting) return;
    final formatted = _formatListText(_textCtrl.text);
    if (formatted.trim().isEmpty) {
      _cancelTextBox();
      return;
    }
    setState(() => _submitting = true);
    try {
      await widget.onAddTextBox(
        RichTextBoxDto(
          page: widget.page,
          rect: TextRectDto(x: box.left, y: box.top, width: box.width, height: box.height),
          text: formatted,
          fontFamily: widget.studio.fontFamily,
          fontSize: widget.studio.fontSize,
          bold: widget.studio.bold,
          italic: widget.studio.italic,
          underline: widget.studio.underline,
          strikethrough: widget.studio.strikethrough,
          color: widget.studio.textColor,
          backgroundColor: widget.studio.textBgColor,
          align: widget.studio.textAlign,
          lineSpacing: widget.studio.lineSpacing,
          charSpacing: widget.studio.charSpacing,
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
            opacity: 0.4,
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

  /// Correctif H3 : le champ de texte est placé EXACTEMENT à `(left, top)` et la mini-barre
  /// flotte au-dessus à `top - 38` (ou en dessous si proche du haut) → zéro saut vertical à la validation.
  List<Widget> _buildTextEditorWidgets(BuildContext context, Rect boxPt) {
    final s = widget.studio;
    final left = boxPt.left * _f;
    final top = boxPt.top * _f;
    final width = math.max(140.0, boxPt.width * _f);
    final align = switch (s.textAlign) {
      TextAlignDto.left => TextAlign.left,
      TextAlignDto.center => TextAlign.center,
      TextAlignDto.right => TextAlign.right,
    };
    final deco = TextDecoration.combine([
      if (s.underline) TextDecoration.underline,
      if (s.strikethrough) TextDecoration.lineThrough,
    ]);
    final toolbarTop = top >= 42 ? top - 38 : top + math.max(36.0, boxPt.height * _f) + 8;

    return [
      Positioned(
        left: left - 4,
        top: top - 2,
        width: width + 8,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          child: CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.escape): _cancelTextBox,
              const SingleActivator(LogicalKeyboardKey.enter, control: true): _commitTextBox,
            },
            child: Material(
              color: s.textBgColor != null
                  ? Color(0xFF000000 | s.textBgColor!)
                  : Colors.white.withValues(alpha: 0.94),
              elevation: 2,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(3),
                side: const BorderSide(color: Color(0xFF1473E6), width: 1.8),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
                child: TextField(
                  controller: _textCtrl,
                  focusNode: _textFocus,
                  enabled: !_submitting,
                  maxLines: null,
                  textAlign: align,
                  style: TextStyle(
                    fontFamily: s.fontFamily,
                    fontSize: s.fontSize * _f,
                    fontWeight: s.bold ? FontWeight.w700 : FontWeight.w400,
                    fontStyle: s.italic ? FontStyle.italic : FontStyle.normal,
                    decoration: deco,
                    letterSpacing: s.charSpacing * _f,
                    height: s.lineSpacing,
                    color: Color(0xFF000000 | s.textColor),
                  ),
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
      Positioned(
        left: left - 4,
        top: toolbarTop,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          child: Material(
            elevation: 4,
            borderRadius: BorderRadius.circular(8),
            color: DawalPalette.of(context).surface,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    '${s.fontFamily} · ${s.fontSize.toInt()} pt',
                    style: TextStyle(fontSize: 11.5, color: DawalPalette.of(context).muted),
                  ),
                  const SizedBox(width: 8),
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
          Paint()..color = Color(0xFF000000 | studio.highlightColor).withValues(alpha: 0.42),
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
