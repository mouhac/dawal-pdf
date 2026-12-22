import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../app/theme.dart';
import '../app/tools.dart';
import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import 'security_dialogs.dart';
import 'widgets/common.dart';

class _FormatMeta {
  const _FormatMeta({
    required this.format,
    required this.title,
    required this.subtitle,
    required this.ext,
    required this.label,
    required this.icon,
    required this.color,
  });

  final ExportFormatDto format;
  final String title;
  final String subtitle;
  final String ext;
  final String label;
  final IconData icon;
  final Color color;

  bool get isImage => format == ExportFormatDto.png || format == ExportFormatDto.jpeg;
  bool get supportsTables =>
      format == ExportFormatDto.docx ||
      format == ExportFormatDto.xlsx ||
      format == ExportFormatDto.html ||
      format == ExportFormatDto.markdown;
  bool get supportsImages => format == ExportFormatDto.docx || format == ExportFormatDto.html;
  bool get supportsDpi => isImage || format == ExportFormatDto.docx || format == ExportFormatDto.html;
  bool get supportsScannedMode => format == ExportFormatDto.docx || format == ExportFormatDto.html;
}

const _formats = <_FormatMeta>[
  _FormatMeta(
    format: ExportFormatDto.docx,
    title: 'Microsoft Word (.docx)',
    subtitle: 'Titres, listes, styles, tableaux Word, liens et images intégrées.',
    ext: 'docx',
    label: 'Documents Word',
    icon: LucideIcons.fileText,
    color: Color(0xFF2B579A),
  ),
  _FormatMeta(
    format: ExportFormatDto.xlsx,
    title: 'Microsoft Excel (.xlsx)',
    subtitle: 'Tableaux détectés en feuilles Excel stylées (avec filtre auto).',
    ext: 'xlsx',
    label: 'Classeurs Excel',
    icon: LucideIcons.table2,
    color: Color(0xFF217346),
  ),
  _FormatMeta(
    format: ExportFormatDto.png,
    title: 'Images PNG',
    subtitle: 'Rendu net sans perte (72 à 300 DPI), idéal pour schémas et texte.',
    ext: 'png',
    label: 'Images PNG',
    icon: LucideIcons.image,
    color: Color(0xFF7C3AED),
  ),
  _FormatMeta(
    format: ExportFormatDto.jpeg,
    title: 'Images JPEG',
    subtitle: 'Fichiers plus légers avec qualité réglable (idéal pour scans/photos).',
    ext: 'jpg',
    label: 'Images JPEG',
    icon: LucideIcons.fileImage,
    color: Color(0xFFD97706),
  ),
  _FormatMeta(
    format: ExportFormatDto.html,
    title: 'Page Web autonome (.html)',
    subtitle: 'Un seul fichier HTML5 responsive avec styles, tableaux et images.',
    ext: 'html',
    label: 'Pages Web',
    icon: LucideIcons.globe,
    color: Color(0xFF0284C7),
  ),
  _FormatMeta(
    format: ExportFormatDto.markdown,
    title: 'Markdown (.md)',
    subtitle: 'UTF-8 propre : titres, gras/italique, listes, liens et tableaux.',
    ext: 'md',
    label: 'Fichiers Markdown',
    icon: LucideIcons.fileCode,
    color: Color(0xFF475569),
  ),
  _FormatMeta(
    format: ExportFormatDto.text,
    title: 'Texte brut (.txt)',
    subtitle: 'Texte UTF-8 épuré (inclut la couche OCR des documents scannés).',
    ext: 'txt',
    label: 'Fichiers texte',
    icon: LucideIcons.alignLeft,
    color: Color(0xFF64748B),
  ),
];

/// Outil « Exporter un PDF » : Word (.docx), Excel (.xlsx), PNG/JPEG, HTML, Markdown, TXT.
class ExportPage extends StatefulWidget {
  const ExportPage({super.key, this.initialFile});

  final String? initialFile;

  @override
  State<ExportPage> createState() => _ExportPageState();
}

