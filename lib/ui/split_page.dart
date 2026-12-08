import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'common.dart';

enum SplitMode { ranges, every }

/// Outil « Diviser un document » : par plages (« 1-3, 5, 8- ») ou par paquets de N pages.
class SplitPage extends StatefulWidget {
  const SplitPage({super.key});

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
  void dispose() {
    _ranges.dispose();
    _every.dispose();
    super.dispose();
  }

  Future<void> _pickInput() async {
    final f = await openFile(acceptedTypeGroups: const [pdfTypeGroup]);
    if (f == null) return;
    try {
      final doc = await DawalDocument.open(path: f.path, engine: EngineChoice.auto);
      setState(() {
        _input = f.path;
        _pageCount = doc.pageCount;
        _outputs = const [];
        _ranges.text = '1-${doc.pageCount}';
        _validate();
      });
    } catch (e) {
      if (mounted) showError(context, e);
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
    if (dir == null) return;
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
    return ToolCard(
      title: 'Diviser un document',
      subtitle: 'Créez plusieurs PDF à partir d\'un seul, par plages de pages ou par paquets.',
      child: ListView(
        children: [
          Card.outlined(
            child: ListTile(
              leading: const Icon(Icons.description_outlined),
              title: Text(_input == null ? 'Aucun fichier choisi' : baseName(_input!)),
              subtitle: _input == null ? null : Text('$_pageCount page(s)'),
              trailing: OutlinedButton(
                onPressed: _busy ? null : _pickInput,
                child: const Text('Choisir un PDF'),
              ),
            ),
          ),
          const SizedBox(height: 16),
          SegmentedButton<SplitMode>(
            segments: const [
              ButtonSegment(
                value: SplitMode.ranges,
                icon: Icon(Icons.format_list_numbered),
                label: Text('Par plages'),
              ),
              ButtonSegment(
                value: SplitMode.every,
                icon: Icon(Icons.view_module_outlined),
                label: Text('Toutes les N pages'),
              ),
            ],
            selected: {_mode},
            onSelectionChanged: (s) => setState(() => _mode = s.first),
          ),
          const SizedBox(height: 16),
          if (_mode == SplitMode.ranges)
            TextField(
              controller: _ranges,
              enabled: _input != null,
              decoration: InputDecoration(
                labelText: 'Plages de pages',
                helperText: 'Exemple : 1-3, 5, 8-   (un fichier par plage ; « 8- » = de 8 à la fin)',
                errorText: _rangeError,
                border: const OutlineInputBorder(),
              ),
              onChanged: (_) => setState(_validate),
            )
          else
            TextField(
              controller: _every,
              enabled: _input != null,
              keyboardType: TextInputType.number,
              decoration: InputDecoration(
                labelText: 'Nombre de pages par fichier',
                errorText: _everyValue == null ? 'Entrez un nombre supérieur à 0' : null,
                border: const OutlineInputBorder(),
              ),
              onChanged: (_) => setState(() {}),
            ),
          const SizedBox(height: 24),
          Row(
            children: [
              const Spacer(),
              if (_busy)
                const Padding(padding: EdgeInsets.only(right: 16), child: CircularProgressIndicator()),
              FilledButton.icon(
                onPressed: _canRun ? _run : null,
                icon: const Icon(Icons.call_split),
                label: const Text('Diviser'),
              ),
            ],
          ),
          if (_outputs.isNotEmpty) ...[
            const SizedBox(height: 24),
            Text('Fichiers créés', style: Theme.of(context).textTheme.titleMedium),
            for (final o in _outputs)
              ListTile(
                dense: true,
                leading: const Icon(Icons.picture_as_pdf_outlined),
                title: Text(baseName(o)),
                subtitle: Text(o),
              ),
          ],
        ],
      ),
    );
  }
}
