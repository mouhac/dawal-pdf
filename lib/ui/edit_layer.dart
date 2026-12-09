import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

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