class _ExportPageState extends State<ExportPage> {
  DawalDocument? _doc;
  String? _input;
  int _pageCount = 0;
  int _fileBytes = 0;
  bool _busy = false;

  ExportFormatDto _format = ExportFormatDto.docx;
  bool _allPages = true;
  final _ranges = TextEditingController();
  String? _rangeError;

  int _dpi = 200;
  double _jpegQuality = 85;
  ScannedPageModeDto _scannedMode = ScannedPageModeDto.imageAndOcr;
  bool _includeImages = true;
  bool _detectTables = true;

  ExportReportDto? _report;

  _FormatMeta get _meta => _formats.firstWhere((f) => f.format == _format);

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
    _doc?.dispose();
    _doc = null;
    _ranges.dispose();
    super.dispose();
  }

  Future<void> _pickInput() async {
    final f = await pickPdf();
    if (f != null) await _load(f);
  }

  Future<DawalDocument?> _openWithOptionalPassword(String path) async {
    try {
      return await DawalDocument.open(path: path, engine: EngineChoice.auto);
    } catch (e) {
      var needs = false;
      try {
        needs = await pdfNeedsPassword(path: path);
      } catch (_) {}
      if (!needs || !mounted) rethrow;
    }
    final name = baseName(path);
    var wrong = false;
    while (true) {
      if (!mounted) return null;
      final password = await askPdfPassword(context, fileName: name, wrong: wrong);
      if (password == null) return null;
      try {
        return await DawalDocument.openWithPassword(
          path: path,
          password: password,
          engine: EngineChoice.auto,
        );
      } catch (e) {
        if (!errorText(e).contains('Mot de passe incorrect')) rethrow;
        wrong = true;
      }
    }
  }

  Future<void> _load(String path) async {
    setState(() => _busy = true);
    DawalDocument? opened;
    try {
      opened = await _openWithOptionalPassword(path);
      if (opened == null) return;
      final pages = opened.pageCount;
      final size = await File(path).length();
      if (!mounted) {
        opened.dispose();
        return;
      }
      final prev = _doc;
      _doc = opened;
      opened = null;
      prev?.dispose();
      setState(() {
        _input = path;
        _pageCount = pages;
        _fileBytes = size;
        _report = null;
        _ranges.text = pages > 0 ? '1-$pages' : '';
        _validateRanges();
      });
    } catch (e) {
      opened?.dispose();
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _validateRanges() {
    if (_allPages || _pageCount == 0) {
      _rangeError = null;
    } else {
      _rangeError = validateRanges(ranges: _ranges.text, pageCount: _pageCount);
    }
  }

  bool get _canRun => !_busy && _input != null && (_allPages || _rangeError == null);

  String _stemOf(String path) {
    final name = baseName(path);
    return name.toLowerCase().endsWith('.pdf') ? name.substring(0, name.length - 4) : name;
  }

  int _estimatedExportedPageCount() {
    if (_allPages || _pageCount <= 0) return _pageCount;
    final spec = _ranges.text.trim();
    if (spec.isEmpty) return _pageCount;
    final seen = <int>{};
    for (final rawPart in spec.split(RegExp(r'[,;]'))) {
      final part = rawPart.trim();
      if (part.isEmpty) continue;
      if (part.contains('-')) {
        final pieces = part.split('-');
        if (pieces.length != 2) return _pageCount;
        final aStr = pieces[0].trim();
        final bStr = pieces[1].trim();
        final a = aStr.isEmpty ? 1 : int.tryParse(aStr);
        final b = bStr.isEmpty ? _pageCount : int.tryParse(bStr);
        if (a == null || b == null || a < 1 || b < a || b > _pageCount) {
          return _pageCount;
        }
        for (var p = a; p <= b; p++) {
          seen.add(p);
        }
      } else {
        final p = int.tryParse(part);
        if (p == null || p < 1 || p > _pageCount) return _pageCount;
        seen.add(p);
      }
    }
    return seen.isEmpty ? _pageCount : seen.length;
  }

  Future<void> _run() async {
    final input = _input;
    if (input == null || _busy) return;
    final meta = _meta;
    final format = _format;
    final ranges = _allPages ? null : _ranges.text.trim();
    final dpi = _dpi;
    final jpegQuality = _jpegQuality.round();
    final scannedMode = meta.supportsScannedMode ? _scannedMode : ScannedPageModeDto.imageAndOcr;
    final includeImages = meta.supportsImages && _includeImages;
    final detectTables = meta.supportsTables && _detectTables;
    final stem = _stemOf(input);
    final multiImages = meta.isImage && _estimatedExportedPageCount() > 1;

    setState(() {
      _busy = true;
      _report = null;
    });
    try {
      String output;
      if (multiImages) {
        final dir = await getDirectoryPath(confirmButtonText: 'Exporter ici');
        if (dir == null || !mounted) return;
        output = dir;
      } else {
        final extensions = meta.format == ExportFormatDto.jpeg ? const ['jpg', 'jpeg'] : [meta.ext];
        final target = await getSaveLocation(
          acceptedTypeGroups: [
            XTypeGroup(label: meta.label, extensions: extensions),
          ],
          suggestedName: '$stem.${meta.ext}',
          confirmButtonText: 'Exporter',
        );
        if (target == null || !mounted) return;
        output = target.path;
        final lower = output.toLowerCase();
        final hasExt = extensions.any((e) => lower.endsWith('.$e'));
        if (!hasExt) {
          output = '$output.${meta.ext}';
        }
      }

      final doc = _doc;
      final opts = ExportOptionsDto(
        format: format,
        ranges: ranges,
        dpi: dpi,
        jpegQuality: jpegQuality,
        scannedMode: scannedMode,
        includeImages: includeImages,
        detectTables: detectTables,
      );
      final report = doc != null
          ? await doc.exportTo(output: output, options: opts)
          : await exportPdf(input: input, output: output, options: opts);
      if (!mounted) return;
      setState(() => _report = report);
      showInfo(
        context,
        report.files.length == 1
            ? 'Export réussi : ${baseName(report.files.first)} (${formatSize(report.totalBytes.toInt())})'
            : '${report.files.length} image(s) exportée(s) (${formatSize(report.totalBytes.toInt())})',
      );
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _openPath(String targetPath, {bool revealDir = false}) async {
    try {
      if (Platform.isWindows) {
        if (revealDir) {
          await Process.start('explorer.exe', ['/select,$targetPath']);
        } else {
          await Process.start('explorer.exe', [targetPath]);
        }
      } else if (Platform.isLinux) {
        final raw = revealDir ? File(targetPath).parent.path : targetPath;
        final safe = raw.startsWith('-') ? './$raw' : raw;
        await Process.start('xdg-open', [safe]);
      }
    } catch (e) {
      if (mounted) showError(context, e);
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final meta = _meta;
    final report = _report;

    return ToolPage(
      tool: toolInfo(ToolKind.export),
      actions: [
        const Spacer(),
        if (_busy)
          const Padding(
            padding: EdgeInsets.only(right: 16),
            child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2.5)),
          ),
        FilledButton.icon(
          onPressed: _canRun ? _run : null,
          icon: const Icon(LucideIcons.fileOutput, size: 18),
          label: Text('Exporter en ${meta.ext.toUpperCase()}'),
        ),
      ],
      child: ListView(
        children: [
          // 1. Fichier source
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
                    ? 'Choisissez le PDF à convertir'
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

          // 2. Format de sortie
          Text('Format d\'export', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 10),
          LayoutBuilder(
            builder: (context, c) {
              final cols = c.maxWidth >= 700 ? 2 : 1;
              final tileW = ((c.maxWidth - (cols - 1) * 10) / cols).floorToDouble();
              return Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  for (final f in _formats)
                    SizedBox(
                      width: tileW,
                      child: _FormatCard(
                        meta: f,
                        selected: _format == f.format,
                        onTap: _busy
                            ? null
                            : () => setState(() {
                                  _format = f.format;
                                  _report = null;
                                }),
                      ),
                    ),
                ],
              );
            },
          ),
          const SizedBox(height: 20),

          // 3. Plage de pages
          Text('Pages à exporter', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  SegmentedButton<bool>(
                    segments: const [
                      ButtonSegment(value: true, icon: Icon(LucideIcons.files), label: Text('Toutes les pages')),
                      ButtonSegment(value: false, icon: Icon(LucideIcons.listOrdered), label: Text('Plage personnalisée')),
                    ],
                    selected: {_allPages},
                    onSelectionChanged: _busy
                        ? null
                        : (s) => setState(() {
                              _allPages = s.first;
                              _validateRanges();
                            }),
                  ),
                  if (!_allPages) ...[
                    const SizedBox(height: 12),
                    TextField(
                      controller: _ranges,
                      enabled: !_busy && _input != null,
                      decoration: InputDecoration(
                        labelText: 'Plages de pages',
                        helperText: 'Exemples : 1-3, 5, 8-  (« 8- » = de la page 8 à la fin)',
                        errorText: _rangeError,
                        border: const OutlineInputBorder(),
                      ),
                      onChanged: (_) => setState(_validateRanges),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 20),

          // 4. Options spécifiques au format
          Text('Options de conversion', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (meta.supportsDpi) ...[
                    Text(
                      meta.isImage ? 'Résolution des images' : 'Résolution des pages scannées',
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                    const SizedBox(height: 8),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        for (final d in const [72, 150, 200, 300])
                          ChoiceChip(
                            label: Text('$d DPI'),
                            selected: _dpi == d,
                            onSelected: _busy ? null : (_) => setState(() => _dpi = d),
                          ),
                      ],
                    ),
                    const SizedBox(height: 12),
                  ],
                  if (meta.format == ExportFormatDto.jpeg) ...[
                    Row(
                      children: [
                        const Expanded(
                          child: Text(
                            'Qualité JPEG',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(fontWeight: FontWeight.w600),
                          ),
                        ),
                        const SizedBox(width: 8),
                        Text('${_jpegQuality.round()} %', style: TextStyle(color: palette.muted)),
                      ],
                    ),
                    Slider(
                      value: _jpegQuality,
                      min: 40,
                      max: 100,
                      divisions: 12,
                      label: '${_jpegQuality.round()} %',
                      onChanged: _busy ? null : (v) => setState(() => _jpegQuality = v),
                    ),
                    const SizedBox(height: 8),
                  ],
                  if (meta.supportsScannedMode) ...[
                    const Text('Pages scannées', style: TextStyle(fontWeight: FontWeight.w600)),
                    const SizedBox(height: 8),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        ChoiceChip(
                          label: const Text('Image + texte OCR'),
                          selected: _scannedMode == ScannedPageModeDto.imageAndOcr,
                          onSelected: _busy
                              ? null
                              : (_) => setState(() => _scannedMode = ScannedPageModeDto.imageAndOcr),
                        ),
                        ChoiceChip(
                          label: const Text('Image fidèle seule'),
                          selected: _scannedMode == ScannedPageModeDto.imageOnly,
                          onSelected: _busy
                              ? null
                              : (_) => setState(() => _scannedMode = ScannedPageModeDto.imageOnly),
                        ),
                        ChoiceChip(
                          label: const Text('Texte OCR seul'),
                          selected: _scannedMode == ScannedPageModeDto.textOnly,
                          onSelected: _busy
                              ? null
                              : (_) => setState(() => _scannedMode = ScannedPageModeDto.textOnly),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                  ],
                  if (meta.supportsTables)
                    CheckboxListTile(
                      value: _detectTables,
                      contentPadding: EdgeInsets.zero,
                      controlAffinity: ListTileControlAffinity.leading,
                      onChanged: _busy ? null : (v) => setState(() => _detectTables = v ?? true),
                      title: const Text('Détecter et convertir les tableaux'),
                      subtitle: Text(
                        'Reconstruit de vrais tableaux structurés avec colonnes, bordures et en-têtes.',
                        style: TextStyle(color: palette.muted, fontSize: 12.5),
                      ),
                    ),
                  if (meta.supportsImages)
                    CheckboxListTile(
                      value: _includeImages,
                      contentPadding: EdgeInsets.zero,
                      controlAffinity: ListTileControlAffinity.leading,
                      onChanged: _busy ? null : (v) => setState(() => _includeImages = v ?? true),
                      title: const Text('Inclure les images intégrées'),
                      subtitle: Text(
                        'Extrait logos, schémas et photos du document (hors fonds blancs).',
                        style: TextStyle(color: palette.muted, fontSize: 12.5),
                      ),
                    ),
                  if (!meta.supportsDpi && !meta.supportsTables && !meta.supportsImages)
                    Text(
                      'Export UTF-8 rapide conservant l\'ordre de lecture et le texte OCR éventuel.',
                      style: TextStyle(color: palette.muted),
                    ),
                ],
              ),
            ),
          ),

          // 5. Résultat
          if (report != null && report.files.isNotEmpty) ...[
            const SizedBox(height: 22),
            _ExportResultCard(
              report: report,
              onOpenFile: () => _openPath(report.files.first),
              onOpenFolder: () => _openPath(report.files.first, revealDir: true),
            ),
          ],
        ],
      ),
    );
  }
}

