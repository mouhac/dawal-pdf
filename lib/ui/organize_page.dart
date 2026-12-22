import 'dart:typed_data';

import 'package:file_selector/file_selector.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'widgets/common.dart';

class _PageItem {
  _PageItem({
    required this.uid,
    required this.sourceIndex,
    required this.pageIndex,
    required this.width,
    required this.height,
    this.rotateDelta = 0,
    this.blank = false,
  });

  final int uid;
  final int sourceIndex;
  final int pageIndex;
  final double width;
  final double height;
  int rotateDelta;
  final bool blank;

  int get quarterTurns => ((rotateDelta ~/ 90) % 4 + 4) % 4;

  OrganizePageItemDto toDto() => OrganizePageItemDto(
    sourceIndex: sourceIndex,
    pageIndex: pageIndex,
    rotateDelta: rotateDelta,
    blank: blank,
    blankWidth: width,
    blankHeight: height,
  );
}

/// Outil « Organiser les pages » : supprimer, pivoter, dupliquer, extraire, insérer des
/// pages d'autres PDF ou des pages vierges, et réorganiser par glisser-déposer.
class OrganizePage extends StatefulWidget {
  const OrganizePage({super.key, this.initialFile});

  final String? initialFile;

  @override
  State<OrganizePage> createState() => _OrganizePageState();
}

class _OrganizePageState extends State<OrganizePage> {
  final _sources = <String>[];
  final _docs = <DawalDocument>[];
  final _items = <_PageItem>[];
  final _selected = <int>{}; // uids sélectionnés
  final _thumbs = <(int, int), Uint8List>{};
  final _loadingThumbs = <(int, int)>{};
  final _failedThumbs = <(int, int)>{};
  int _nextUid = 1;
  bool _busy = false;
  int? _dragFromIndex;

