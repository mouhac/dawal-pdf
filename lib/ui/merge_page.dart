import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/tools.dart';
import 'common.dart';

/// Outil « Fusionner des fichiers » : on ajoute des PDF, on les ordonne, on fusionne.
class MergePage extends StatefulWidget {
  const MergePage({super.key});

  @override
  State<MergePage> createState() => _MergePageState();
}

class _MergePageState extends State<MergePage> {
  final _files = <String>[];
  bool _busy = false;

  Future<void> _addFiles() async {
    final picked = await openFiles(acceptedTypeGroups: const [pdfTypeGroup]);
    if (picked.isEmpty) return;
    setState(() => _files.addAll(picked.map((f) => f.path)));
  }

  Future<void> _merge() async {
    final target = await getSaveLocation(
      acceptedTypeGroups: const [pdfTypeGroup],
      suggestedName: 'fusion.pdf',
      confirmButtonText: 'Enregistrer',
    );
    if (target == null) return;
    var output = target.path;
    if (!output.toLowerCase().endsWith('.pdf')) output = '$output.pdf';

    setState(() => _busy = true);
    try {
      final pages = await mergePdfs(inputs: List.of(_files), output: output);
      if (mounted) showInfo(context, 'Fusion terminée : $pages page(s) → ${baseName(output)}');
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return ToolCard(
      title: 'Fusionner des fichiers',
      subtitle: 'Combinez plusieurs PDF en un seul document. Glissez les lignes pour changer l\'ordre.',
      child: Column(
        children: [
          Expanded(
            child: DecoratedBox(
              decoration: BoxDecoration(
                border: Border.all(color: scheme.outlineVariant),
                borderRadius: BorderRadius.circular(12),
              ),
              child: _files.isEmpty
                  ? Center(
                      child: TextButton.icon(
                        onPressed: _addFiles,
                        icon: const Icon(Icons.add),
                        label: const Text('Ajouter des fichiers PDF'),
                      ),
                    )
                  : ReorderableListView.builder(
                      padding: const EdgeInsets.all(8),
                      itemCount: _files.length,
                      onReorderItem: (from, to) => setState(() {
                        _files.insert(to, _files.removeAt(from));
                      }),
                      itemBuilder: (context, i) => ListTile(
                        key: ValueKey('${_files[i]}#$i'),
                        leading: CircleAvatar(child: Text('${i + 1}')),
                        title: Text(baseName(_files[i])),
                        subtitle: Text(_files[i], overflow: TextOverflow.ellipsis),
                        trailing: Padding(
                          padding: const EdgeInsets.only(right: 32),
                          child: IconButton(
                            tooltip: 'Retirer',
                            icon: const Icon(Icons.close),
                            onPressed: () => setState(() => _files.removeAt(i)),
                          ),
                        ),
                      ),
                    ),
            ),
          ),
          const SizedBox(height: 16),
          Row(
            children: [
              OutlinedButton.icon(
                onPressed: _busy ? null : _addFiles,
                icon: const Icon(Icons.add),
                label: const Text('Ajouter'),
              ),
              const SizedBox(width: 8),
              TextButton(
                onPressed: _busy || _files.isEmpty ? null : () => setState(_files.clear),
                child: const Text('Tout retirer'),
              ),
              const Spacer(),
              if (_busy)
                const Padding(padding: EdgeInsets.only(right: 16), child: CircularProgressIndicator()),
              FilledButton.icon(
                onPressed: _busy || _files.length < 2 ? null : _merge,
                icon: const Icon(Icons.merge_type),
                label: Text('Fusionner ${_files.length} fichier(s)'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
