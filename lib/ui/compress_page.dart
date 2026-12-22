import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'widgets/common.dart';

/// Outil « Compresser un PDF » : réduction de taille selon trois niveaux (sans perte,
/// équilibré, maximum) avec retrait facultatif des métadonnées.
class CompressPage extends StatefulWidget {
  const CompressPage({super.key, this.initialFile});

  final String? initialFile;

  @override
  State<CompressPage> createState() => _CompressPageState();
}

class _CompressPageState extends State<CompressPage> {
  String? _input;
  int _pageCount = 0;
  int _fileBytes = 0;
  CompressPreset _level = CompressPreset.balanced;
  bool _stripMetadata = false;
  bool _busy = false;
  CompressReportDto? _report;
  String? _outputPath;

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

  Future<void> _pickInput() async {
    final f = await pickPdf();
    if (f != null) await _load(f);
  }

  Future<void> _load(String path) async {
    setState(() => _busy = true);
    DawalDocument? doc;
    try {
      doc = await DawalDocument.open(path: path, engine: EngineChoice.auto);
      final pages = doc.pageCount;
      final size = await File(path).length();
      if (!mounted) return;
      setState(() {
        _input = path;
        _pageCount = pages;
        _fileBytes = size;
        _report = null;
        _outputPath = null;
      });
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      doc?.dispose();
      if (mounted) setState(() => _busy = false);
    }
  }

  String _suggestedOutputName(String inputPath) {
    final name = baseName(inputPath);
    final stem = name.toLowerCase().endsWith('.pdf') ? name.substring(0, name.length - 4) : name;
    return '${stem}_compresse.pdf';
  }

  Future<void> _run() async {
    final input = _input;
    if (input == null) return;
    final target = await getSaveLocation(
      acceptedTypeGroups: const [pdfTypeGroup],
      suggestedName: _suggestedOutputName(input),
      confirmButtonText: 'Enregistrer',
    );
    if (target == null || !mounted) return;
    var output = target.path;
    if (!output.toLowerCase().endsWith('.pdf')) output = '$output.pdf';

    setState(() => _busy = true);
    try {
      final report = await compressPdf(
        input: input,
        output: output,
        level: _level,
        stripMetadata: _stripMetadata,
      );
      if (!mounted) return;
      setState(() {
        _report = report;
        _outputPath = output;
      });
      if (_pageCount > 0) {
        AppScope.read(context).documentOpened(output, _pageCount);
      }
      final orig = report.originalBytes.toInt();
      final comp = report.compressedBytes.toInt();
      final saved = orig - comp;
      final msg = saved > 0 && orig > 0
          ? 'Compression terminée : ${formatSize(orig)} → ${formatSize(comp)} (-${(saved * 100 / orig).toStringAsFixed(1)} %)'
          : 'Enregistré : ${formatSize(comp)} (fichier déjà optimal)';
      showInfo(context, msg);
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
    final report = _report;

    return ToolPage(
      tool: toolInfo(ToolKind.compress),
      actions: [
        const Spacer(),
        if (_busy)
          const Padding(
            padding: EdgeInsets.only(right: 16),
            child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2.5)),
          ),
        FilledButton.icon(
          onPressed: _busy || _input == null ? null : _run,
          icon: const Icon(LucideIcons.fileArchive, size: 18),
          label: const Text('Compresser et enregistrer'),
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
                _input == null
                    ? 'Choisissez le PDF à alléger'
                    : '$_pageCount page${_pageCount > 1 ? 's' : ''} · ${formatSize(_fileBytes)}',
                style: TextStyle(color: palette.muted),
              ),
              trailing: OutlinedButton(
                onPressed: _busy ? null : _pickInput,
                child: Text(_input == null ? 'Choisir un PDF' : 'Changer'),
              ),
            ),
          ),
          const SizedBox(height: 20),
          Text('Niveau de compression', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 10),
          _LevelOption(
            selected: _level == CompressPreset.lossless,
            title: 'Sans perte (qualité maximale)',
            subtitle: 'Recompression des flux, suppression des doublons et objets inutilisés. Images intactes.',
            icon: LucideIcons.sparkles,
            onTap: _busy ? null : () => setState(() => _level = CompressPreset.lossless),
          ),
          const SizedBox(height: 8),
          _LevelOption(
            selected: _level == CompressPreset.balanced,
            title: 'Équilibré (recommandé)',
            subtitle:
                'PDF normaux et scannés/OCR : images optimisées à 150 DPI (JPEG 75), texte et masques nets intacts.',
            icon: LucideIcons.scale,
            onTap: _busy ? null : () => setState(() => _level = CompressPreset.balanced),
          ),
          const SizedBox(height: 8),
          _LevelOption(
            selected: _level == CompressPreset.strong,
            title: 'Maximum (taille minimale)',
            subtitle:
                'Compression maximale (100 DPI / scans MRC allégés) tout en préservant les pages et la couche OCR.',
            icon: LucideIcons.minimize2,
            onTap: _busy ? null : () => setState(() => _level = CompressPreset.strong),
          ),
          const SizedBox(height: 16),
          Card(
            child: CheckboxListTile(
              value: _stripMetadata,
              onChanged: _busy ? null : (v) => setState(() => _stripMetadata = v ?? false),
              title: const Text('Retirer les métadonnées'),
              subtitle: Text(
                'Supprime les informations d\'auteur, de logiciel, les données privées d\'éditeur et XMP.',
                style: TextStyle(color: palette.muted, fontSize: 13),
              ),
              controlAffinity: ListTileControlAffinity.leading,
            ),
          ),
          if (report != null && _outputPath != null) ...[
            const SizedBox(height: 24),
            _ResultCard(
              report: report,
              outputPath: _outputPath!,
              onOpen: () => app.openDocument(_outputPath!),
            ),
          ],
        ],
      ),
    );
  }
}