  @override
  void initState() {
    super.initState();
    final f = widget.initialFile;
    if (f != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _loadPrimary(f);
      });
    }
  }

  @override
  void dispose() {
    _disposeDocs();
    super.dispose();
  }

  void _disposeDocs() {
    for (final d in _docs) {
      d.dispose();
    }
    _docs.clear();
  }

  Future<void> _pickPrimary() async {
    final f = await pickPdf();
    if (f != null && mounted) await _loadPrimary(f);
  }

  Future<void> _loadPrimary(String path) async {
    setState(() => _busy = true);
    DawalDocument? doc;
    try {
      doc = await DawalDocument.open(path: path, engine: EngineChoice.auto);
      final count = doc.pageCount;
      final sizes = doc.pageSizes();
      if (!mounted) {
        doc.dispose();
        return;
      }
      _disposeDocs();
      _sources
        ..clear()
        ..add(path);
      _docs.add(doc);
      doc = null; // propriété transférée à _docs
      _thumbs.clear();
      _loadingThumbs.clear();
      _failedThumbs.clear();
      _selected.clear();
      _items.clear();
      for (var i = 0; i < count; i++) {
        final sz = sizes[i];
        _items.add(_PageItem(
          uid: _nextUid++,
          sourceIndex: 0,
          pageIndex: i,
          width: sz.width,
          height: sz.height,
        ));
      }
      setState(() {});
    } catch (e) {
      doc?.dispose();
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _insertPdf() async {
    if (_sources.isEmpty) {
      await _pickPrimary();
      return;
    }
    final path = await pickPdf();
    if (path == null || !mounted) return;
    setState(() => _busy = true);
    DawalDocument? doc;
    try {
      doc = await DawalDocument.open(path: path, engine: EngineChoice.auto);
      final count = doc.pageCount;
      final sizes = doc.pageSizes();
      if (!mounted) {
        doc.dispose();
        return;
      }
      final srcIdx = _sources.length;
      _sources.add(path);
      _docs.add(doc);
      doc = null; // propriété transférée à _docs
      final insertAt = _insertPosition();
      final added = <_PageItem>[
        for (var i = 0; i < count; i++)
          _PageItem(
            uid: _nextUid++,
            sourceIndex: srcIdx,
            pageIndex: i,
            width: sizes[i].width,
            height: sizes[i].height,
          ),
      ];
      setState(() => _items.insertAll(insertAt, added));
      showInfo(context, '${added.length} page(s) insérée(s) depuis ${baseName(path)}');
    } catch (e) {
      doc?.dispose();
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  int _insertPosition() {
    if (_selected.isEmpty) return _items.length;
    var last = -1;
    for (var i = 0; i < _items.length; i++) {
      if (_selected.contains(_items[i].uid)) last = i;
    }
    return last >= 0 ? last + 1 : _items.length;
  }

  void _insertBlank() {
    if (_items.isEmpty) return;
    final refIdx = (_insertPosition() - 1).clamp(0, _items.length - 1);
    final ref = _items[refIdx];
    final item = _PageItem(
      uid: _nextUid++,
      sourceIndex: 0,
      pageIndex: 0,
      width: ref.width,
      height: ref.height,
      blank: true,
    );
    setState(() => _items.insert(_insertPosition(), item));
  }

  void _ensureThumb(int sourceIndex, int pageIndex) {
    final key = (sourceIndex, pageIndex);
    if (_thumbs.containsKey(key) || _loadingThumbs.contains(key) || _failedThumbs.contains(key)) return;
    if (sourceIndex >= _docs.length) return;
    final doc = _docs[sourceIndex];
    _loadingThumbs.add(key);
    doc.renderThumbnail(index: pageIndex, maxWidth: 240).then(
      (img) {
        if (!mounted || sourceIndex >= _docs.length || _docs[sourceIndex] != doc) return;
        _loadingThumbs.remove(key);
        setState(() => _thumbs[key] = img.png);
      },
      onError: (Object _) {
        if (!mounted || sourceIndex >= _docs.length || _docs[sourceIndex] != doc) return;
        _loadingThumbs.remove(key);
        setState(() => _failedThumbs.add(key));
      },
    );
  }

  void _toggleSelect(int uid) {
    setState(() {
      if (!_selected.remove(uid)) _selected.add(uid);
    });
  }

  void _toggleSelectAll() {
    setState(() {
      if (_selected.length == _items.length) {
        _selected.clear();
      } else {
        _selected
          ..clear()
          ..addAll(_items.map((e) => e.uid));
      }
    });
  }

  void _rotateSelected(int delta) {
    if (_selected.isEmpty) return;
    setState(() {
      for (final item in _items) {
        if (_selected.contains(item.uid)) {
          item.rotateDelta = (item.rotateDelta + delta) % 360;
        }
      }
    });
  }

  void _rotateOne(int index, int delta) {
    setState(() {
      _items[index].rotateDelta = (_items[index].rotateDelta + delta) % 360;
    });
  }

  void _duplicateSelected() {
    if (_selected.isEmpty) return;
    setState(() {
      for (var i = _items.length - 1; i >= 0; i--) {
        final it = _items[i];
        if (_selected.contains(it.uid)) {
          _items.insert(
            i + 1,
            _PageItem(
              uid: _nextUid++,
              sourceIndex: it.sourceIndex,
              pageIndex: it.pageIndex,
              width: it.width,
              height: it.height,
              rotateDelta: it.rotateDelta,
              blank: it.blank,
            ),
          );
        }
      }
    });
  }

  void _deleteSelected() {
    if (_selected.isEmpty || _selected.length >= _items.length) return;
    setState(() {
      _items.removeWhere((e) => _selected.contains(e.uid));
      _selected.clear();
    });
  }

  void _deleteOne(int index) {
    if (_items.length <= 1) return;
    setState(() {
      final removed = _items.removeAt(index);
      _selected.remove(removed.uid);
    });
  }

  void _moveItem(int from, int to) {
    if (from == to || from < 0 || to < 0 || from >= _items.length || to >= _items.length) return;
    setState(() {
      final item = _items.removeAt(from);
      _items.insert(to, item);
    });
  }

  String _suggestedName(String suffix) {
    if (_sources.isEmpty) return 'document$suffix.pdf';
    final name = baseName(_sources.first);
    final stem = name.toLowerCase().endsWith('.pdf') ? name.substring(0, name.length - 4) : name;
    return '$stem$suffix.pdf';
  }

  Future<void> _save({required bool onlySelected}) async {
    final subset = onlySelected ? _items.where((e) => _selected.contains(e.uid)).toList() : _items;
    if (subset.isEmpty) return;
    final target = await getSaveLocation(
      acceptedTypeGroups: const [pdfTypeGroup],
      suggestedName: _suggestedName(onlySelected ? '_extrait' : '_organise'),
      confirmButtonText: 'Enregistrer',
    );
    if (target == null || !mounted) return;
    var output = target.path;
    if (!output.toLowerCase().endsWith('.pdf')) output = '$output.pdf';

    setState(() => _busy = true);
    try {
      final count = await organizePdf(
        sources: List.of(_sources),
        pages: subset.map((e) => e.toDto()).toList(),
        output: output,
      );
      if (!mounted) return;
      final app = AppScope.read(context);
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            onlySelected
                ? 'Extraction terminée : $count page(s) → ${baseName(output)}'
                : 'Document enregistré : $count page(s) → ${baseName(output)}',
          ),
          action: SnackBarAction(
            label: 'Ouvrir',
            onPressed: () => app.openDocument(output),
          ),
        ),
      );
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final tool = toolInfo(ToolKind.organize);
    final hasFile = _items.isNotEmpty;
    final hasSelection = _selected.isNotEmpty;
    final canDeleteSelected = hasSelection && _selected.length < _items.length;

    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 20, 24, 20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              ToolIcon(tool, size: 28),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(tool.title, style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w700)),
                    Text(
                      _sources.isEmpty
                          ? tool.description
                          : '${baseName(_sources.first)} · ${_items.length} page${_items.length > 1 ? 's' : ''}'
                              '${hasSelection ? ' · ${_selected.length} sélectionnée(s)' : ''}',
                      style: TextStyle(color: palette.muted, fontSize: 13.5),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              OutlinedButton.icon(
                onPressed: _busy ? null : _pickPrimary,
                icon: const Icon(LucideIcons.folderOpen, size: 17),
                label: Text(_sources.isEmpty ? 'Choisir un PDF' : 'Changer de PDF'),
              ),
              if (hasFile) ...[
                const SizedBox(width: 8),
                FilledButton.icon(
                  onPressed: _busy ? null : () => _save(onlySelected: false),
                  icon: const Icon(LucideIcons.save, size: 17),
                  label: const Text('Enregistrer sous…'),
                ),
              ],
            ],
          ),
          if (hasFile) ...[
            const SizedBox(height: 14),
            Material(
              color: palette.surface,
              borderRadius: BorderRadius.circular(10),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                child: Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    TextButton.icon(
                      onPressed: _busy ? null : _toggleSelectAll,
                      icon: Icon(
                        _selected.length == _items.length ? LucideIcons.squareCheck : LucideIcons.square,
                        size: 17,
                      ),
                      label: Text(_selected.length == _items.length ? 'Tout désélectionner' : 'Tout sélectionner'),
                    ),
                    TextButton.icon(
                      onPressed: _busy ? null : _insertPdf,
                      icon: const Icon(LucideIcons.filePlus, size: 17),
                      label: const Text('Insérer un PDF…'),
                    ),
                    TextButton.icon(
                      onPressed: _busy ? null : _insertBlank,
                      icon: const Icon(LucideIcons.file, size: 17),
                      label: const Text('Page vierge'),
                    ),
                    const SizedBox(width: 8),
                    IconButton(
                      tooltip: 'Pivoter la sélection à gauche (-90°)',
                      onPressed: _busy || !hasSelection ? null : () => _rotateSelected(-90),
                      icon: const Icon(LucideIcons.rotateCcw, size: 18),
                    ),
                    IconButton(
                      tooltip: 'Pivoter la sélection à droite (+90°)',
                      onPressed: _busy || !hasSelection ? null : () => _rotateSelected(90),
                      icon: const Icon(LucideIcons.rotateCw, size: 18),
                    ),
                    IconButton(
                      tooltip: 'Dupliquer la sélection',
                      onPressed: _busy || !hasSelection ? null : _duplicateSelected,
                      icon: const Icon(LucideIcons.copy, size: 18),
                    ),
                    TextButton.icon(
                      onPressed: _busy || !hasSelection ? null : () => _save(onlySelected: true),
                      icon: const Icon(LucideIcons.fileOutput, size: 17),
                      label: const Text('Extraire…'),
                    ),
                    IconButton(
                      tooltip: canDeleteSelected
                          ? 'Supprimer la sélection'
                          : 'Gardez au moins une page dans le document',
                      onPressed: _busy || !canDeleteSelected ? null : _deleteSelected,
                      icon: const Icon(LucideIcons.trash2, size: 18),
                    ),
                    if (_busy)
                      const Padding(
                        padding: EdgeInsets.only(left: 8),
                        child: SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2)),
                      ),
                  ],
                ),
              ),
            ),
          ],
          const SizedBox(height: 16),
          Expanded(
            child: !hasFile
                ? Card(
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: _busy ? null : _pickPrimary,
                      child: Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(LucideIcons.layoutGrid, size: 72, color: palette.muted),
                            const SizedBox(height: 16),
                            const Text('Choisissez un PDF pour organiser ses pages', style: TextStyle(fontSize: 17)),
                            const SizedBox(height: 6),
                            Padding(
                              padding: const EdgeInsets.symmetric(horizontal: 24),
                              child: Text(
                                'Glissez-déposez les miniatures pour réordonner, pivotez, supprimez, extrayez ou insérez des pages.',
                                textAlign: TextAlign.center,
                                style: TextStyle(color: palette.muted),
                              ),
                            ),
                            const SizedBox(height: 20),
                            FilledButton(
                              onPressed: _busy ? null : _pickPrimary,
                              child: const Text('Sélectionner un PDF'),
                            ),
                          ],
                        ),
                      ),
                    ),
                  )
                : GridView.builder(
                    gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
                      maxCrossAxisExtent: 210,
                      mainAxisSpacing: 14,
                      crossAxisSpacing: 14,
                      childAspectRatio: 0.72,
                    ),
                    itemCount: _items.length,
                    itemBuilder: (context, i) => _buildPageCard(i),
                  ),
          ),
        ],
      ),
    );
  }

  Widget _buildPageCard(int index) {
    final item = _items[index];
    final selected = _selected.contains(item.uid);
    final palette = DawalPalette.of(context);
    if (!item.blank) _ensureThumb(item.sourceIndex, item.pageIndex);
    final thumb = item.blank ? null : _thumbs[(item.sourceIndex, item.pageIndex)];
    final thumbFailed = !item.blank && _failedThumbs.contains((item.sourceIndex, item.pageIndex));
    final rotDeg = ((item.rotateDelta % 360) + 360) % 360;
    final rawW = item.width > 0 ? item.width : 595.0;
    final rawH = item.height > 0 ? item.height : 842.0;
    final blankAspect = item.quarterTurns.isOdd ? (rawH / rawW) : (rawW / rawH);

    final card = _PageTile(
      index: index,
      total: _items.length,
      selected: selected,
      blank: item.blank,
      blankAspect: blankAspect,
      extraSource: item.sourceIndex > 0 ? baseName(_sources[item.sourceIndex]) : null,
      rotDeg: rotDeg,
      quarterTurns: item.quarterTurns,
      thumb: thumb,
      thumbFailed: thumbFailed,
      onToggleSelect: () => _toggleSelect(item.uid),
      onRotateLeft: _busy ? null : () => _rotateOne(index, -90),
      onRotateRight: _busy ? null : () => _rotateOne(index, 90),
      onMoveLeft: _busy || index == 0 ? null : () => _moveItem(index, index - 1),
      onMoveRight: _busy || index == _items.length - 1 ? null : () => _moveItem(index, index + 1),
      onDelete: _busy || _items.length <= 1 ? null : () => _deleteOne(index),
    );

    return DragTarget<int>(
      onWillAcceptWithDetails: (details) => !_busy && details.data != index,
      onAcceptWithDetails: (details) => _moveItem(details.data, index),
      builder: (context, candidates, _) {
        final dropHighlight = candidates.isNotEmpty;
        return Draggable<int>(
          data: index,
          maxSimultaneousDrags: _busy ? 0 : 1,
          onDragStarted: () {
            if (mounted) setState(() => _dragFromIndex = index);
          },
          onDragEnd: (_) {
            if (mounted) setState(() => _dragFromIndex = null);
          },
          feedback: Material(
            elevation: 8,
            borderRadius: BorderRadius.circular(10),
            child: SizedBox(width: 170, height: 225, child: Opacity(opacity: 0.9, child: card)),
          ),
          childWhenDragging: Opacity(opacity: 0.35, child: card),
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 120),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(10),
              border: Border.all(
                color: dropHighlight
                    ? DawalColors.brand
                    : selected
                        ? DawalColors.brand
                        : palette.border,
                width: dropHighlight || selected ? 2 : 1,
              ),
              color: selected ? DawalColors.brand.withValues(alpha: 0.08) : palette.surface,
            ),
            child: Opacity(opacity: _dragFromIndex == index ? 0.5 : 1.0, child: card),
          ),
        );
      },
    );
  }
}

