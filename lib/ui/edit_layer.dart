import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';

/// Calque « Modifier le texte » posé sur une page (comme le mode Modifier d'Acrobat).
///
/// Chaque paragraphe de la page (ou cellule de tableau) est entouré d'un cadre discret ;
/// un clic l'ouvre en édition directement à sa place. Le texte revient à la ligne dans la
/// largeur du paragraphe. Entrée (ou clic ailleurs) valide, Maj+Entrée force un retour à
/// la ligne, Échap annule. La mise en page et les polices sont gérées par le cœur Rust : Flutter ne fait
/// qu'afficher les cadres et la zone de saisie.
class TextEditLayer extends StatefulWidget {
  const TextEditLayer({
    super.key,
    required this.document,
    required this.page,
    required this.pxPerPt,
    required this.revision,
    required this.onCommit,
  });

  final DawalDocument document;
  final int page;

  /// Pixels logiques par point PDF (zoom compris).
  final double pxPerPt;

  /// Change après chaque modification du document : les lignes sont relues.
  final int revision;

  /// Applique la modification ; renvoie `true` si le document a changé.
  final Future<bool> Function(TextBlockDto line, String newText) onCommit;

  @override
  State<TextEditLayer> createState() => _TextEditLayerState();
}

class _TextEditLayerState extends State<TextEditLayer> {
  List<TextBlockDto>? _lines;
  int? _hover;
  TextBlockDto? _editing;
  bool _busy = false;
  final _controller = TextEditingController();
  final _focus = FocusNode();

  @override
  void initState() {
    super.initState();
    _focus.addListener(_onFocusChange);
    _load();
  }

  @override
  void didUpdateWidget(covariant TextEditLayer old) {
    super.didUpdateWidget(old);
    if (old.revision != widget.revision || old.page != widget.page || old.document != widget.document) {
      _editing = null;
      _hover = null;
      _load();
    }
  }

