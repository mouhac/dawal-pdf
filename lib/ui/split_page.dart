import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';

import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import 'widgets/common.dart';

enum SplitMode { ranges, every }

/// Outil « Diviser un document » : par plages (« 1-3, 5, 8- ») ou par paquets de N pages.
class SplitPage extends StatefulWidget {
  const SplitPage({super.key, this.initialFile});

  final String? initialFile;

  @override
  State<SplitPage> createState() => _SplitPageState();
}

class _SplitPageState extends State<SplitPage> {
  String? _input;
  int _pageCount = 0;
  SplitMode _mode = SplitMode.ranges;
  final _ranges = TextEditingController(text: '1-');
  final _every = TextEditingController(text: '1');
  String? _rangeError;
  bool _busy = false;
  List<String> _outputs = const [];

  @override
  void initState() {
    super.initState();
    final f = widget.initialFile;
    if (f != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _load(f);
      });
    }
  }

  @override
  void dispose() {
    _ranges.dispose();
    _every.dispose();
    super.dispose();
  }

  Future<void> _pickInput() async {
    final f = await pickPdf();
    if (f != null) await _load(f);
  }

  Future<void> _load(String path) async {
    setState(() => _busy = true);
    DawalDocument? doc;
    try {
      doc = await DawalDocument.open(path: path, engine: EngineChoice.auto);
      if (!mounted) return;
      final count = doc.pageCount;
      setState(() {
        _input = path;
        _pageCount = count;
        _outputs = const [];
        _ranges.text = '1-$count';
        _validate();
      });
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      doc?.dispose();
      if (mounted) setState(() => _busy = false);
    }
  }

  void _validate() {
    _rangeError = _pageCount == 0 ? null : validateRanges(ranges: _ranges.text, pageCount: _pageCount);
  }

  int? get _everyValue {
    final n = int.tryParse(_every.text);
    return (n != null && n > 0) ? n : null;
  }

  bool get _canRun =>
      !_busy && _input != null && (_mode == SplitMode.ranges ? _rangeError == null : _everyValue != null);

  Future<void> _run() async {
    final dir = await getDirectoryPath(confirmButtonText: 'Choisir ce dossier');
    if (dir == null || !mounted) return;
    setState(() => _busy = true);
    try {
      final outs = _mode == SplitMode.ranges
          ? await splitPdfByRanges(input: _input!, ranges: _ranges.text, outDir: dir)
          : await splitPdfEvery(input: _input!, every: _everyValue!, outDir: dir);
      if (!mounted) return;
      setState(() => _outputs = outs);
      showInfo(context, '${outs.length} fichier(s) créé(s) dans $dir');
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final app = AppScope.read(context);
    return ToolPage(
      tool: toolInfo(ToolKind.split),
      actions: [
        const Spacer(),
        if (_busy)
          const Padding(
            padding: EdgeInsets.only(right: 16),
            child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2.5)),
          ),
        FilledButton.icon(
          onPressed: _canRun ? _run : null,
          icon: const Icon(LucideIcons.scissors, size: 18),
          label: const Text('Diviser et enregistrer'),
        ),
      ],
      child: ListView(
        children: [
          Card(
            child: ListTile(
              contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              leading: const Icon(LucideIcons.fileText, size: 36, color: DawalColors.brand),
              title: Text(
                _input == null ? 'Aucun fichier choisi' : baseName(_input!),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              subtitle: Text(
                _input == null ? 'Choisissez le PDF à découper' : '$_pageCount pages',
                style: TextStyle(color: palette.muted),
              ),
              trailing: OutlinedButton(
                onPressed: _busy ? null : _pickInput,
                child: Text(_input == null ? 'Choisir un PDF' : 'Changer'),
              ),
            ),
          ),
          const SizedBox(height: 20),
          SegmentedButton<SplitMode>(
            segments: const [
              ButtonSegment(
                value: SplitMode.ranges,
                icon: Icon(LucideIcons.listOrdered),
                label: Text('Par plages de pages'),
              ),
              ButtonSegment(
                value: SplitMode.every,
                icon: Icon(LucideIcons.copy),
                label: Text('Toutes les N pages'),
              ),
            ],
            selected: {_mode},
            onSelectionChanged: _busy ? null : (s) => setState(() => _mode = s.first),
          ),
          const SizedBox(height: 20),
          if (_mode == SplitMode.ranges)
            TextField(
              controller: _ranges,
              enabled: !_busy && _input != null,
              decoration: InputDecoration(
                labelText: 'Plages de pages',
                helperText: 'Exemple : 1-3, 5, 8-   (un fichier par plage ; « 8- » = de la page 8 à la fin)',
                errorText: _rangeError,
                border: const OutlineInputBorder(),
              ),
              onChanged: (_) => setState(_validate),
            )
          else
            TextField(
              controller: _every,
              enabled: !_busy && _input != null,
              keyboardType: TextInputType.number,
              decoration: InputDecoration(
                labelText: 'Nombre de pages par fichier',
                errorText: _everyValue == null ? 'Entrez un nombre supérieur à 0' : null,
                border: const OutlineInputBorder(),
              ),
              onChanged: (_) => setState(() {}),
            ),
          if (_outputs.isNotEmpty) ...[
            const SizedBox(height: 28),
            Text('Fichiers créés', style: Theme.of(context).textTheme.titleMedium),
            const SizedBox(height: 8),
            Card(
              child: Column(
                children: [
                  for (final o in _outputs)
                    ListTile(
                      dense: true,
                      leading: const Icon(LucideIcons.fileText, color: DawalColors.brand),
                      title: Text(baseName(o), maxLines: 1, overflow: TextOverflow.ellipsis),
                      subtitle: Text(
                        o,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: palette.muted),
                      ),
                      trailing: TextButton(onPressed: _busy ? null : () => app.openDocument(o), child: const Text('Ouvrir')),
                    ),
                ],
              ),
            ),
          ],
        ],
      ),
    );
  }
}