class _PageTile extends StatelessWidget {
  const _PageTile({
    required this.index,
    required this.total,
    required this.selected,
    required this.blank,
    required this.blankAspect,
    required this.extraSource,
    required this.rotDeg,
    required this.quarterTurns,
    required this.thumb,
    required this.thumbFailed,
    required this.onToggleSelect,
    required this.onRotateLeft,
    required this.onRotateRight,
    required this.onMoveLeft,
    required this.onMoveRight,
    required this.onDelete,
  });

  final int index;
  final int total;
  final bool selected;
  final bool blank;
  final double blankAspect;
  final String? extraSource;
  final int rotDeg;
  final int quarterTurns;
  final Uint8List? thumb;
  final bool thumbFailed;
  final VoidCallback onToggleSelect;
  final VoidCallback? onRotateLeft;
  final VoidCallback? onRotateRight;
  final VoidCallback? onMoveLeft;
  final VoidCallback? onMoveRight;
  final VoidCallback? onDelete;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return InkWell(
      borderRadius: BorderRadius.circular(9),
      onTap: onToggleSelect,
      child: Padding(
        padding: const EdgeInsets.all(8),
        child: Column(
          children: [
            Row(
              children: [
                Icon(
                  selected ? LucideIcons.squareCheck : LucideIcons.square,
                  size: 16,
                  color: selected ? DawalColors.brand : palette.muted,
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    'Page ${index + 1}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                  ),
                ),
                if (rotDeg != 0) ...[
                  const SizedBox(width: 6),
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
                    decoration: BoxDecoration(
                      color: DawalColors.brand.withValues(alpha: 0.16),
                      borderRadius: BorderRadius.circular(6),
                    ),
                    child: Text(
                      '$rotDeg°',
                      style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w600, color: DawalColors.brand),
                    ),
                  ),
                ],
              ],
            ),
            const SizedBox(height: 6),
            Expanded(
              child: Center(
                child: blank
                    ? AspectRatio(
                        aspectRatio: blankAspect,
                        child: Container(
                          decoration: BoxDecoration(
                            color: Colors.white,
                            border: Border.all(color: palette.border),
                            borderRadius: BorderRadius.circular(3),
                          ),
                          alignment: Alignment.center,
                          child: Text('Page vierge', style: TextStyle(color: Colors.grey.shade600, fontSize: 11)),
                        ),
                      )
                    : thumbFailed
                        ? Icon(LucideIcons.fileWarning, size: 32, color: palette.muted)
                        : thumb == null
                            ? const SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2))
                            : RotatedBox(
                                quarterTurns: quarterTurns,
                                child: Container(
                                  decoration: BoxDecoration(
                                    color: Colors.white,
                                    boxShadow: const [BoxShadow(color: Color(0x26000000), blurRadius: 4, offset: Offset(0, 1))],
                                  ),
                                  child: Image.memory(thumb!, fit: BoxFit.contain, gaplessPlayback: true),
                                ),
                              ),
              ),
            ),
            if (extraSource != null) ...[
              const SizedBox(height: 4),
              Text(
                extraSource!,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: 10.5, color: palette.muted),
              ),
            ],
            const SizedBox(height: 4),
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
              children: [
                _MiniIconBtn(tooltip: 'Déplacer avant', icon: LucideIcons.chevronLeft, onPressed: onMoveLeft),
                _MiniIconBtn(tooltip: 'Pivoter -90°', icon: LucideIcons.rotateCcw, onPressed: onRotateLeft),
                _MiniIconBtn(tooltip: 'Pivoter +90°', icon: LucideIcons.rotateCw, onPressed: onRotateRight),
                _MiniIconBtn(tooltip: 'Déplacer après', icon: LucideIcons.chevronRight, onPressed: onMoveRight),
                _MiniIconBtn(tooltip: 'Supprimer', icon: LucideIcons.trash2, onPressed: onDelete),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _MiniIconBtn extends StatelessWidget {
  const _MiniIconBtn({required this.tooltip, required this.icon, required this.onPressed});

  final String tooltip;
  final IconData icon;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: InkWell(
        borderRadius: BorderRadius.circular(4),
        onTap: onPressed,
        child: Padding(
          padding: const EdgeInsets.all(4),
          child: Icon(
            icon,
            size: 15,
            color: onPressed == null ? Theme.of(context).disabledColor : null,
          ),
        ),
      ),
    );
  }
}