class _LevelOption extends StatelessWidget {
  const _LevelOption({
    required this.selected,
    required this.title,
    required this.subtitle,
    required this.icon,
    required this.onTap,
  });

  final bool selected;
  final String title;
  final String subtitle;
  final IconData icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Card(
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10),
        side: BorderSide(
          color: selected ? DawalColors.brand : palette.border,
          width: selected ? 1.8 : 1,
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
          child: Row(
            children: [
              Icon(icon, size: 22, color: selected ? DawalColors.brand : palette.muted),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(title, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14.5)),
                    const SizedBox(height: 2),
                    Text(subtitle, style: TextStyle(color: palette.muted, fontSize: 13)),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              Icon(
                selected ? LucideIcons.circleCheck : LucideIcons.circle,
                size: 20,
                color: selected ? DawalColors.brand : palette.muted,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ResultCard extends StatelessWidget {
  const _ResultCard({required this.report, required this.outputPath, required this.onOpen});

  final CompressReportDto report;
  final String outputPath;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final orig = report.originalBytes.toInt();
    final comp = report.compressedBytes.toInt();
    final saved = (orig - comp).clamp(0, orig);
    final pct = orig > 0 ? saved * 100 / orig : 0.0;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                const Icon(LucideIcons.circleCheck, color: Color(0xFF6CC24A), size: 22),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    baseName(outputPath),
                    style: const TextStyle(fontSize: 15.5, fontWeight: FontWeight.w700),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                const SizedBox(width: 10),
                FilledButton.tonalIcon(
                  onPressed: onOpen,
                  icon: const Icon(LucideIcons.externalLink, size: 16),
                  label: const Text('Ouvrir'),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 16,
              runSpacing: 8,
              children: [
                Text(
                  '${formatSize(orig)} → ${formatSize(comp)}',
                  style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                ),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 2),
                  decoration: BoxDecoration(
                    color: const Color(0xFF6CC24A).withValues(alpha: 0.18),
                    borderRadius: BorderRadius.circular(20),
                  ),
                  child: Text(
                    saved > 0
                        ? '-${pct.toStringAsFixed(1)} % (${formatSize(saved)} gagnés)'
                        : comp == orig
                            ? 'Déjà optimal'
                            : 'Métadonnées retirées',
                    style: const TextStyle(color: Color(0xFF6CC24A), fontWeight: FontWeight.w600, fontSize: 13),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              '${report.imagesOptimized} image(s) optimisée(s) · '
              '${report.duplicatesRemoved} doublon(s) retiré(s) · '
              '${report.streamsRecompressed} flux recompressé(s)',
              style: TextStyle(color: palette.muted, fontSize: 13),
            ),
          ],
        ),
      ),
    );
  }
}