class _FormatCard extends StatelessWidget {
  const _FormatCard({required this.meta, required this.selected, required this.onTap});

  final _FormatMeta meta;
  final bool selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Semantics(
      button: true,
      selected: selected,
      label: meta.title,
      child: Card(
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10),
        side: BorderSide(color: selected ? DawalColors.brand : palette.border, width: selected ? 1.8 : 1),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          child: Row(
            children: [
              Container(
                width: 36,
                height: 36,
                decoration: BoxDecoration(
                  color: meta.color.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(8),
                ),
                alignment: Alignment.center,
                child: Icon(meta.icon, color: meta.color, size: 20),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      meta.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      meta.subtitle,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(color: palette.muted, fontSize: 12),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Icon(
                selected ? LucideIcons.circleCheck : LucideIcons.circle,
                size: 18,
                color: selected ? DawalColors.brand : palette.muted,
              ),
            ],
          ),
        ),
      ),
    ),
    );
  }
}

class _ExportResultCard extends StatelessWidget {
  const _ExportResultCard({
    required this.report,
    required this.onOpenFile,
    required this.onOpenFolder,
  });

  final ExportReportDto report;
  final VoidCallback onOpenFile;
  final VoidCallback onOpenFolder;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final single = report.files.length == 1;
    final details = [
      '${report.pagesExported} page${report.pagesExported > 1 ? 's' : ''}',
      if (report.tablesExported > 0)
        '${report.tablesExported} tableau${report.tablesExported > 1 ? 'x' : ''}',
      if (report.imagesExported > 0)
        '${report.imagesExported} image${report.imagesExported > 1 ? 's' : ''}',
      if (report.scannedPages > 0)
        '${report.scannedPages} scan${report.scannedPages > 1 ? 's' : ''}',
      formatSize(report.totalBytes.toInt()),
    ].join(' · ');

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
                    single
                        ? baseName(report.files.first)
                        : '${report.files.length} fichier(s) exporté(s)',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w700),
                  ),
                ),
                const SizedBox(width: 10),
                OutlinedButton.icon(
                  onPressed: onOpenFolder,
                  icon: const Icon(LucideIcons.folderOpen, size: 15),
                  label: const Text('Dossier'),
                ),
                if (single) ...[
                  const SizedBox(width: 8),
                  FilledButton.tonalIcon(
                    onPressed: onOpenFile,
                    icon: const Icon(LucideIcons.externalLink, size: 15),
                    label: const Text('Ouvrir'),
                  ),
                ],
              ],
            ),
            const SizedBox(height: 8),
            Text(details, style: TextStyle(color: palette.muted, fontSize: 13)),
          ],
        ),
      ),
    );
  }
}
