import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'studio_panel.dart';

/// Calque « Modifier le texte » posé sur une page (façon Adobe Acrobat Pro).
///
/// Chaque paragraphe existant ou nouvellement ajouté est cliquable :
/// - Un clic l'ouvre en édition directe en conservant exactement sa police, sa taille et sa couleur.
/// - Sa barre d'actions flottante permet de le **déplacer** (glisser la poignée), le **valider**,
///   le **supprimer**, ou modifier sa mise en forme depuis le panneau gauche sans fermer la saisie.
class TextEditLayer extends StatefulWidget {
  const TextEditLayer({
    super.key,
    required this.document,
    required this.page,
    required this.pxPerPt,
    required this.revision,
    required this.onCommit,
    required this.onMove,
    required this.onDelete,
    required this.onSelectionChanged,
    this.onBlocksCountLoaded,
  });

  final DawalDocument document;
  final int page;
  final double pxPerPt;
  final int revision;

  final Future<bool> Function(TextBlockDto block, String newText) onCommit;
  final Future<void> Function(TextBlockDto block, double dxPt, double dyPt) onMove;
  final Future<void> Function(TextBlockDto block) onDelete;
  final void Function(TextBlockDto? block, String currentText) onSelectionChanged;
  final void Function(int page, int count)? onBlocksCountLoaded;

  @override
  State<TextEditLayer> createState() => _TextEditLayerState();
}