  @override
  void dispose() {
    _focus.removeListener(_onFocusChange);
    _focus.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _load() {
    final page = widget.page;
    final revision = widget.revision;
    widget.document.textBlocks(page: page).then(
      (lines) {
        if (mounted && widget.page == page && widget.revision == revision) {
          setState(() => _lines = lines);
        }
      },
      onError: (Object _) {
        if (mounted) setState(() => _lines = const []);
      },
    );
  }

  void _start(TextBlockDto line) {
    if (_busy) return;
    setState(() {
      _editing = line;
      _controller.text = line.text;
      _controller.selection = TextSelection.collapsed(offset: line.text.length);
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => _focus.requestFocus());
  }

  void _onFocusChange() {
    // Clic en dehors de la zone de saisie : on valide, comme Acrobat.
    if (!_focus.hasFocus && _editing != null && !_busy) _commit();
  }

  void _cancel() => setState(() => _editing = null);

  /// Maj+Entrée : retour à la ligne forcé dans le paragraphe.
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
      await widget.onCommit(line, text);
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _editing = null;
        });
      }
    }
  }

  Rect _rectOf(TextBlockDto l) {
    final f = widget.pxPerPt;
    return Rect.fromLTWH(l.rect.x * f, l.rect.y * f, l.rect.width * f, l.rect.height * f);
  }

  /// Police d'affichage pendant la saisie : la famille d'origine si elle est installée,
  /// sinon une police Windows de la même catégorie.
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
    return Stack(
      clipBehavior: Clip.none,
      children: [
        for (var i = 0; i < lines.length; i++)
          if (editing == null || editing.index != lines[i].index) _box(lines[i], i),
        if (editing != null) _editor(context, editing),
      ],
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
          message: hovered ? 'Cliquer pour modifier${line.lineCount > 1 ? ' (${line.lineCount} lignes)' : ''} · ${line.fontName} ${line.fontSize.toStringAsFixed(1)} pt' : '',
          waitDuration: const Duration(milliseconds: 900),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () => _start(line),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: hovered ? DawalColors.brand.withValues(alpha: 0.06) : null,
                border: Border.all(
                  color: DawalColors.brand.withValues(alpha: hovered ? 0.9 : 0.22),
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

  Widget _editor(BuildContext context, TextBlockDto line) {
    final r = _rectOf(line);
    final style = _styleOf(line);
    // La zone s'allonge vers la droite pendant la saisie (le texte peut dépasser la ligne).
    // Paragraphe : même largeur que l'original (le texte y revient à la ligne).
    // Ligne seule : la zone s'allonge vers la droite.
    final multi = line.lineCount > 1;
    final width = multi ? r.width + style.fontSize! * 0.6 : (r.width + style.fontSize! * 6).clamp(140.0, double.infinity);
    final lineHeight = line.lineCount > 1 ? line.leading / line.fontSize : 1.15;
    final editStyle = style.copyWith(height: lineHeight);
    return Positioned(
      left: r.left - 4,
      top: r.top - 4,
      width: width + 8,
      child: CallbackShortcuts(
        bindings: {
          const SingleActivator(LogicalKeyboardKey.escape): _cancel,
          const SingleActivator(LogicalKeyboardKey.enter, shift: true): _insertNewline,
          const SingleActivator(LogicalKeyboardKey.enter): _commit,
          const SingleActivator(LogicalKeyboardKey.numpadEnter): _commit,
        },
        child: Material(
          color: Colors.white,
          elevation: 3,
          shadowColor: DawalColors.brand.withValues(alpha: 0.4),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(3),
            side: const BorderSide(color: DawalColors.brand, width: 1.5),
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
                    cursorColor: DawalColors.brand,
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
    );
  }
}

/// Calque « Modifier » des images d'une page : clic pour sélectionner, glisser pour
/// déplacer, poignées d'angle pour redimensionner (proportions conservées, Maj pour les
/// libérer), Suppr pour supprimer. Comme pour le texte, seule la matrice de placement
/// change dans le PDF : les pixels restent intacts.
class ImageEditLayer extends StatefulWidget {
  const ImageEditLayer({
    super.key,
    required this.images,
    required this.pxPerPt,
    required this.onTransform,
    required this.onReplace,
  });

  /// Images de cette page.
  final List<PageImageDto> images;
  final double pxPerPt;

  /// Nouveau rectangle (points PDF), ou `null` pour supprimer.
  final Future<void> Function(PageImageDto image, TextRectDto? target) onTransform;
  final Future<void> Function(PageImageDto image) onReplace;

  @override
  State<ImageEditLayer> createState() => _ImageEditLayerState();
}

class _ImageEditLayerState extends State<ImageEditLayer> {
  int? _selected; // placement de l'image sélectionnée
  Rect? _draft; // rectangle en cours de déplacement (pixels)
  (String, TextRectDto)? _moved; // dernière image déplacée, pour la garder sélectionnée
  final _focus = FocusNode();

  @override
  void didUpdateWidget(covariant ImageEditLayer old) {
    super.didUpdateWidget(old);
    if (old.images != widget.images) {
      _draft = null;
      final moved = _moved;
      if (moved != null) {
        // Après un déplacement, l'image change de place dans le flux : on la retrouve
        // par son nom et sa nouvelle position.
        for (final im in widget.images) {
          if (im.name == moved.$1 &&
              (im.rect.x - moved.$2.x).abs() < 0.5 &&
              (im.rect.y - moved.$2.y).abs() < 0.5) {
            _selected = im.placement;
          }
        }
        _moved = null;
      }
      if (!widget.images.any((i) => i.placement == _selected)) _selected = null;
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
    setState(() => _selected = null);
    await widget.onTransform(im, null);
  }

  @override
  Widget build(BuildContext context) {
    // Une page scannée (image pleine page) ne se manipule pas : elle bloquerait les clics.
    final images = widget.images.where((i) => i.coverage < 0.85).toList();
    if (images.isEmpty) return const SizedBox.shrink();
    final current = _current;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.delete): _delete,
        const SingleActivator(LogicalKeyboardKey.backspace): _delete,
        const SingleActivator(LogicalKeyboardKey.escape): () => setState(() => _selected = null),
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
    );
  }

  Widget _idle(PageImageDto im) {
    return Positioned.fromRect(
      rect: _rectOf(im),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Tooltip(
          message: 'Image ${im.pixelWidth}×${im.pixelHeight} px · cliquer pour la déplacer ou la redimensionner',
          waitDuration: const Duration(milliseconds: 900),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () {
              setState(() => _selected = im.placement);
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
    Widget corner(Alignment a) {
      // Coin opposé fixe pendant le redimensionnement.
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
              var w = (moving.dx - fixed.dx).abs().clamp(8.0, double.infinity);
              var h = (moving.dy - fixed.dy).abs().clamp(8.0, double.infinity);
              if (!HardwareKeyboard.instance.isShiftPressed) {
                // Proportions d'origine conservées.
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
                border: Border.all(color: DawalColors.brand, width: 1.5),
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
                color: _draft == null ? null : DawalColors.brand.withValues(alpha: 0.12),
                border: Border.all(color: DawalColors.brand, width: 1.5),
              ),
            ),
          ),
        ),
      ),
      for (final a in const [Alignment.topLeft, Alignment.topRight, Alignment.bottomLeft, Alignment.bottomRight])
        corner(a),
      // Petite barre d'actions au-dessus de l'image.
      Positioned(
        left: r.left,
        top: r.top - 38,
        child: Material(
          elevation: 3,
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
                onPressed: _delete,
                icon: const Icon(LucideIcons.trash2),
              ),
            ],
          ),
        ),
      ),
    ];
  }
}
