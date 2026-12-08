import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/document.dart';
import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';

import 'package:lucide_icons_flutter/lucide_icons.dart';

import 'widgets/common.dart';
import 'page_cache.dart';

/// 1 point PDF = 1/72 pouce ; Windows affiche 96 px logiques par pouce à 100 %.
const double _ptToPx = 96 / 72;
const double _pageGap = 16;
const _zoomSteps = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

class ViewerPage extends StatefulWidget {
  const ViewerPage({super.key, required this.path});

  final String path;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> {
  DawalDocument? _doc;
  List<PageSizeDto> _sizes = const [];
  PageImageCache? _cache;
  bool _loading = true;
  Object? _openError;

  double _zoom = 1.0;
  bool _fitWidth = true;
  double _viewportWidth = 800;
  int _currentPage = 0;
  bool _showThumbnails = true;

  final _scroll = ScrollController();
  final _pageField = TextEditingController(text: '1');
  final _focus = FocusNode();

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_onScroll);
    WidgetsBinding.instance.addPostFrameCallback((_) => _open(widget.path));
  }

  @override
  void dispose() {
    _scroll.dispose();
    _pageField.dispose();
    _focus.dispose();
    super.dispose();
  }

  // ---------- Ouverture ----------

  Future<void> _open(String path, {EngineChoice engine = EngineChoice.auto}) async {
    setState(() {
      _loading = true;
      _openError = null;
    });
    try {
      final doc = await DawalDocument.open(path: path, engine: engine);
      if (!mounted) return;
      setState(() {
        _doc = doc;
        _sizes = doc.pageSizes();
        _cache = PageImageCache(doc);
        _currentPage = 0;
        _pageField.text = '1';
        _fitWidth = true;
      });
      if (_scroll.hasClients) _scroll.jumpTo(0);
      _focus.requestFocus();
      AppScope.read(context).documentOpened(path, doc.pageCount);
    } catch (e) {
      if (mounted) setState(() => _openError = e);
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  // ---------- Géométrie ----------

  double get _maxPageWidthPt => _sizes.isEmpty ? 612 : _sizes.map((s) => s.width).reduce(math.max);

  double get _effectiveZoom {
    if (!_fitWidth) return _zoom;
    final z = (_viewportWidth - 2 * _pageGap) / (_maxPageWidthPt * _ptToPx);
    return z.clamp(0.1, 8.0);
  }

  Size _pageSizePx(int i) {
    final s = _sizes[i];
    final f = _effectiveZoom * _ptToPx;
    return Size(s.width * f, s.height * f);
  }

  double _offsetOfPage(int index) {
    var y = 0.0;
    for (var i = 0; i < index; i++) {
      y += _pageSizePx(i).height + _pageGap;
    }
    return y;
  }

  void _onScroll() {
    if (_sizes.isEmpty) return;
    final probe = _scroll.offset + 100;
    var y = 0.0;
    var page = _sizes.length - 1;
    for (var i = 0; i < _sizes.length; i++) {
      y += _pageSizePx(i).height + _pageGap;
      if (y > probe) {
        page = i;
        break;
      }
    }
    if (page != _currentPage) {
      setState(() {
        _currentPage = page;
        _pageField.text = '${page + 1}';
      });
    }
  }

  void _goToPage(int index) {
    if (_sizes.isEmpty) return;
    final i = index.clamp(0, _sizes.length - 1);
    _scroll.animateTo(
      math.min(_offsetOfPage(i), _scroll.position.maxScrollExtent),
      duration: const Duration(milliseconds: 220),
      curve: Curves.easeOutCubic,
    );
  }

  // ---------- Zoom ----------

  void _setZoom(double z) {
    // On garde la page courante à l'écran quand on change de zoom.
    final page = _currentPage;
    setState(() {
      _fitWidth = false;
      _zoom = z.clamp(0.1, 8.0);
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_scroll.hasClients) _scroll.jumpTo(math.min(_offsetOfPage(page), _scroll.position.maxScrollExtent));
    });
  }

  void _zoomIn() =>
      _setZoom(_zoomSteps.firstWhere((z) => z > _effectiveZoom + 0.01, orElse: () => _zoomSteps.last));

  void _zoomOut() =>
      _setZoom(_zoomSteps.lastWhere((z) => z < _effectiveZoom - 0.01, orElse: () => _zoomSteps.first));

  void _toggleFit() => setState(() => _fitWidth = true);

  // ---------- UI ----------

  @override
  Widget build(BuildContext context) {
    final ctrl = SingleActivator.new;
    return CallbackShortcuts(
      bindings: {
        ctrl(LogicalKeyboardKey.equal, control: true): _zoomIn,
        ctrl(LogicalKeyboardKey.add, control: true): _zoomIn,
        ctrl(LogicalKeyboardKey.numpadAdd, control: true): _zoomIn,
        ctrl(LogicalKeyboardKey.minus, control: true): _zoomOut,
        ctrl(LogicalKeyboardKey.numpadSubtract, control: true): _zoomOut,
        ctrl(LogicalKeyboardKey.digit0, control: true): _toggleFit,
        ctrl(LogicalKeyboardKey.home, control: true): () => _goToPage(0),
        ctrl(LogicalKeyboardKey.end, control: true): () => _goToPage(_sizes.length - 1),
      },
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: Column(
          children: [
            _toolbar(context),
            Expanded(child: _body(context)),
          ],
        ),
      ),
    );
  }

  Widget _toolbar(BuildContext context) {
    final palette = DawalPalette.of(context);
    final doc = _doc;
    Widget sep() => Container(
      width: 1,
      height: 24,
      margin: const EdgeInsets.symmetric(horizontal: 8),
      color: palette.border,
    );
    return Container(
      height: 48,
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(bottom: BorderSide(color: palette.border)),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: Row(
        children: [
          IconButton(
            tooltip: 'Miniatures des pages',
            isSelected: _showThumbnails,
            onPressed: doc == null ? null : () => setState(() => _showThumbnails = !_showThumbnails),
            icon: const Icon(LucideIcons.panelLeft),
            selectedIcon: const Icon(LucideIcons.panelLeft),
          ),
          if (doc != null) ...[
            sep(),
            _ToolbarAction(
              tool: toolInfo(ToolKind.split),
              label: 'Diviser',
              onTap: () => AppScope.read(context).openTool(ToolKind.split, initialFile: widget.path),
            ),
            _ToolbarAction(
              tool: toolInfo(ToolKind.merge),
              label: 'Fusionner',
              onTap: () => AppScope.read(context).openTool(ToolKind.merge),
            ),
            const Spacer(),
            IconButton(
              tooltip: 'Page précédente',
              onPressed: _currentPage > 0 ? () => _goToPage(_currentPage - 1) : null,
              icon: const Icon(LucideIcons.chevronUp),
            ),
            SizedBox(
              width: 54,
              height: 34,
              child: TextField(
                controller: _pageField,
                textAlign: TextAlign.center,
                style: const TextStyle(fontSize: 14),
                decoration: InputDecoration(
                  isDense: true,
                  contentPadding: const EdgeInsets.symmetric(vertical: 8),
                  border: OutlineInputBorder(borderRadius: BorderRadius.circular(6)),
                ),
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                onSubmitted: (v) => _goToPage((int.tryParse(v) ?? 1) - 1),
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Text('sur ${_sizes.length}', style: TextStyle(color: palette.muted)),
            ),
            IconButton(
              tooltip: 'Page suivante',
              onPressed: _currentPage < _sizes.length - 1 ? () => _goToPage(_currentPage + 1) : null,
              icon: const Icon(LucideIcons.chevronDown),
            ),
            sep(),
            IconButton(
              tooltip: 'Zoom arrière (Ctrl -)',
              onPressed: _zoomOut,
              icon: const Icon(LucideIcons.zoomOut),
            ),
            SizedBox(
              width: 58,
              child: Text('${(_effectiveZoom * 100).round()} %', textAlign: TextAlign.center),
            ),
            IconButton(
              tooltip: 'Zoom avant (Ctrl +)',
              onPressed: _zoomIn,
              icon: const Icon(LucideIcons.zoomIn),
            ),
            IconButton(
              tooltip: 'Ajuster à la largeur (Ctrl 0)',
              isSelected: _fitWidth,
              onPressed: _toggleFit,
              icon: const Icon(LucideIcons.moveHorizontal),
            ),
            sep(),
            _EngineMenu(
              label: doc.engineLabel,
              onSelected: (e) => _open(widget.path, engine: e),
            ),
          ] else
            const Spacer(),
        ],
      ),
    );
  }

  Widget _body(BuildContext context) {
    if (_loading) return const Center(child: CircularProgressIndicator());
    final doc = _doc;
    if (doc == null) return _ErrorState(error: _openError, onRetry: () => _open(widget.path));
    return Row(
      children: [
        if (_showThumbnails) ...[
          SizedBox(
            width: 190,
            child: _Thumbnails(cache: _cache!, sizes: _sizes, current: _currentPage, onTap: _goToPage),
          ),
          const VerticalDivider(width: 1),
        ],
        Expanded(
          child: LayoutBuilder(
            builder: (context, constraints) {
              if (constraints.maxWidth != _viewportWidth) {
                _viewportWidth = constraints.maxWidth;
              }
              final dpr = MediaQuery.devicePixelRatioOf(context);
              final renderScale = _effectiveZoom * _ptToPx * dpr;
              return Listener(
                // Ctrl + molette = zoom, comme dans Acrobat.
                onPointerSignal: (event) {
                  if (event is PointerScrollEvent && HardwareKeyboard.instance.isControlPressed) {
                    event.scrollDelta.dy < 0 ? _zoomIn() : _zoomOut();
                  }
                },
                child: ColoredBox(
                  color: DawalPalette.of(context).background,
                  child: Scrollbar(
                    controller: _scroll,
                    thumbVisibility: true,
                    child: ListView.builder(
                      controller: _scroll,
                      padding: const EdgeInsets.symmetric(vertical: _pageGap / 2),
                      itemCount: _sizes.length,
                      itemExtentBuilder: (i, _) =>
                          i < _sizes.length ? _pageSizePx(i).height + _pageGap : null,
                      itemBuilder: (context, i) {
                        final size = _pageSizePx(i);
                        return Center(
                          child: SizedBox(
                            width: size.width,
                            height: size.height,
                            child: _PageTile(cache: _cache!, index: i, scale: renderScale),
                          ),
                        );
                      },
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}

/// Une page : affiche l'image en cache ou la demande à Rust.
class _PageTile extends StatefulWidget {
  const _PageTile({required this.cache, required this.index, required this.scale});

  final PageImageCache cache;
  final int index;
  final double scale;

  @override
  State<_PageTile> createState() => _PageTileState();
}

class _PageTileState extends State<_PageTile> {
  Uint8List? _png;
  Object? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(covariant _PageTile old) {
    super.didUpdateWidget(old);
    if (old.index != widget.index ||
        old.cache != widget.cache ||
        PageImageCache.quantize(old.scale) != PageImageCache.quantize(widget.scale)) {
      _load(); // on garde l'ancienne image affichée pendant le nouveau rendu
    }
  }

  void _load() {
    final index = widget.index;
    final scale = PageImageCache.quantize(widget.scale);
    final hit = widget.cache.peek(index, scale);
    if (hit != null) {
      _png = hit;
      return;
    }
    widget.cache
        .page(index, scale)
        .then(
          (png) {
            if (mounted && widget.index == index) setState(() => _png = png);
          },
          onError: (Object e) {
            if (mounted) setState(() => _error = e);
          },
        );
  }

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: const BoxDecoration(
        color: Colors.white,
        boxShadow: [BoxShadow(color: Color(0x33000000), blurRadius: 6, offset: Offset(0, 2))],
      ),
      child: _error != null
          ? Center(child: Text('Erreur de rendu : ${errorText(_error!)}', textAlign: TextAlign.center))
          : _png == null
          ? const Center(
              child: SizedBox.square(dimension: 28, child: CircularProgressIndicator(strokeWidth: 2)),
            )
          : Image.memory(_png!, fit: BoxFit.fill, gaplessPlayback: true, filterQuality: FilterQuality.medium),
    );
  }
}

class _Thumbnails extends StatelessWidget {
  const _Thumbnails({required this.cache, required this.sizes, required this.current, required this.onTap});

  final PageImageCache cache;
  final List<PageSizeDto> sizes;
  final int current;
  final ValueChanged<int> onTap;

  static const double _thumbWidth = 140;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final dpr = MediaQuery.devicePixelRatioOf(context);
    return ColoredBox(
      color: DawalPalette.of(context).surface,
      child: ListView.builder(
        padding: const EdgeInsets.symmetric(vertical: 12),
        itemCount: sizes.length,
        itemBuilder: (context, i) {
          final s = sizes[i];
          final h = _thumbWidth * s.height / s.width;
          final selected = i == current;
          return Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: InkWell(
              onTap: () => onTap(i),
              borderRadius: BorderRadius.circular(6),
              child: Column(
                children: [
                  Container(
                    width: _thumbWidth,
                    height: h,
                    decoration: BoxDecoration(
                      color: Colors.white,
                      border: Border.all(
                        color: selected ? scheme.primary : scheme.outlineVariant,
                        width: selected ? 3 : 1,
                      ),
                    ),
                    child: FutureBuilder<Uint8List>(
                      future: cache.thumbnail(i, (_thumbWidth * dpr).round()),
                      initialData: cache.peekThumbnail(i, (_thumbWidth * dpr).round()),
                      builder: (context, snap) => snap.hasData
                          ? Image.memory(snap.data!, fit: BoxFit.fill, gaplessPlayback: true)
                          : const SizedBox.shrink(),
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    '${i + 1}',
                    style: TextStyle(fontWeight: selected ? FontWeight.bold : FontWeight.normal),
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }
}

class _ErrorState extends StatelessWidget {
  const _ErrorState({required this.error, required this.onRetry});

  final Object? error;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(LucideIcons.fileX, size: 80, color: DawalColors.brand),
            const SizedBox(height: 16),
            Text('Impossible d\'ouvrir ce document', style: Theme.of(context).textTheme.titleLarge),
            const SizedBox(height: 8),
            Text(
              error == null ? '' : errorText(error!),
              textAlign: TextAlign.center,
              style: TextStyle(color: palette.muted),
            ),
            const SizedBox(height: 20),
            OutlinedButton(onPressed: onRetry, child: const Text('Réessayer')),
          ],
        ),
      ),
    );
  }
}

/// Bouton d'outil compact dans la barre du lecteur (icône colorée + libellé).
class _ToolbarAction extends StatelessWidget {
  const _ToolbarAction({required this.tool, required this.label, required this.onTap});

  final ToolInfo tool;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tool.title,
      child: TextButton.icon(
        onPressed: onTap,
        icon: ToolIcon(tool, size: 20),
        label: Text(label),
        style: TextButton.styleFrom(foregroundColor: Theme.of(context).colorScheme.onSurface),
      ),
    );
  }
}

class _EngineMenu extends StatelessWidget {
  const _EngineMenu({required this.label, required this.onSelected});

  final String label;
  final ValueChanged<EngineChoice> onSelected;

  @override
  Widget build(BuildContext context) {
    final pdfium = pdfiumAvailable();
    return PopupMenuButton<EngineChoice>(
      tooltip: 'Moteur de rendu',
      onSelected: onSelected,
      itemBuilder: (_) => [
        const PopupMenuItem(value: EngineChoice.hayro, child: Text('hayro (Rust, par défaut)')),
        PopupMenuItem(
          value: EngineChoice.pdfium,
          enabled: pdfium,
          child: Text(pdfium ? 'PDFium (secours)' : 'PDFium : pdfium.dll introuvable'),
        ),
      ],
      child: Chip(
        avatar: const Icon(LucideIcons.cpu, size: 16),
        label: Text(label),
        visualDensity: VisualDensity.compact,
      ),
    );
  }
}