class _TextEditLayerState extends State<TextEditLayer> {
  List<TextBlockDto>? _lines;
  int? _hover;
  TextBlockDto? _editing;
  Offset? _dragDeltaPx;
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
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) widget.onSelectionChanged(null, '');
        });
      }
      _hover = null;
      _load();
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
    if (_editing != null) {
      widget.onSelectionChanged(_editing, _controller.text);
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
    setState(() {
      _editing = line;
      _dragDeltaPx = null;
      _controller.text = line.text;
      _controller.selection = TextSelection.collapsed(offset: line.text.length);
    });
    widget.onSelectionChanged(line, line.text);
    WidgetsBinding.instance.addPostFrameCallback((_) => _focus.requestFocus());
  }

  void _cancel() {
    setState(() {
      _editing = null;
      _dragDeltaPx = null;
    });
    widget.onSelectionChanged(null, '');
  }

  void _insertNewline() {
    final sel = _controller.selection;
    final text = _controller.text;
    final start = sel.isValid ? sel.start : text.length;
    final end = sel.isValid ? sel.end : text.length;
    _controller.value = TextEditingValue(
      text: text.replaceRange(start, end, '\n'),
      selection: TextSelection.collapsed(offset: start + 1),
    );
  }

  Future<void> _commit() async {
    final line = _editing;
    if (line == null || _busy) return;
    final text = _controller.text;
    if (text == line.text) {
      _cancel();
      return;
    }
    setState(() => _busy = true);
    try {
      if (text.trim().isEmpty) {
        await widget.onDelete(line);
      } else {
        await widget.onCommit(line, text);
      }
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
          _dragDeltaPx = null;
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
        });
        widget.onSelectionChanged(null, '');
      }
    }
  }

  Future<void> _commitMove(TextBlockDto line, Offset deltaPx) async {
    final f = widget.pxPerPt;
    final dxPt = deltaPx.dx / f;
    final dyPt = deltaPx.dy / f;
    if (dxPt.abs() < 1.0 && dyPt.abs() < 1.0) {
      setState(() => _dragDeltaPx = null);
      return;
    }
    setState(() => _busy = true);
    try {
      await widget.onMove(line, dxPt, dyPt);
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
          _dragDeltaPx = null;
        });
        widget.onSelectionChanged(null, '');
      }
    }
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
    final base = _rectOf(line);
    final delta = _dragDeltaPx ?? Offset.zero;
    final r = base.shift(delta);
    final style = _styleOf(line);
    final multi = line.lineCount > 1;
    final desiredWidth = multi
        ? r.width + style.fontSize! * 0.8
        : math.max(120.0, r.width + style.fontSize! * 4.5);
    final editorLeft = (r.left - 4).clamp(0.0, math.max(0.0, pageW - 120.0)).toDouble();
    final editorWidth = desiredWidth.clamp(80.0, math.max(80.0, pageW - editorLeft + 16.0)).toDouble();
    final lineHeight = line.lineCount > 1 ? (line.leading / line.fontSize).clamp(1.0, 2.5) : 1.15;
    final editStyle = style.copyWith(height: lineHeight);
    final toolbarLeft = (r.left - 4).clamp(4.0, math.max(4.0, pageW - 216.0)).toDouble();
    final toolbarTop = r.top >= 44 ? r.top - 42 : math.min(r.bottom + 8, math.max(4.0, pageH - 40.0));

    // Contraste automatique : si le texte est clair (ex. blanc sur bandeau noir TOTAL TTC),
    // on affiche un fond sombre pour qu'il reste parfaitement lisible pendant la saisie.
    final cr = (line.color >> 16) & 0xFF;
    final cg = (line.color >> 8) & 0xFF;
    final cb = line.color & 0xFF;
    final textLum = 0.299 * cr + 0.587 * cg + 0.114 * cb;
    final isLightText = textLum > 175;
    final editorBg = isLightText
        ? const Color(0xFF14141A).withValues(alpha: _dragDeltaPx == null ? 0.96 : 0.85)
        : Colors.white.withValues(alpha: _dragDeltaPx == null ? 0.96 : 0.85);

    return [
      Positioned(
        left: editorLeft,
        top: r.top - 4,
        width: editorWidth,
        child: TapRegion(
          groupId: dawalTextEditTapGroup,
          onTapOutside: (_) {
            if (_editing != null && !_busy && _dragDeltaPx == null) {
              _commit();
            }
          },
          child: CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.escape): _cancel,
              const SingleActivator(LogicalKeyboardKey.enter, shift: true): _insertNewline,
              const SingleActivator(LogicalKeyboardKey.enter): _commit,
              const SingleActivator(LogicalKeyboardKey.numpadEnter): _commit,
            },
            child: Material(
              color: editorBg,
              elevation: 3,
              shadowColor: const Color(0xFF1473E6).withValues(alpha: 0.35),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(3),
                side: const BorderSide(color: Color(0xFF1473E6), width: 1.8),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
                child: Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: _controller,
                        focusNode: _focus,
                        enabled: !_busy,
                        style: editStyle,
                        minLines: line.lineCount,
                        maxLines: null,
                        keyboardType: TextInputType.text,
                        textInputAction: TextInputAction.done,
                        cursorColor: isLightText ? Colors.white : const Color(0xFF1473E6),
                        cursorHeight: style.fontSize! * 1.1,
                        decoration: const InputDecoration.collapsed(hintText: ''),
                        textAlignVertical: TextAlignVertical.center,
                        onSubmitted: (_) => _commit(),
                      ),
                    ),
                    if (_busy)
                      const Padding(
                        padding: EdgeInsets.only(left: 4),
                        child: SizedBox.square(dimension: 12, child: CircularProgressIndicator(strokeWidth: 1.5)),
                      ),
                  ],
                ),
              ),
            ),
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
                  message: 'Glisser pour déplacer ce texte sur la page',
                  child: MouseRegion(
                    cursor: SystemMouseCursors.move,
                    child: GestureDetector(
                      onPanUpdate: (d) => setState(() => _dragDeltaPx = (_dragDeltaPx ?? Offset.zero) + d.delta),
                      onPanEnd: (_) => _commitMove(line, _dragDeltaPx ?? Offset.zero),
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
                  tooltip: 'Valider (Entrée)',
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
    required this.pxPerPt,
    required this.onTransform,
    required this.onReplace,
    this.onSelectionActive,
  });

  final List<PageImageDto> images;
  final double pxPerPt;
  final Future<void> Function(PageImageDto image, TextRectDto? target) onTransform;
  final Future<void> Function(PageImageDto image) onReplace;

  /// Notifie le parent lorsqu'une image est sélectionnée (pour l'élever au-dessus du texte — correctif H9).
  final ValueChanged<bool>? onSelectionActive;

  @override
  State<ImageEditLayer> createState() => _ImageEditLayerState();
}

class _ImageEditLayerState extends State<ImageEditLayer> {
  int? _selected;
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
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              for (final im in images)
                if (im.placement != _selected) _idle(im),
              if (current != null) ..._selectedWidgets(current),
            ],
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

  List<Widget> _selectedWidgets(PageImageDto im) {
    final base = _rectOf(im);
    final r = _draft ?? base;
    const handle = 10.0;
    final toolbarTop = r.top >= 44 ? r.top - 40 : r.bottom + 8;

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
            onPanUpdate: (d) => setState(() => _draft = (_draft ?? base).shift(d.delta)),
            onPanEnd: (_) => _commit(im, _draft ?? base),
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
        left: math.max(0.0, r.left),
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
