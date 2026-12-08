import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import '../src/rust/api/tools.dart';
import 'widgets/common.dart';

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
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('Fusion terminée : $pages pages → ${baseName(output)}'),
          action: SnackBarAction(
            label: 'Ouvrir',
            onPressed: () => AppScope.read(context).openDocument(output),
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
    return ToolPage(
      tool: toolInfo(ToolKind.merge),
      actions: [
        OutlinedButton.icon(
          onPressed: _busy ? null : _addFiles,
          icon: const Icon(LucideIcons.plus, size: 18),
          label: const Text('Ajouter des fichiers'),
        ),
        const SizedBox(width: 8),
        TextButton(
          onPressed: _busy || _files.isEmpty ? null : () => setState(_files.clear),
          child: const Text('Tout retirer'),
        ),
        const Spacer(),
        if (_busy)
          const Padding(
            padding: EdgeInsets.only(right: 16),
            child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2.5)),
          ),
        FilledButton.icon(
          onPressed: _busy || _files.length < 2 ? null : _merge,
          icon: const Icon(LucideIcons.combine, size: 18, color: Colors.white),
          label: Text(
            _files.length < 2 ? 'Ajoutez au moins 2 fichiers' : 'Fusionner ${_files.length} fichiers',
          ),
        ),
      ],
      child: Card(
        clipBehavior: Clip.antiAlias,
        child: _files.isEmpty
            ? InkWell(
                onTap: _addFiles,
                child: Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(LucideIcons.files, size: 72, color: palette.muted),
                      const SizedBox(height: 16),
                      const Text('Ajoutez les PDF à combiner', style: TextStyle(fontSize: 17)),
                      const SizedBox(height: 6),
                      Text(
                        'Vous pourrez ensuite les glisser pour changer l\'ordre.',
                        style: TextStyle(color: palette.muted),
                      ),
                      const SizedBox(height: 20),
                      FilledButton(onPressed: _addFiles, child: const Text('Sélectionner des fichiers')),
                    ],
                  ),
                ),
              )
            : ReorderableListView.builder(
                padding: const EdgeInsets.all(8),
                itemCount: _files.length,
                onReorderItem: (from, to) => setState(() => _files.insert(to, _files.removeAt(from))),
                itemBuilder: (context, i) => ListTile(
                  key: ValueKey('${_files[i]}#$i'),
                  leading: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      SizedBox(
                        width: 24,
                        child: Text('${i + 1}', style: TextStyle(color: palette.muted)),
                      ),
                      const Icon(LucideIcons.fileText, color: DawalColors.brand, size: 28),
                    ],
                  ),
                  title: Text(baseName(_files[i])),
                  subtitle: Text(
                    _files[i],
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: palette.muted),
                  ),
                  trailing: Padding(
                    padding: const EdgeInsets.only(right: 32),
                    child: IconButton(
                      tooltip: 'Retirer',
                      icon: const Icon(LucideIcons.x),
                      onPressed: () => setState(() => _files.removeAt(i)),
                    ),
                  ),
                ),
              ),
      ),
    );
  }
}
