import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data' show Uint32List;
import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/document.dart';
import '../src/rust/api/tools.dart';
import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';

import 'package:lucide_icons_flutter/lucide_icons.dart';

import 'widgets/common.dart';
import 'edit_layer.dart';
import 'links_layer.dart';
import 'ocr_banner.dart';
import 'security_dialogs.dart';
import 'page_cache.dart';
import 'page_guides_layer.dart';
import 'rich_text_controller.dart';
import 'search_panel.dart';
import 'studio_dialogs.dart';
import 'studio_layer.dart';
import 'studio_models.dart';
import 'studio_panel.dart';

/// 1 point PDF = 1/72 pouce ; Windows affiche 96 px logiques par pouce à 100 %.
const double _ptToPx = 96 / 72;
const double _pageGap = 16;
const _zoomSteps = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

class ViewerPage extends StatefulWidget {
  const ViewerPage({
    super.key,
    required this.tab,
    required this.isActive,
    this.initialFormat = CreatePageFormatDto.a4,
    this.initialLandscape = false,
  });

  final DocumentTab tab;
  final bool isActive;
  final CreatePageFormatDto initialFormat;
  final bool initialLandscape;

  String? get path => tab.path;
  int get tabId => tab.id;
  bool get startInEditMode => tab.startInEditMode;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> {
  DawalDocument? _doc;
  List<PageSizeDto> _sizes = const [];
  PageImageCache? _cache;
  bool _loading = true;
  Object? _openError;
  SecurityInfoDto? _security;

  double _zoom = 1.0;
  bool _fitWidth = false;
  double _viewportWidth = 800;
  int _currentPage = 0;
  bool _showThumbnails = true;

  // Liens, images, annotations et signets
  Map<int, List<PageLinkDto>> _linksByPage = const {};
  Map<int, List<PageImageDto>> _imagesByPage = const {};
  Map<int, List<PageAnnotationDto>> _annotationsByPage = const {};
  List<OutlineItemDto> _outline = const [];
  bool _showOutline = false;

  /// Positions de défilement avant chaque renvoi interne (Alt+← pour revenir).
  final List<double> _backStack = [];

  final _scroll = ScrollController();
  final _hScroll = ScrollController();
  final _pageField = TextEditingController(text: '1');
  final _focus = FocusNode();

  // Recherche / remplacement
  late final DocumentSearch _search = DocumentSearch(startPage: () => _currentPage, onReveal: _revealCurrentHit);
  final _queryField = TextEditingController();
  final _replaceField = TextEditingController();
  final _queryFocus = FocusNode();
  final _replaceFocus = FocusNode();
  bool _searchOpen = false;
  bool _replaceOpen = false;
  bool _resultsOpen = true;
  bool _replacing = false;

  // Outil « Modifier » & atelier Acrobat Pro (texte riche, surlignage, formes, tableaux, signature)
  bool _editMode = false;
  int _editRevision = 0;
  int _liveStyleRevision = 0;
  TextFormatCommand? _formatCommand;
  bool _newTextDraftActive = false;
  int _selectedTextCharCount = 0;
  (int, Offset)? _lastPageClickPt;
  final StudioState _studio = StudioState();
  List<String> _fonts = const ['Arial', 'Calibri', 'Times New Roman', 'Cambria', 'Courier New'];
  bool _studioBusy = false;
  TextBlockDto? _selectedTextBlock;
  int? _imageSelectedOnPage;
  (int, int)? _selectedAnnotation;
  HeaderFooterSpecDto? _headerFooter;
  (int, List<SmartGuideLine>)? _activeSmartGuides;

  PageAnnotationDto? get _selectedAnnotationObj {
    final sel = _selectedAnnotation;
    if (sel == null) return null;
    final list = _annotationsByPage[sel.$1];
    if (list == null) return null;
    for (final a in list) {
      if (a.index == sel.$2) return a;
    }
    return null;
  }

  /// Vrai lorsqu'une opération de mutation/enregistrement est déjà en cours.
  bool get _anyBusy => _studioBusy || _historyBusy || _replacing || _ocrRunning || _saving;

  // Modifications / enregistrement
  SignatureInfoDto _signature = const SignatureInfoDto(signed: false, signatures: 0);
  bool _signedEditAccepted = false;
  bool _modified = false;
  bool _saving = false;

  // Pages scannées / OCR
  List<int> _scannedPages = const [];
  final Map<int, int> _editableBlockCount = {};
  bool _ocrDismissed = false;
  bool _ocrRunning = false;
  int _ocrDone = 0;
  int _ocrTotal = 0;
  String _ocrStatus = '';

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_onScroll);
    _search.addListener(_onSearchChanged);
    widget.tab.confirmClose = _confirmClose;
    widget.tab.onDispatchTool = _dispatchTool;
    try {
      final f = availableFonts();
      if (f.isNotEmpty) _fonts = f;
    } catch (_) {}
    _studio.loadSignatures().then((_) {
      if (mounted) setState(() {});
    });
    if (widget.startInEditMode) {
      _editMode = true;
      _studio.tool = StudioTool.addText;
      if (widget.path == null) {
        _studio.showMarginGuides = true;
      }
    }
    WidgetsBinding.instance.addPostFrameCallback((_) => _open(widget.path));
  }

  @override
  void didUpdateWidget(covariant ViewerPage old) {
    super.didUpdateWidget(old);
    if (!old.isActive && widget.isActive) {
      // Correctif H5 : restaure inconditionnellement le focus sur l'onglet actif.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _focus.requestFocus();
      });
    }
  }

  @override
  void dispose() {
    if (widget.tab.confirmClose == _confirmClose) widget.tab.confirmClose = null;
    if (widget.tab.onDispatchTool == _dispatchTool) widget.tab.onDispatchTool = null;
    _doc?.dispose();
    _search.removeListener(_onSearchChanged);
    _search.dispose();
    _queryField.dispose();
    _replaceField.dispose();
    _queryFocus.dispose();
    _replaceFocus.dispose();
    _scroll.dispose();
    _hScroll.dispose();
    _pageField.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _onSearchChanged() {
    if (mounted) setState(() {});
  }

  /// Chemin actuel du document (`null` pour un nouveau document non encore enregistré).
  String? get _path => _doc?.path ?? widget.path;

  // ---------- Ouverture ----------

  Future<void> _open(String? path, {EngineChoice engine = EngineChoice.auto}) async {
    setState(() {
      _loading = true;
      _openError = null;
    });
    try {
      final DawalDocument? doc;
      if (path == null) {
        doc = await DawalDocument.newBlank(
          format: widget.initialFormat,
          landscape: widget.initialLandscape,
          pageCount: 1,
          engine: engine,
        );
      } else {
        doc = await _openDocument(path, engine);
      }
      if (!mounted) return;
      if (doc == null) {
        setState(() => _openError = 'Ce document est protégé par un mot de passe : ouverture annulée.');
        return;
      }
      final loaded = doc;
      setState(() {
        _doc = loaded;
        _sizes = loaded.pageSizes();
        _cache = PageImageCache(loaded);
        _signature = loaded.signatureInfo();
        _security = loaded.security();
        _signedEditAccepted = false;
        _modified = loaded.isModified;
        _currentPage = 0;
        _pageField.text = '1';
        _zoom = 1.0;
        _fitWidth = false;
      });
      AppScope.read(context).setTabModified(widget.tabId, loaded.isModified);
      if (_scroll.hasClients) _scroll.jumpTo(0);
      _search.document = loaded;
      if (_searchOpen && _search.query.isNotEmpty) {
        _search.run();
        _queryFocus.requestFocus();
      } else {
        _search.clearResults();
        _focus.requestFocus();
      }
      if (path != null) {
        AppScope.read(context).documentOpened(path, loaded.pageCount);
      }
      _scannedPages = const [];
      _editableBlockCount.clear();
      _ocrDismissed = false;
      if (path != null) _refreshScannedPages(loaded);
      _backStack.clear();
      _loadLinks(loaded, withOutline: true);
      _loadHeaderFooter(loaded);
      if (_editMode) {
        _loadImages(loaded);
        _loadAnnotations(loaded);
      }
      if (path != null) _runPendingTool(path);
    } catch (e) {
      if (mounted) setState(() => _openError = e);
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  /// Ouvre le PDF ; s'il est protégé, demande son mot de passe (`null` si annulé).
  Future<DawalDocument?> _openDocument(String path, EngineChoice engine) async {
    try {
      return await DawalDocument.open(path: path, engine: engine);
    } catch (e) {
      var needs = false;
      try {
        needs = await pdfNeedsPassword(path: path);
      } catch (_) {}
      if (!needs || !mounted) rethrow;
    }
    final name = path.split(RegExp(r'[\\/]')).last;
    var wrong = false;
    while (true) {
      if (!mounted) return null;
      final password = await askPdfPassword(context, fileName: name, wrong: wrong);
      if (password == null) return null;
      try {
        return await DawalDocument.openWithPassword(path: path, password: password, engine: engine);
      } catch (e) {
        if (!errorText(e).contains('Mot de passe incorrect')) rethrow;
        wrong = true;
      }
    }
  }

  /// Outil choisi depuis l'accueil (« Modifier », « Protéger », « OCR », « Signer ») sur ce fichier.
  void _runPendingTool(String path) {
    final tool = AppScope.read(context).takePendingTool(path);
    if (tool == null) return;
    WidgetsBinding.instance.addPostFrameCallback((_) => _dispatchTool(tool));
  }

  Future<void> _dispatchTool(ToolKind tool) async {
    if (!mounted) return;
    if (tool == ToolKind.protect) {
      _protect();
    } else if (tool == ToolKind.edit) {
      if (!_editMode) _toggleEditMode();
    } else if (tool == ToolKind.fillSign) {
      if (!_editMode) _toggleEditMode();
      setState(() => _studio.tool = StudioTool.signature);
      if (_studio.activeSignature == null) {
        _openSignatureStudio();
      } else {
        showInfo(context, 'Cliquez ou glissez sur la page pour poser votre signature.');
      }
    } else if (tool == ToolKind.ocr) {
      final doc = _doc;
      if (doc == null) return;
      final pages = (await doc.pagesWithoutText()).toList();
      if (!mounted) return;
      if (pages.isNotEmpty) {
        setState(() => _scannedPages = pages);
        _runOcr();
      } else {
        // Cas d'un PDF scanné déjà passé en OCR « consultable » (texte invisible 3 Tr) :
        // on propose de le convertir en texte réellement modifiable.
        final nonEditable = <int>[];
        for (var p = 0; p < _sizes.length; p++) {
          try {
            final blocks = await doc.textBlocks(page: p);
            if (blocks.isEmpty) nonEditable.add(p);
          } catch (_) {}
        }
        if (!mounted) return;
        if (nonEditable.isEmpty) {
          showInfo(context, 'Ce document contient déjà du texte modifiable.');
        } else {
          await _runOcr(overridePages: nonEditable, forceEditable: true);
        }
      }
    }
  }

  /// Change de moteur de rendu (hayro / PDFium) sur les octets en mémoire sans perdre les modifications.
  Future<void> _switchEngine(EngineChoice engine) async {
    final doc = _doc;
    if (doc == null) return;
    try {
      await doc.switchEngine(engine: engine);
      if (!mounted) return;
      setState(() {
        _cache = PageImageCache(doc);
      });
    } catch (e) {
      if (mounted) showError(context, e);
    }
  }

  /// Demande confirmation avant de fermer un onglet ou l'application avec des modifications non enregistrées.
  Future<bool> _confirmClose() async {
    if (!_modified || !mounted) return true;
    final choice = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        icon: const Icon(LucideIcons.triangleAlert, size: 34, color: Color(0xFFE08A12)),
        title: const Text('Modifications non enregistrées'),
        content: Text(
          '« ${widget.tab.title} » contient des modifications non enregistrées.\n\n'
          'Voulez-vous les enregistrer avant de fermer ?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, 'cancel'),
            child: const Text('Annuler'),
          ),
          OutlinedButton(
            onPressed: () => Navigator.pop(context, 'discard'),
            child: const Text('Ne pas enregistrer'),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.pop(context, 'save'),
            icon: const Icon(LucideIcons.save, size: 16),
            label: const Text('Enregistrer'),
          ),
        ],
      ),
    );
    if (choice == 'discard') return true;
    if (choice == 'save') {
      await _save();
      return !_modified;
    }
    return false;
  }

  /// Lance un outil travaillant sur le fichier disque (Diviser, Organiser, Compresser) après
  /// avoir proposé d'enregistrer si le document contient des modifications en mémoire.
  Future<void> _openDiskTool(ToolKind kind) async {
    if (_modified || _path == null) {
      final choice = await showDialog<String>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Enregistrer avant de continuer ?'),
          content: const Text(
            'Cet outil travaille sur le fichier enregistré sur le disque. '
            'Enregistrez d\'abord vos modifications pour qu\'elles soient prises en compte.',
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context, 'cancel'), child: const Text('Annuler')),
            if (_path != null)
              OutlinedButton(
                onPressed: () => Navigator.pop(context, 'skip'),
                child: const Text('Utiliser la version enregistrée'),
              ),
            FilledButton(
              onPressed: () => Navigator.pop(context, 'save'),
              child: const Text('Enregistrer'),
            ),
          ],
        ),
      );
      if (choice == null || choice == 'cancel' || !mounted) return;
      if (choice == 'save') {
        await _save();
        if (!mounted || _path == null) return;
      }
    }
    if (mounted) AppScope.read(context).openTool(kind, initialFile: _path);
  }

  // ---------- Protection ----------

  /// Demande le mot de passe des droits d'un document limité par son propriétaire.
  Future<bool> _unlockPermissions(DawalDocument doc) async {
    var wrong = false;
    while (true) {
      if (!mounted) return false;
      final password = await askPdfPassword(
        context,
        fileName: '',
        wrong: wrong,
        title: 'Document limité',
        message: 'Le propriétaire de ce document a limité les actions possibles. Saisissez le mot de '
            'passe des droits pour les débloquer.',
      );
      if (password == null) return false;
      try {
        await doc.unlockPermissions(password: password);
        if (mounted) setState(() => _security = doc.security());
        return true;
      } catch (e) {
        if (!errorText(e).contains('Mot de passe incorrect')) {
          if (mounted) showError(context, e);
          return false;
        }
        wrong = true;
      }
    }
  }

  /// Outil « Protéger » : mot de passe, droits, chiffrement AES-256 (appliqué à l'enregistrement).
  Future<void> _protect() async {
    final doc = _doc;
    if (doc == null) return;
    final action = await showProtectDialog(context, doc.security());
    if (action == null || !mounted) return;
    try {
      switch (action) {
        case ApplyProtection(:final options):
          if (!await _ensureSignedEditAccepted() || !mounted) return;
          doc.protect(options: options);
          showInfo(context, 'Protection prête (AES 256 bits) : enregistrez pour l\'appliquer au fichier.');
        case RemoveProtection():
          if (!await _ensureSignedEditAccepted() || !mounted) return;
          doc.removeProtection();
          showInfo(context, 'Protection retirée : enregistrez pour l\'appliquer au fichier.');
        case UnlockPermissions():
          if (await _unlockPermissions(doc)) _protect();
          return;
      }
      if (!mounted) return;
      setState(() {
        _security = doc.security();
        _modified = doc.isModified;
      });
      AppScope.read(context).setTabModified(widget.tabId, doc.isModified);
    } catch (e) {
      if (mounted) showError(context, e);
    }
  }

  // ---------- Géométrie ----------

  double get _maxPageWidthPt => _sizes.isEmpty ? 612 : _sizes.map((s) => s.width).reduce(math.max);

  double get _effectiveZoom {
    if (!_fitWidth) return _zoom;
    final z = (_viewportWidth - 2 * _pageGap) / (_maxPageWidthPt * _ptToPx);
    return z.clamp(0.1, 4.0);
  }

  /// Largeur du contenu défilant : la vue, ou la page la plus large si le zoom la dépasse.
  double get _contentWidth => math.max(_viewportWidth, _maxPageWidthPt * _effectiveZoom * _ptToPx + 2 * _pageGap);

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
      // Page plus large que la vue : on la centre horizontalement.
      if (_hScroll.hasClients) _hScroll.jumpTo(_hScroll.position.maxScrollExtent / 2);
      if (_search.hasHits) _revealCurrentHit();
    });
  }

  void _zoomIn() => _setZoom(_zoomSteps.firstWhere((z) => z > _effectiveZoom + 0.01, orElse: () => _zoomSteps.last));

  void _zoomOut() => _setZoom(_zoomSteps.lastWhere((z) => z < _effectiveZoom - 0.01, orElse: () => _zoomSteps.first));

  void _toggleFit() {
    if (_fitWidth) {
      _setZoom(1.0);
    } else {
      setState(() => _fitWidth = true);
    }
  }

  // ---------- Recherche ----------

  void _openSearch({bool replace = false}) {
    if (_doc == null) return;
    final wasOpen = _searchOpen;
    setState(() {
      _searchOpen = true;
      if (replace) _replaceOpen = true;
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final focusReplace = replace && _queryField.text.isNotEmpty;
      final field = focusReplace ? _replaceField : _queryField;
      (focusReplace ? _replaceFocus : _queryFocus).requestFocus();
      field.selection = TextSelection(baseOffset: 0, extentOffset: field.text.length);
    });
    if (!wasOpen && _search.query.isNotEmpty) _search.run();
  }

  void _closeSearch() {
    setState(() => _searchOpen = false);
    _search.clearResults(); // efface les surlignages, garde la requête pour la prochaine fois
    _focus.requestFocus();
  }

  /// Fait défiler la vue jusqu'à l'occurrence courante (si elle n'est pas déjà visible).
  void _revealCurrentHit() {
    // Après la mise en page : l'ouverture du panneau de résultats change le zoom « largeur ».
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final hit = _search.currentHit;
      if (hit == null || !_scroll.hasClients || hit.page >= _sizes.length) return;
      final f = _effectiveZoom * _ptToPx;
      final pageTop = _offsetOfPage(hit.page) + _pageGap;
      final r = hit.rects.isEmpty ? null : hit.rects.first;
      final top = pageTop + (r?.y ?? 0) * f;
      final bottom = top + (r?.height ?? 0) * f;
      // Horizontalement d'abord (seulement si la page dépasse la largeur de la vue).
      if (r != null && _hScroll.hasClients && _hScroll.position.maxScrollExtent > 0) {
        final h = _hScroll.position;
        final left = (_contentWidth - _pageSizePx(hit.page).width) / 2 + r.x * f;
        final right = left + r.width * f;
        if (left < h.pixels + 24 || right > h.pixels + h.viewportDimension - 24) {
          _hScroll.jumpTo((left - h.viewportDimension * 0.3).clamp(0.0, h.maxScrollExtent));
        }
      }
      final pos = _scroll.position;
      final view = pos.viewportDimension;
      final topMargin = _searchOpen ? (_replaceOpen ? 150.0 : 90.0) : 40.0; // la barre flottante masque le haut
      if (top >= pos.pixels + topMargin && bottom <= pos.pixels + view - 40) return;
      final target = (top - view * 0.35).clamp(0.0, pos.maxScrollExtent);
      final distance = (target - pos.pixels).abs();
      if (distance > view * 3) {
        _scroll.jumpTo(target); // longue distance : pas d'animation interminable
      } else {
        _scroll.animateTo(target, duration: const Duration(milliseconds: 240), curve: Curves.easeOutCubic);
      }
    });
  }

  /// Avant la première modification d'un document signé, on demande confirmation.
  Future<bool> _ensureEditAllowed() async {
    final doc = _doc;
    if (doc != null && !doc.canModify && !await _unlockPermissions(doc)) return false;
    if (!mounted) return false;
    return _ensureSignedEditAccepted();
  }

  Future<bool> _ensureSignedEditAccepted() async {
    if (!_signature.signed || _signedEditAccepted) return true;
    final ok = await confirmEditSignedDocument(context, _signature.signatures);
    if (ok) _signedEditAccepted = true;
    return ok;
  }

  /// Après une modification : nouveau rendu des pages, dimensions à jour et recherche (si ouverte).
  void _afterEdit(DawalDocument doc, {int? keepIndex}) {
    final oldCount = _sizes.length;
    final newSizes = doc.pageSizes();
    final clampedPage = newSizes.isEmpty ? 0 : _currentPage.clamp(0, newSizes.length - 1);
    if (newSizes.length != oldCount) {
      _editableBlockCount.clear();
    }
    setState(() {
      _sizes = newSizes;
      _currentPage = clampedPage;
      _pageField.text = '${clampedPage + 1}';
      _cache = PageImageCache(doc);
      _modified = doc.isModified;
      _editRevision++;
      _selectedTextBlock = null;
      _newTextDraftActive = false;
      _selectedTextCharCount = 0;
      _imageSelectedOnPage = null;
      _selectedAnnotation = null;
      _activeSmartGuides = null;
    });
    AppScope.read(context).setTabModified(widget.tabId, doc.isModified);
    // Restaure le focus du lecteur pour que Ctrl+Z / Ctrl+Y fonctionnent immédiatement
    // après toute édition, ajout, déplacement ou suppression.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_isEditingTextField()) _focus.requestFocus();
    });
    // Correctif H6 : ne relance la recherche que si la barre de recherche est ouverte.
    if (_searchOpen && _search.query.isNotEmpty) {
      _search.run(keepIndex: keepIndex);
    }
    _loadLinks(doc, withOutline: newSizes.length != oldCount);
    _loadHeaderFooter(doc);
    if (_editMode) {
      _loadImages(doc);
      _loadAnnotations(doc);
    }
  }

  // ---------- Outils riches (Atelier Acrobat Pro) ----------

  Future<void> _runStudioOp(Future<void> Function(DawalDocument doc) op, {String? successMessage}) async {
    final doc = _doc;
    if (doc == null || _anyBusy) return;
    if (!await _ensureEditAllowed()) return;
    setState(() => _studioBusy = true);
    try {
      await op(doc);
      if (!mounted) return;
      _afterEdit(doc);
      if (successMessage != null) showInfo(context, successMessage);
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _studioBusy = false);
    }
  }

  Future<void> _addTextBox(RichTextBoxDto spec) async {
    final wasAddText = _studio.tool == StudioTool.addText;
    await _runStudioOp((doc) => doc.addTextBox(spec: spec));
    // Revient automatiquement en mode sélection après validation directe de « Ajouter un texte »,
    // sans écraser un autre outil si l'utilisateur venait de changer d'outil.
    if (mounted && wasAddText && _studio.tool == StudioTool.addText) {
      setState(() => _studio.tool = StudioTool.selectEdit);
    }
  }

  void _onTextBlockSelected(TextBlockDto? block, String currentText) {
    final changedBlock = _selectedTextBlock?.page != block?.page || _selectedTextBlock?.index != block?.index;
    _selectedTextBlock = block;
    if (block != null && changedBlock) {
      // Synchronise INTÉGRALEMENT le panneau gauche avec le bloc sélectionné sans perdre la
      // précision exacte de la taille, de l'interligne ou de l'espacement.
      var fam = block.fontName;
      final dash = fam.indexOf('-');
      if (dash > 0) fam = fam.substring(0, dash);
      fam = fam.replaceAll(RegExp(r'(MT|PS|PSMT)$'), '');
      final match = fam.isNotEmpty
          ? _fonts.where((f) => f.toLowerCase() == fam.toLowerCase()).firstOrNull
          : null;
      if (match != null) {
        _studio.fontFamily = match;
      } else {
        final fallback = switch (block.family) {
          1 => 'Times New Roman',
          2 => 'Courier New',
          _ => 'Arial',
        };
        _studio.fontFamily = _fonts.contains(fallback) ? fallback : (_fonts.isNotEmpty ? _fonts.first : fallback);
      }
      _studio.fontSize = block.fontSize.clamp(4.0, 200.0);
      _studio.bold = block.bold;
      _studio.italic = block.italic;
      _studio.underline = block.underline;
      _studio.strikethrough = block.strikethrough;
      _studio.textColor = block.color;
      _studio.textBgColor = block.backgroundColor;
      _studio.textAlign = block.align;
      _studio.lineSpacing = block.lineSpacing.clamp(0.85, 3.5);
      _studio.charSpacing = block.charSpacing.clamp(-2.0, 20.0);
      final (bullet, numbered) = detectListMode(block.text);
      _studio.bulletList = bullet;
      _studio.numberedList = numbered;
    } else if (block == null && changedBlock) {
      _selectedTextCharCount = 0;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && !_isEditingTextField()) _focus.requestFocus();
      });
    }
    if (mounted && changedBlock) setState(() {});
  }

  void _onActiveTextStyleChanged(
    RichSpanStyle style,
    int selectedCharCount,
    int? blockBg,
    TextAlignDto align,
    double lineSpacing,
  ) {
    final match = style.fontFamily.isNotEmpty
        ? _fonts.where((f) => f.toLowerCase() == style.fontFamily.toLowerCase()).firstOrNull
        : null;
    if (match != null) {
      _studio.fontFamily = match;
    }
    _studio.fontSize = style.fontSize.clamp(4.0, 200.0);
    _studio.bold = style.bold;
    _studio.italic = style.italic;
    _studio.underline = style.underline;
    _studio.strikethrough = style.strikethrough;
    _studio.textColor = style.color;
    _studio.textBgColor = selectedCharCount > 0 ? style.backgroundColor : blockBg;
    _studio.textAlign = align;
    _studio.lineSpacing = lineSpacing.clamp(0.85, 3.5);
    _studio.charSpacing = style.charSpacing.clamp(-2.0, 20.0);
    _selectedTextCharCount = selectedCharCount;
    if (mounted) setState(() {});
  }

  void _onFormatAction(TextFormatAction action) {
    if ((_selectedTextBlock != null && _studio.tool == StudioTool.selectEdit) ||
        (_newTextDraftActive && _studio.tool == StudioTool.addText)) {
      setState(() {
        _liveStyleRevision++;
        _formatCommand = TextFormatCommand(revision: _liveStyleRevision, action: action);
      });
      return;
    }
    setState(() {
      if (_studio.tool != StudioTool.addText) {
        _studio.tool = StudioTool.addText;
      }
      _liveStyleRevision++;
      _formatCommand = TextFormatCommand(revision: _liveStyleRevision, action: action);
    });
  }

  Future<void> _restyleTextBlock(TextBlockDto block, RichTextBoxDto spec) => _runStudioOp(
        (doc) => doc.restyleBlock(
          page: block.page,
          index: block.index,
          expected: block.text,
          spec: spec,
        ),
      );

  Future<void> _duplicateTextBlock(TextBlockDto block, RichTextBoxDto spec) => _runStudioOp(
        (doc) => doc.addTextBox(spec: spec),
        successMessage: 'Bloc de texte dupliqué sur la page ${spec.page + 1}.',
      );

  Future<void> _pasteClipboardOnPage() async {
    final doc = _doc;
    if (doc == null || !_editMode || _anyBusy || _sizes.isEmpty) return;
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final raw = data?.text;
    if (raw == null || raw.trim().isEmpty || !mounted) return;
    final normalized = raw.replaceAll('\r\n', '\n').replaceAll('\r', '\n');

    final click = _lastPageClickPt;
    final page = (click != null && click.$1 < _sizes.length) ? click.$1 : _currentPage.clamp(0, _sizes.length - 1);
    final pageSize = _sizes[page];
    final marginL = _studio.margins.leftPt;
    final marginR = _studio.margins.rightPt;
    final usableW = math.max(120.0, pageSize.width - marginL - marginR);

    final copied = DawalRichClipboard.copiedBlock;
    final copiedSpans = DawalRichClipboard.spans;
    final bool matchesRich = DawalRichClipboard.plainText == normalized && copiedSpans != null && copiedSpans.isNotEmpty;

    final double widthPt = matchesRich && copied != null
        ? copied.rect.width.clamp(80.0, usableW).toDouble()
        : math.min(340.0, usableW);

    double xPt;
    double yPt;
    final clickInsideCopied = click != null &&
        matchesRich &&
        copied != null &&
        click.$1 == copied.page &&
        click.$2.dx >= copied.rect.x - 6.0 &&
        click.$2.dx <= copied.rect.x + math.max(copied.rect.width, 40.0) + 6.0 &&
        click.$2.dy >= copied.rect.y - 6.0 &&
        click.$2.dy <= copied.rect.y + math.max(copied.rect.height, copied.fontSize * 1.5) + 6.0;
    if (click != null && click.$1 == page && !clickInsideCopied) {
      xPt = click.$2.dx.clamp(8.0, math.max(8.0, pageSize.width - widthPt - 8.0)).toDouble();
      yPt = click.$2.dy.clamp(8.0, math.max(8.0, pageSize.height - 32.0)).toDouble();
    } else if (matchesRich && copied != null && copied.page == page) {
      xPt = copied.rect.x.clamp(8.0, math.max(8.0, pageSize.width - widthPt - 8.0)).toDouble();
      final below = copied.rect.y + math.max(copied.rect.height, copied.fontSize * 1.5) + 14.0;
      yPt = below + 24.0 < pageSize.height ? below : math.max(_studio.margins.topPt + 12.0, 72.0);
    } else {
      xPt = marginL;
      yPt = math.max(_studio.margins.topPt + 16.0, 96.0);
    }

    final RichTextBoxDto spec;
    if (matchesRich) {
      final firstStyle = copiedSpans.first.style;
      spec = RichTextBoxDto(
        page: page,
        rect: TextRectDto(x: xPt, y: yPt, width: widthPt, height: 0.0),
        text: normalized,
        fontFamily: firstStyle.fontFamily,
        fontSize: firstStyle.fontSize,
        bold: firstStyle.bold,
        italic: firstStyle.italic,
        underline: firstStyle.underline,
        strikethrough: firstStyle.strikethrough,
        color: firstStyle.color,
        backgroundColor: copied?.backgroundColor,
        align: copied?.align ?? _studio.textAlign,
        lineSpacing: copied?.lineSpacing ?? _studio.lineSpacing,
        charSpacing: firstStyle.charSpacing,
        spans: [for (final r in copiedSpans) r.style.toDto(r.text)],
      );
    } else {
      spec = RichTextBoxDto(
        page: page,
        rect: TextRectDto(x: xPt, y: yPt, width: widthPt, height: 0.0),
        text: normalized,
        fontFamily: _studio.fontFamily,
        fontSize: _studio.fontSize,
        bold: _studio.bold,
        italic: _studio.italic,
        underline: _studio.underline,
        strikethrough: _studio.strikethrough,
        color: _studio.textColor,
        backgroundColor: _studio.textBgColor,
        align: _studio.textAlign,
        lineSpacing: _studio.lineSpacing,
        charSpacing: _studio.charSpacing,
        spans: const [],
      );
    }
    await _runStudioOp(
      (d) => d.addTextBox(spec: spec),
      successMessage: 'Texte collé sur la page ${page + 1}.',
    );
    if (mounted) {
      _lastPageClickPt = (page, Offset(xPt, math.min(pageSize.height - 40.0, yPt + 28.0)));
    }
  }

  Future<void> _moveTextBlock(TextBlockDto block, double dxPt, double dyPt) => _runStudioOp(
        (doc) => doc.moveBlock(
          page: block.page,
          index: block.index,
          expected: block.text,
          dxPt: dxPt,
          dyPt: dyPt,
        ),
      );

  Future<void> _deleteTextBlock(TextBlockDto block) => _runStudioOp(
        (doc) => doc.deleteBlock(
          page: block.page,
          index: block.index,
          expected: block.text,
        ),
      );

  Future<void> _addShape(ShapeSpecDto spec) => _runStudioOp((doc) => doc.addShape(spec: spec));

  Future<void> _addTable(TableSpecDto spec) => _runStudioOp(
        (doc) => doc.addTable(spec: spec),
        successMessage: 'Tableau inséré sur la page ${spec.page + 1}.',
      );

  Future<void> _loadHeaderFooter(DawalDocument doc) async {
    try {
      final hf = await doc.headerFooter();
      if (mounted && identical(doc, _doc)) setState(() => _headerFooter = hf);
    } catch (_) {}
  }

  Future<void> _openHeaderFooterDialog() async {
    final doc = _doc;
    if (doc == null || _anyBusy) return;
    final res = await showHeaderFooterDialog(
      context,
      fonts: _fonts,
      margins: _studio.margins,
      pageCount: _sizes.length,
      initial: _headerFooter,
    );
    if (res == null || !mounted) return;
    switch (res) {
      case ApplyHeaderFooter(:final spec):
        await _runStudioOp(
          (d) => d.setHeaderFooter(spec: spec),
          successMessage: 'En-tête et pied de page appliqués au document.',
        );
      case RemoveHeaderFooter():
        await _runStudioOp(
          (d) => d.removeHeaderFooter(),
          successMessage: 'En-tête et pied de page supprimés.',
        );
    }
  }

  Future<void> _openNewTableBuilder() async {
    final pageW = _sizes.isNotEmpty ? _sizes[_currentPage.clamp(0, _sizes.length - 1)].width : 595.0;
    final marginLeft = _studio.margins.leftPt;
    final marginRight = _studio.margins.rightPt;
    final usableW = math.max(160.0, pageW - marginLeft - marginRight);
    final res = await showTableBuilderDialog(
      context,
      fonts: _fonts,
      initial: null,
      maxPageWidthPt: usableW,
      isEditingExisting: false,
    );
    if (res == null || !mounted) return;
    setState(() => _studio.pendingTable = res.draft);
    if (res.placeInteractive) {
      setState(() => _studio.tool = StudioTool.table);
      showInfo(context, 'Cliquez ou glissez sur la page pour placer le tableau.');
    } else {
      final x = marginLeft + math.max(0.0, (usableW - res.draft.widthPt) / 2);
      final y = math.max(_studio.margins.topPt + 12.0, 96.0);
      await _addTable(res.draft.toSpec(page: _currentPage, x: x, y: y));
    }
  }

  Future<void> _editTableAnnotation(PageAnnotationDto annot) async {
    final doc = _doc;
    if (doc == null || _anyBusy) return;
    TableSpecDto existing;
    try {
      existing = await doc.tableSpec(page: annot.page, index: annot.index);
    } catch (e) {
      if (mounted) showError(context, e);
      return;
    }
    if (!mounted) return;
    final pageSize = _sizes.isNotEmpty
        ? _sizes[annot.page.clamp(0, _sizes.length - 1)]
        : const PageSizeDto(width: 595.0, height: 842.0);
    final res = await showTableBuilderDialog(
      context,
      fonts: _fonts,
      initial: TableDraft.fromSpec(existing),
      maxPageWidthPt: math.max(200.0, pageSize.width - 24.0),
      isEditingExisting: true,
    );
    if (res == null || !mounted) return;
    final clampedW = res.draft.widthPt
        .clamp(48.0, math.max(48.0, pageSize.width - 16.0))
        .toDouble();
    final clampedX = existing.x
        .clamp(8.0, math.max(8.0, pageSize.width - clampedW - 8.0))
        .toDouble();
    final clampedY = existing.y
        .clamp(8.0, math.max(8.0, pageSize.height - 24.0))
        .toDouble();
    final updatedSpec = res.draft.toSpec(
      page: annot.page,
      x: clampedX,
      y: clampedY,
      width: clampedW,
    );
    await _runStudioOp(
      (d) => d.replaceTable(page: annot.page, index: annot.index, spec: updatedSpec),
      successMessage: 'Tableau mis à jour sur la page ${annot.page + 1}.',
    );
  }

  Future<void> _editSelectedTable() async {
    final a = _selectedAnnotationObj;
    if (a == null || a.kind != 'table') return;
    await _editTableAnnotation(a);
  }

  Future<void> _openSignatureStudio() async {
    final sig = await showSignatureStudioDialog(
      context,
      savedSignatures: _studio.savedSignatures,
      onDeleteSaved: (id) async {
        await _studio.deleteSignature(id);
        if (mounted) setState(() {});
      },
    );
    if (sig == null || !mounted) return;
    await _studio.saveSignature(sig);
    if (!mounted) return;
    setState(() {
      if (!_editMode) _editMode = true;
      _studio.tool = StudioTool.signature;
    });
    showInfo(context, 'Signature prête : cliquez ou glissez sur la page pour la poser.');
  }

  Future<void> _placeSignature(int page, TextRectDto rect, SavedSignature sig) async {
    switch (sig.kind) {
      case SignatureKind.drawn:
        final strokes = [
          for (final s in sig.strokes)
            ShapeStrokeDto(
              points: [
                for (final p in s) StrokePointDto(x: rect.x + p.dx * rect.width, y: rect.y + p.dy * rect.height),
              ],
            ),
        ];
        await _runStudioOp(
          (doc) => doc.addShape(
            spec: ShapeSpecDto(
              page: page,
              kind: ShapeKindDto.freehand,
              rect: rect,
              strokes: strokes,
              strokeColor: sig.color,
              fillColor: null,
              strokeWidth: sig.strokeWidth,
              opacity: 1.0,
            ),
          ),
          successMessage: 'Signature posée sur la page ${page + 1}.',
        );
      case SignatureKind.typed:
        final size = (rect.height * 0.72).clamp(12.0, 48.0);
        await _runStudioOp(
          (doc) => doc.addTextBox(
            spec: RichTextBoxDto(
              page: page,
              rect: rect,
              text: sig.typedText,
              fontFamily: sig.fontFamily,
              fontSize: size,
              bold: true,
              italic: true,
              underline: false,
              strikethrough: false,
              color: sig.color,
              backgroundColor: null,
              align: TextAlignDto.left,
              lineSpacing: 1.15,
              charSpacing: 0.2,
              spans: const [],
            ),
          ),
          successMessage: 'Signature posée sur la page ${page + 1}.',
        );
      case SignatureKind.image:
        await _runStudioOp(
          (doc) => doc.addImageFile(page: page, rect: rect, imagePath: sig.imagePath),
          successMessage: 'Signature posée sur la page ${page + 1}.',
        );
    }
  }

  Future<void> _pickImageToPlace() async {
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp']),
      ],
    );
    if (file == null || !mounted) return;
    // Correctif M5 : calcule les vraies proportions de l'image pour éviter tout étirement.
    var ratio = 4 / 3;
    try {
      final bytes = await File(file.path).readAsBytes();
      final codec = await ui.instantiateImageCodec(bytes);
      final frame = await codec.getNextFrame();
      if (frame.image.height > 0) {
        ratio = (frame.image.width / frame.image.height).clamp(0.25, 4.0);
      }
      frame.image.dispose();
      codec.dispose();
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _studio.pendingImagePath = file.path;
      _studio.pendingImageAspectRatio = ratio;
      _studio.tool = StudioTool.addImage;
    });
    showInfo(context, 'Cliquez ou glissez sur la page pour placer l\'image.');
  }

  Future<void> _placeImage(int page, TextRectDto rect, String imagePath) async {
    await _runStudioOp(
      (doc) => doc.addImageFile(page: page, rect: rect, imagePath: imagePath),
      successMessage: 'Image insérée sur la page ${page + 1}.',
    );
    if (mounted) setState(() => _studio.tool = StudioTool.selectEdit);
  }

  Future<void> _rotateCurrentPage(int delta) => _runStudioOp(
        (doc) => doc.rotatePage(page: _currentPage, deltaDegrees: delta),
        successMessage: 'Page ${_currentPage + 1} pivotée.',
      );

  Future<void> _addBlankPage(CreatePageFormatDto format, bool landscape) async {
    final target = _currentPage + 1;
    await _runStudioOp(
      (doc) => doc.insertBlankPage(afterPage: _currentPage, format: format, landscape: landscape),
      successMessage: 'Nouvelle page ajoutée (page ${target + 1}).',
    );
    if (mounted && target < _sizes.length) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _goToPage(target));
    }
  }

  Future<void> _addImagePage() async {
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp']),
      ],
    );
    if (file == null || !mounted) return;
    final target = _currentPage + 1;
    await _runStudioOp(
      (doc) => doc.appendImagePage(
        imagePath: file.path,
        afterPage: _currentPage,
        format: CreatePageFormatDto.a4,
        orientation: CreateOrientationDto.auto,
        marginPt: 28.35,
      ),
      successMessage: 'Page image ajoutée (page ${target + 1}).',
    );
    if (mounted && target < _sizes.length) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _goToPage(target));
    }
  }

  Future<void> _deleteCurrentPage() async {
    if (_sizes.length <= 1) return;
    final p = _currentPage;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Supprimer la page ${p + 1} ?'),
        content: const Text('Cette page sera retirée du document (vous pourrez toujours annuler avec Ctrl+Z).'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Annuler')),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Supprimer'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    await _runStudioOp(
      (doc) => doc.deletePage(page: p),
      successMessage: 'Page ${p + 1} supprimée.',
    );
  }

  // ---------- Images (mode Modifier) ----------

  Future<void> _loadImages(DawalDocument doc) async {
    try {
      final images = await doc.images();
      final byPage = <int, List<PageImageDto>>{};
      for (final im in images) {
        byPage.putIfAbsent(im.page, () => []).add(im);
      }
      if (mounted && identical(doc, _doc)) setState(() => _imagesByPage = byPage);
    } catch (_) {
      if (mounted) setState(() => _imagesByPage = const {});
    }
  }

  Future<void> _loadAnnotations(DawalDocument doc) async {
    final byPage = <int, List<PageAnnotationDto>>{};
    final count = doc.pageCount;
    for (var p = 0; p < count; p++) {
      try {
        final list = await doc.pageAnnotations(page: p);
        if (list.isNotEmpty) byPage[p] = list;
      } catch (_) {}
    }
    if (mounted && identical(doc, _doc)) setState(() => _annotationsByPage = byPage);
  }

  Future<void> _moveAnnotation(PageAnnotationDto a, double dxPt, double dyPt) => _runStudioOp(
        (doc) => doc.moveAnnotation(page: a.page, index: a.index, dxPt: dxPt, dyPt: dyPt),
      );

  Future<void> _deleteAnnotation(PageAnnotationDto a) => _runStudioOp(
        (doc) => doc.deleteAnnotation(page: a.page, index: a.index),
      );

  Future<void> _duplicateAnnotation(PageAnnotationDto a) {
    final pageH = a.page < _sizes.length ? _sizes[a.page].height : 842.0;
    final pageW = a.page < _sizes.length ? _sizes[a.page].width : 595.0;
    final w = a.rect.width;
    final h = a.rect.height;
    final maxX = math.max(8.0, pageW - w - 8.0);
    final maxY = math.max(8.0, pageH - h - 8.0);
    final preferredY = a.rect.y + (h + 12.0).clamp(16.0, 140.0).toDouble();
    final targetY = (preferredY <= maxY ? preferredY : math.max(8.0, a.rect.y - 20.0)).clamp(8.0, maxY).toDouble();
    final preferredX = a.rect.x + 14.0;
    final targetX = (preferredX <= maxX ? preferredX : math.max(8.0, a.rect.x - 14.0)).clamp(8.0, maxX).toDouble();
    final dx = targetX - a.rect.x;
    final dy = targetY - a.rect.y;
    return _runStudioOp(
      (doc) => doc.duplicateAnnotation(page: a.page, index: a.index, dxPt: dx, dyPt: dy),
      successMessage: '${annotationKindLabel(a.kind)} dupliqué sur la page ${a.page + 1}.',
    );
  }

  Future<void> _duplicateImage(PageImageDto im) {
    final pageH = im.page < _sizes.length ? _sizes[im.page].height : 842.0;
    final pageW = im.page < _sizes.length ? _sizes[im.page].width : 595.0;
    final nx = (im.rect.x + 18.0).clamp(8.0, math.max(8.0, pageW - im.rect.width - 8.0)).toDouble();
    final ny = (im.rect.y + 18.0).clamp(8.0, math.max(8.0, pageH - im.rect.height - 8.0)).toDouble();
    return _runStudioOp(
      (doc) => doc.duplicateImage(
        page: im.page,
        placement: im.placement,
        name: im.name,
        target: TextRectDto(x: nx, y: ny, width: im.rect.width, height: im.rect.height),
      ),
      successMessage: 'Image dupliquée sur la page ${im.page + 1}.',
    );
  }

  Future<void> _transformImage(PageImageDto im, TextRectDto? target) async {
    final doc = _doc;
    if (doc == null || _anyBusy || !await _ensureEditAllowed()) return;
    setState(() => _studioBusy = true);
    try {
      await doc.transformImage(page: im.page, placement: im.placement, name: im.name, target: target);
      if (mounted) _afterEdit(doc);
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _studioBusy = false);
    }
  }

  Future<void> _replaceImageFile(PageImageDto im) async {
    final doc = _doc;
    if (doc == null || _anyBusy || !await _ensureEditAllowed()) return;
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Images', extensions: ['jpg', 'jpeg', 'png', 'webp', 'bmp']),
      ],
    );
    if (file == null || !mounted) return;
    setState(() => _studioBusy = true);
    try {
      await doc.replaceImage(objectId: im.objectId, objectGen: im.objectGen, imagePath: file.path);
      if (mounted) {
        showInfo(context, 'Image remplacée (même place, même taille).');
        _afterEdit(doc);
      }
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _studioBusy = false);
    }
  }

  // ---------- Liens et signets ----------

  Future<void> _loadLinks(DawalDocument doc, {bool withOutline = false}) async {
    try {
      final links = await doc.links();
      final byPage = <int, List<PageLinkDto>>{};
      for (final l in links) {
        byPage.putIfAbsent(l.page, () => []).add(l);
      }
      if (mounted && identical(doc, _doc)) setState(() => _linksByPage = byPage);
    } catch (_) {
      // Liens illisibles : le document reste lisible, simplement sans zones cliquables.
    }
    if (!withOutline) return;
    try {
      final outline = await doc.outline();
      if (mounted && identical(doc, _doc)) {
        setState(() {
          _outline = outline;
          _showOutline = outline.isNotEmpty; // comme Acrobat : le sommaire s'ouvre s'il existe
        });
      }
    } catch (_) {
      if (mounted) setState(() => _outline = const []);
    }
  }

  Future<void> _followTarget({String? uri, int? destPage, double? destTop}) async {
    if (uri != null) {
      try {
        await openLink(url: uri);
      } catch (e) {
        if (mounted) showError(context, e);
      }
      return;
    }
    if (destPage == null || _sizes.isEmpty || !_scroll.hasClients) return;
    final page = destPage.clamp(0, _sizes.length - 1);
    _backStack.add(_scroll.offset);
    if (_backStack.length > 50) _backStack.removeAt(0);
    final f = _effectiveZoom * _ptToPx;
    final top = _offsetOfPage(page) + (destTop == null ? 0 : _pageGap / 2 + destTop * f - 12);
    final target = top.clamp(0.0, _scroll.position.maxScrollExtent);
    setState(() {}); // affiche le bouton « Revenir »
    if ((target - _scroll.offset).abs() > _scroll.position.viewportDimension * 3) {
      _scroll.jumpTo(target);
    } else {
      _scroll.animateTo(target, duration: const Duration(milliseconds: 240), curve: Curves.easeOutCubic);
    }
  }

  void _followLink(PageLinkDto l) => _followTarget(uri: l.uri, destPage: l.destPage, destTop: l.destTop);

  void _goBack() {
    if (_backStack.isEmpty || !_scroll.hasClients) return;
    final offset = _backStack.removeLast();
    setState(() {});
    _scroll.jumpTo(offset.clamp(0.0, _scroll.position.maxScrollExtent));
  }

  Future<void> _replaceCurrent() async {
    final doc = _doc;
    final hit = _search.currentHit;
    if (doc == null || hit == null || _anyBusy) return;
    if (!await _ensureEditAllowed()) return;
    final index = _search.current;
    setState(() => _replacing = true);
    try {
      final report = await doc.replace(
        query: _search.query,
        replacement: _replaceField.text,
        options: _search.options,
        targets: [hit],
      );
      if (!mounted) return;
      if (report.replaced == 0) {
        showError(context, 'Cette occurrence n\'a pas pu être remplacée.');
      } else if (report.substituted > 0) {
        showInfo(context, 'Occurrence remplacée avec une police de substitution.');
      } else if (report.systemFont > 0) {
        showInfo(context, 'Occurrence remplacée avec la police d\'origine installée.');
      } else if (report.compatibleFont > 0) {
        showInfo(context, 'Occurrence remplacée avec une police compatible (mêmes largeurs que l\'originale).');
      }
      _afterEdit(doc, keepIndex: index);
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _replacing = false);
    }
    _replaceFocus.requestFocus();
  }

  /// Valide la modification d'une ligne ou d'un bloc (outil « Modifier le texte »).
  Future<bool> _commitLine(
    TextBlockDto line,
    String text, {
    double? maxWidthPt,
    double? dxPt,
  }) async {
    final doc = _doc;
    if (doc == null || _anyBusy) return false;
    if (!await _ensureEditAllowed()) return false;
    setState(() => _studioBusy = true);
    try {
      final report = await doc.replaceBlock(
        page: line.page,
        index: line.index,
        expected: line.text,
        newText: text,
        maxWidthPt: maxWidthPt,
        dxPt: dxPt,
      );
      if (!mounted) return false;
      if (report.replaced == 0) return false;
      if (report.substituted > 0) {
        showInfo(context, 'Police d\'origine introuvable : texte écrit avec une police de substitution.');
      } else if (report.systemFont > 0) {
        showInfo(context, 'Texte écrit avec la police d\'origine installée sur l\'ordinateur.');
      } else if (report.compatibleFont > 0) {
        showInfo(context, 'Texte écrit avec une police compatible (mêmes largeurs que l\'originale).');
      }
      _afterEdit(doc);
      return true;
    } catch (e) {
      if (mounted) showError(context, e);
      return false;
    } finally {
      if (mounted) setState(() => _studioBusy = false);
    }
  }

  bool _historyBusy = false;

  /// Annuler (Ctrl+Z) ou Rétablir (Ctrl+Y) la dernière modification du document.
  Future<void> _undoRedo({required bool redo}) async {
    final doc = _doc;
    if (doc == null || _anyBusy) return;
    if ((redo ? doc.redoLabel : doc.undoLabel) == null) return;
    setState(() => _historyBusy = true);
    try {
      final done = redo ? await doc.redo() : await doc.undo();
      if (done && mounted) _afterEdit(doc);
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _historyBusy = false);
    }
  }

  void _toggleEditMode() {
    setState(() {
      _editMode = !_editMode;
      _activeSmartGuides = null;
    });
    final doc = _doc;
    if (_editMode && doc != null) {
      _loadImages(doc);
      _loadAnnotations(doc);
    }
    _focus.requestFocus();
  }

  Future<void> _replaceAll() async {
    final doc = _doc;
    if (doc == null || !_search.hasHits || _anyBusy) return;
    if (!await _ensureEditAllowed()) return;
    setState(() => _replacing = true);
    try {
      final report = await doc.replace(query: _search.query, replacement: _replaceField.text, options: _search.options);
      if (!mounted) return;
      final n = report.replaced;
      final msg = n == 0
          ? 'Aucune occurrence remplacée'
          : n == 1
          ? '1 occurrence remplacée'
          : '${formatCount(n)} occurrences remplacées';
      final details = [
        if (report.systemFont > 0) '${formatCount(report.systemFont)} avec la police d\'origine installée',
        if (report.compatibleFont > 0) '${formatCount(report.compatibleFont)} avec une police compatible',
        if (report.substituted > 0) '${formatCount(report.substituted)} avec une police de substitution',
      ];
      final suffix = details.isEmpty ? '' : ', dont ${details.join(' et ')}';
      showInfo(context, '$msg$suffix.');
      _afterEdit(doc);
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _replacing = false);
    }
  }

  // ---------- OCR ----------

  Future<void> _refreshScannedPages(DawalDocument doc) async {
    try {
      final pages = await doc.pagesWithoutText();
      if (mounted && identical(doc, _doc)) setState(() => _scannedPages = pages.toList());
    } catch (_) {
      // Sans texte extractible, on ne propose simplement pas l'OCR.
    }
  }

  /// Reconnaît le texte des pages scannées, page par page (pour afficher l'avancement).
  Future<void> _runOcr({List<int>? overridePages, bool forceEditable = false}) async {
    final doc = _doc;
    final pages = overridePages ?? List.of(_scannedPages);
    if (doc == null || _ocrRunning || pages.isEmpty) return;
    if (!await _ensureEditAllowed()) return;
    if (!mounted) return;
    final models = ocrModelsInfo();
    final bool editable;
    final bool arabic;
    if (forceEditable) {
      editable = true;
      arabic = false;
    } else {
      final choice = await showOcrDialog(context, models, pages.length);
      if (choice == null || !mounted) return;
      editable = choice.editable;
      arabic = choice.arabic;
    }
    setState(() {
      _ocrRunning = true;
      _ocrDone = 0;
      _ocrTotal = pages.length;
      _ocrStatus = 'Préparation de la reconnaissance…';
    });
    var words = 0;
    var confidence = 0.0;
    try {
      if (!models.available) {
        setState(() => _ocrStatus = 'Téléchargement des modèles OCR…');
        await downloadOcrModels();
      }
      if (arabic && !models.arabicAvailable) {
        if (mounted) setState(() => _ocrStatus = 'Téléchargement du modèle arabe…');
        await downloadOcrArabic();
      }
      for (final p in pages) {
        if (!mounted) return;
        setState(() => _ocrStatus = 'Reconnaissance du texte : page ${p + 1} (${_ocrDone + 1} sur ${pages.length})…');
        final report = await doc.runOcrMode(pages: Uint32List.fromList([p]), editable: editable);
        words += report.words;
        confidence += report.meanConfidence * report.words;
        if (mounted) setState(() => _ocrDone++);
      }
      if (!mounted) return;
      final mean = words == 0 ? 0 : (confidence / words * 100).round();
      showInfo(
        context,
        words == 0
            ? 'Aucun texte reconnu sur ces pages.'
            : 'Texte reconnu : ${formatCount(words)} mots sur ${pages.length} page(s) (confiance $mean %). '
                  '${editable ? 'Chaque texte est maintenant modifiable avec « Modifier ». ' : ''}'
                  'Enregistrez pour le conserver.',
      );
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) {
        setState(() => _ocrRunning = false);
        _afterEdit(doc);
        _refreshScannedPages(doc);
      }
    }
  }

  // ---------- Enregistrement ----------

  Future<void> _save({bool saveAs = false}) async {
    final doc = _doc;
    if (doc == null || _anyBusy) return;
    final oldPath = _path;
    final mustPrompt = saveAs || oldPath == null;
    var target = oldPath ?? '';
    if (mustPrompt) {
      final sep = oldPath?.lastIndexOf(RegExp(r'[\\/]')) ?? -1;
      final location = await getSaveLocation(
        acceptedTypeGroups: const [pdfTypeGroup],
        initialDirectory: oldPath != null && sep > 0 ? oldPath.substring(0, sep) : null,
        suggestedName: oldPath != null ? oldPath.substring(sep + 1) : 'nouveau_document.pdf',
        confirmButtonText: 'Enregistrer',
      );
      if (location == null || !mounted) return;
      target = location.path;
      if (!target.toLowerCase().endsWith('.pdf')) target = '$target.pdf';
    } else if (!_modified) {
      showInfo(context, 'Aucune modification à enregistrer.');
      return;
    }
    setState(() => _saving = true);
    try {
      await doc.saveAs(path: target);
      if (!mounted) return;
      setState(() => _modified = doc.isModified);
      AppScope.read(context).setTabModified(widget.tabId, doc.isModified);
      final name = target.split(RegExp(r'[\\/]')).last;
      showInfo(context, 'Document enregistré : $name');
      if (target != oldPath) {
        AppScope.read(context).documentSavedAs(oldPath, target, doc.pageCount, tabId: widget.tabId);
      } else {
        AppScope.read(context).documentOpened(target, doc.pageCount);
      }
    } catch (e) {
      if (mounted) showError(context, e);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  /// Vrai lorsqu'un champ de texte (TextField) détient actuellement le focus clavier.
  bool _isEditingTextField() {
    final ctx = FocusManager.instance.primaryFocus?.context;
    if (ctx == null) return false;
    if (ctx.widget is EditableText) return true;
    return ctx.findAncestorWidgetOfExactType<EditableText>() != null;
  }

  void _handleEscape() {
    if (_isEditingTextField()) return;
    if (_editMode && _studio.tool != StudioTool.selectEdit) {
      setState(() => _studio.tool = StudioTool.selectEdit);
    } else if (_editMode) {
      _toggleEditMode();
    }
  }

  KeyEventResult _handleViewerKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final ctrlPressed = HardwareKeyboard.instance.isControlPressed;
    final shiftPressed = HardwareKeyboard.instance.isShiftPressed;
    if (ctrlPressed && (event.logicalKey == LogicalKeyboardKey.keyZ || event.logicalKey == LogicalKeyboardKey.keyY)) {
      // Laisse le TextField gérer son propre Annuler/Rétablir natif lorsqu'il a le focus.
      if (_isEditingTextField()) return KeyEventResult.ignored;
      final isRedo = event.logicalKey == LogicalKeyboardKey.keyY || shiftPressed;
      _undoRedo(redo: isRedo);
      return KeyEventResult.handled;
    }
    if (ctrlPressed && event.logicalKey == LogicalKeyboardKey.keyV && _editMode) {
      if (_isEditingTextField()) return KeyEventResult.ignored;
      _pasteClipboardOnPage();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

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
        ctrl(LogicalKeyboardKey.digit1, control: true): () => _setZoom(1.0),
        ctrl(LogicalKeyboardKey.home, control: true): () => _goToPage(0),
        ctrl(LogicalKeyboardKey.end, control: true): () => _goToPage(_sizes.length - 1),
        ctrl(LogicalKeyboardKey.keyF, control: true): _openSearch,
        ctrl(LogicalKeyboardKey.keyH, control: true): () => _openSearch(replace: true),
        ctrl(LogicalKeyboardKey.keyS, control: true): _save,
        ctrl(LogicalKeyboardKey.arrowLeft, alt: true): _goBack,
        ctrl(LogicalKeyboardKey.keyS, control: true, shift: true): () => _save(saveAs: true),
        ctrl(LogicalKeyboardKey.keyE, control: true): _toggleEditMode,
        if (_editMode && !_searchOpen) ctrl(LogicalKeyboardKey.escape): _handleEscape,
        if (_searchOpen) ...{
          ctrl(LogicalKeyboardKey.escape): _closeSearch,
          ctrl(LogicalKeyboardKey.f3): _search.next,
          ctrl(LogicalKeyboardKey.f3, shift: true): _search.previous,
        },
      },
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        onKeyEvent: _handleViewerKey,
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
    Widget sep() =>
        Container(width: 1, height: 24, margin: const EdgeInsets.symmetric(horizontal: 6), color: palette.border);
    final width = MediaQuery.sizeOf(context).width;
    final compact = width < 1820;

    Widget modeBtn({
      required String tooltip,
      required IconData icon,
      required String label,
      required bool active,
      required VoidCallback onTap,
    }) {
      final fg = active ? Theme.of(context).colorScheme.onSurface : palette.muted;
      final bg = active ? palette.surfaceHigh : Colors.transparent;
      final borderSide = active ? BorderSide(color: palette.border) : BorderSide.none;
      final shape = RoundedRectangleBorder(borderRadius: BorderRadius.circular(6), side: borderSide);
      if (compact) {
        return Tooltip(
          message: tooltip,
          child: SizedBox(
            height: 32,
            width: 34,
            child: TextButton(
              onPressed: onTap,
              style: TextButton.styleFrom(
                padding: EdgeInsets.zero,
                foregroundColor: fg,
                backgroundColor: bg,
                shape: shape,
              ),
              child: Icon(icon, size: 17),
            ),
          ),
        );
      }
      return Tooltip(
        message: tooltip,
        child: SizedBox(
          height: 32,
          child: TextButton.icon(
            onPressed: onTap,
            icon: Icon(icon, size: 16),
            label: Text(label, style: TextStyle(fontSize: 13, fontWeight: active ? FontWeight.w600 : FontWeight.w500)),
            style: TextButton.styleFrom(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              foregroundColor: fg,
              backgroundColor: bg,
              shape: shape,
            ),
          ),
        ),
      );
    }

    return Container(
      height: 48,
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(bottom: BorderSide(color: palette.border)),
      ),
      child: LayoutBuilder(
        builder: (context, constraints) => SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          child: ConstrainedBox(
            constraints: BoxConstraints(minWidth: math.max(0.0, constraints.maxWidth - 16)),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (doc != null) ...[
                      _ToolbarAction(
                        tool: toolInfo(ToolKind.split),
                        label: 'Diviser',
                        compact: compact,
                        onTap: () => _openDiskTool(ToolKind.split),
                      ),
                      _ToolbarAction(
                        tool: toolInfo(ToolKind.merge),
                        label: 'Fusionner',
                        compact: compact,
                        onTap: () => AppScope.read(context).openTool(ToolKind.merge),
                      ),
                      _ToolbarAction(
                        tool: toolInfo(ToolKind.organize),
                        label: 'Organiser',
                        compact: compact,
                        onTap: () => _openDiskTool(ToolKind.organize),
                      ),
                      _ToolbarAction(
                        tool: toolInfo(ToolKind.compress),
                        label: 'Compresser',
                        compact: compact,
                        onTap: () => _openDiskTool(ToolKind.compress),
                      ),
                      _ToolbarAction(
                        tool: toolInfo(ToolKind.export),
                        label: 'Exporter',
                        compact: compact,
                        onTap: () => _openDiskTool(ToolKind.export),
                      ),
                      _ToolbarAction(tool: toolInfo(ToolKind.protect), label: 'Protéger', onTap: _protect, compact: compact),
                      sep(),
                      modeBtn(
                        tooltip: 'Rechercher (Ctrl+F) · Remplacer (Ctrl+H)',
                        icon: LucideIcons.search,
                        label: 'Rechercher',
                        active: _searchOpen,
                        onTap: () => _searchOpen ? _closeSearch() : _openSearch(),
                      ),
                      const SizedBox(width: 2),
                      modeBtn(
                        tooltip: 'Outils Modifier (Ctrl+E) : texte riche, polices, gras, souligné, tableaux, formes, coloriage',
                        icon: LucideIcons.pencilLine,
                        label: 'Modifier',
                        active: _editMode && _studio.tool != StudioTool.signature,
                        onTap: _toggleEditMode,
                      ),
                      const SizedBox(width: 2),
                      modeBtn(
                        tooltip: 'Signer : dessiner, saisir ou importer votre signature',
                        icon: LucideIcons.signature,
                        label: 'Signer',
                        active: _editMode && _studio.tool == StudioTool.signature,
                        onTap: () {
                          if (!_editMode) _toggleEditMode();
                          if (_studio.activeSignature == null) {
                            _openSignatureStudio();
                          } else {
                            setState(() => _studio.tool = StudioTool.signature);
                            showInfo(context, 'Cliquez ou glissez sur la page pour poser votre signature.');
                          }
                        },
                      ),
                      TapRegion(
                        groupId: dawalTextEditTapGroup,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            IconButton(
                              tooltip: doc.undoLabel == null ? 'Annuler (Ctrl+Z)' : 'Annuler : ${doc.undoLabel} (Ctrl+Z)',
                              onPressed: doc.undoLabel == null || _historyBusy ? null : () => _undoRedo(redo: false),
                              icon: const Icon(LucideIcons.undo2),
                            ),
                            IconButton(
                              tooltip: doc.redoLabel == null ? 'Rétablir (Ctrl+Y)' : 'Rétablir : ${doc.redoLabel} (Ctrl+Y)',
                              onPressed: doc.redoLabel == null || _historyBusy ? null : () => _undoRedo(redo: true),
                              icon: const Icon(LucideIcons.redo2),
                            ),
                          ],
                        ),
                      ),
                      if (_security?.encrypted ?? false) ...[
                        const SizedBox(width: 6),
                        _StatusPill(
                          icon: LucideIcons.lockKeyhole,
                          label: 'Protégé',
                          color: DawalColors.brand,
                          tooltip: 'Chiffré (${_security!.method})'
                              '${_security!.openPassword ? ' · mot de passe d\'ouverture' : ''}'
                              '${_security!.owner ? '' : ' · actions limitées par le propriétaire'}',
                        ),
                      ],
                      if (_signature.signed) ...[
                        const SizedBox(width: 6),
                        _StatusPill(
                          icon: LucideIcons.fileSignature,
                          label: 'Signé',
                          color: const Color(0xFF3B9C5A),
                          tooltip: _signature.signatures > 1
                              ? 'Document signé numériquement (${_signature.signatures} signatures)'
                              : 'Document signé numériquement',
                        ),
                      ],
                    ],
                  ],
                ),
                if (doc != null)
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      const SizedBox(width: 12),
                      if (_modified) ...[
                        Tooltip(
                          message: 'Ce document contient des modifications non enregistrées (Ctrl+S)',
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Container(
                                width: 6,
                                height: 6,
                                decoration: BoxDecoration(color: palette.muted, shape: BoxShape.circle),
                              ),
                              const SizedBox(width: 5),
                              Text(
                                'Non enregistré',
                                style: TextStyle(fontSize: 12, color: palette.muted, fontWeight: FontWeight.w500),
                              ),
                            ],
                          ),
                        ),
                        const SizedBox(width: 8),
                        SizedBox(
                          height: 32,
                          child: FilledButton.icon(
                            onPressed: _saving ? null : _save,
                            icon: _saving
                                ? SizedBox.square(
                                    dimension: 13,
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2,
                                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                                    ),
                                  )
                                : const Icon(LucideIcons.save, size: 15),
                            label: const Text('Enregistrer', style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600)),
                            style: FilledButton.styleFrom(
                              padding: const EdgeInsets.symmetric(horizontal: 12),
                              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(6)),
                            ),
                          ),
                        ),
                      ],
                      IconButton(
                        tooltip: 'Enregistrer sous… (Ctrl+Maj+S)',
                        onPressed: _saving ? null : () => _save(saveAs: true),
                        icon: const Icon(LucideIcons.fileDown),
                      ),
                      sep(),
                      if (_backStack.isNotEmpty)
                        IconButton(
                          tooltip: 'Revenir où vous étiez (Alt+←)',
                          onPressed: _goBack,
                          icon: const Icon(LucideIcons.arrowLeft),
                        ),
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
                      IconButton(tooltip: 'Zoom arrière (Ctrl -)', onPressed: _zoomOut, icon: const Icon(LucideIcons.zoomOut)),
                      PopupMenuButton<double>(
                        tooltip: 'Choisir le niveau de zoom (Ctrl+1 = 100 %)',
                        onSelected: (z) => z < 0 ? setState(() => _fitWidth = true) : _setZoom(z),
                        itemBuilder: (_) => [
                          for (final z in const [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0])
                            PopupMenuItem<double>(
                              value: z,
                              child: Row(
                                children: [
                                  SizedBox(
                                    width: 18,
                                    child: (!_fitWidth && (_zoom - z).abs() < 0.01)
                                        ? const Icon(LucideIcons.check, size: 15)
                                        : null,
                                  ),
                                  Text('${(z * 100).round()} %'),
                                ],
                              ),
                            ),
                          const PopupMenuDivider(),
                          PopupMenuItem<double>(
                            value: -1,
                            child: Row(
                              children: [
                                SizedBox(
                                  width: 18,
                                  child: _fitWidth ? const Icon(LucideIcons.check, size: 15) : null,
                                ),
                                const Text('Ajuster à la largeur'),
                              ],
                            ),
                          ),
                        ],
                        child: Container(
                          width: 64,
                          height: 32,
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            borderRadius: BorderRadius.circular(6),
                            border: Border.all(color: palette.border),
                          ),
                          child: Text(
                            '${(_effectiveZoom * 100).round()} %',
                            textAlign: TextAlign.center,
                            style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w500),
                          ),
                        ),
                      ),
                      IconButton(tooltip: 'Zoom avant (Ctrl +)', onPressed: _zoomIn, icon: const Icon(LucideIcons.zoomIn)),
                      IconButton(
                        tooltip: _fitWidth ? 'Revenir à 100 % (Ctrl 0)' : 'Ajuster à la largeur (Ctrl 0)',
                        isSelected: _fitWidth,
                        onPressed: _toggleFit,
                        icon: const Icon(LucideIcons.moveHorizontal),
                      ),
                      sep(),
                      _EngineMenu(
                        label: doc.engineLabel,
                        onSelected: _switchEngine,
                      ),
                      const SizedBox(width: 4),
                      IconButton(
                        tooltip: 'Miniatures des pages (panneau de droite)',
                        isSelected: _showThumbnails,
                        onPressed: () => setState(() => _showThumbnails = !_showThumbnails),
                        icon: const Icon(LucideIcons.panelRight),
                        selectedIcon: const Icon(LucideIcons.panelRight),
                      ),
                    ],
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// Page + zones cliquables des liens par-dessus.
  Widget _withLinks(List<PageLinkDto>? links, double pxPerPt, Widget page) {
    if (links == null || links.isEmpty) return page;
    return Stack(
      fit: StackFit.expand,
      children: [
        page,
        LinkLayer(links: links, pxPerPt: pxPerPt, onTap: _followLink),
      ],
    );
  }

  Widget _sidebarTabs(BuildContext context) {
    final palette = DawalPalette.of(context);
    Widget tab(String label, IconData icon, bool selected, VoidCallback onTap) => Expanded(
      child: TextButton.icon(
        onPressed: onTap,
        icon: Icon(icon, size: 16),
        label: Text(
          label,
          maxLines: 1,
          softWrap: false,
          overflow: TextOverflow.ellipsis,
        ),
        style: TextButton.styleFrom(
          foregroundColor: selected ? Theme.of(context).colorScheme.primary : palette.muted,
          backgroundColor: selected ? palette.surfaceHigh : null,
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(6)),
          visualDensity: VisualDensity.compact,
        ),
      ),
    );
    return Container(
      padding: const EdgeInsets.fromLTRB(8, 8, 8, 6),
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(bottom: BorderSide(color: palette.border)),
      ),
      child: Row(
        children: [
          tab('Pages', LucideIcons.layoutGrid, !_showOutline, () => setState(() => _showOutline = false)),
          const SizedBox(width: 6),
          tab('Signets', LucideIcons.bookmark, _showOutline, () => setState(() => _showOutline = true)),
        ],
      ),
    );
  }

  Widget _body(BuildContext context) {
    if (_loading) return const Center(child: CircularProgressIndicator());
    final doc = _doc;
    if (doc == null) return _ErrorState(error: _openError, onRetry: () => _open(widget.path));
    final showResults = _searchOpen && _resultsOpen && _search.query.isNotEmpty;
    final showOcr = _ocrRunning || (_scannedPages.isNotEmpty && !_ocrDismissed);
    // Disposition demandée façon Adobe Acrobat Pro :
    // [Panneau Modifier à gauche] · [Barre d'outils rapides] · [Page PDF au milieu] · [Miniatures/Pages à droite]
    return Row(
      children: [
        if (_editMode) ...[
          StudioEditPanel(
            studio: _studio,
            fonts: _fonts,
            pageCount: _sizes.length,
            currentPage: _currentPage,
            busy: _studioBusy,
            hasSelectedTextBlock:
                (_selectedTextBlock != null && _studio.tool == StudioTool.selectEdit) ||
                (_newTextDraftActive && _studio.tool == StudioTool.addText),
            selectedTextCharCount: _selectedTextCharCount,
            hasSelectedTable: _selectedAnnotationObj?.kind == 'table' && _studio.tool == StudioTool.selectEdit,
            hasHeaderFooter: _headerFooter != null,
            onChanged: () => setState(() {}),
            onFormatAction: _onFormatAction,
            onClose: _toggleEditMode,
            onOpenNewTableBuilder: _openNewTableBuilder,
            onEditSelectedTable: _editSelectedTable,
            onOpenHeaderFooter: _openHeaderFooterDialog,
            onOpenSignatureStudio: _openSignatureStudio,
            onPickImageToPlace: _pickImageToPlace,
            onRotatePage: _rotateCurrentPage,
            onAddBlankPage: _addBlankPage,
            onAddImagePage: _addImagePage,
            onDeleteCurrentPage: _deleteCurrentPage,
            onOpenOrganize: () => _openDiskTool(ToolKind.organize),
          ),
          StudioQuickRail(
            activeTool: _studio.tool,
            onSelectTool: (t) => setState(() {
              _studio.tool = t;
              _activeSmartGuides = null;
            }),
            onOpenTable: _openNewTableBuilder,
            onOpenSignature: _openSignatureStudio,
            onPickImage: _pickImageToPlace,
          ),
        ],
        Expanded(
          child: Column(
            children: [
              if (showOcr)
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                  decoration: BoxDecoration(
                    color: DawalPalette.of(context).surface,
                    border: Border(bottom: BorderSide(color: DawalPalette.of(context).border)),
                  ),
                  child: Center(
                    child: OcrBanner(
                      scannedPages: _scannedPages.length,
                      running: _ocrRunning,
                      done: _ocrDone,
                      total: _ocrTotal,
                      status: _ocrStatus,
                      onRun: _runOcr,
                      onDismiss: () => setState(() => _ocrDismissed = true),
                    ),
                  ),
                )
              else if (_editMode &&
                  !_ocrRunning &&
                  _editableBlockCount[_currentPage] == 0 &&
                  (_imagesByPage[_currentPage]?.isNotEmpty ?? false))
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
                  decoration: BoxDecoration(
                    color: DawalColors.brand.withValues(alpha: 0.12),
                    border: Border(bottom: BorderSide(color: DawalColors.brand.withValues(alpha: 0.35))),
                  ),
                  child: Wrap(
                    alignment: WrapAlignment.center,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    spacing: 8,
                    runSpacing: 6,
                    children: [
                      const Icon(LucideIcons.scanText, size: 16, color: DawalColors.brand),
                      const Text(
                        'Page scannée (texte non encore modifiable) : lancez l\'OCR pour éditer chaque ligne.',
                        style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w500),
                      ),
                      FilledButton.icon(
                        onPressed: () => _runOcr(overridePages: [_currentPage], forceEditable: true),
                        icon: const Icon(LucideIcons.wandSparkles, size: 14),
                        label: const Text('Rendre modifiable (OCR)', maxLines: 1, overflow: TextOverflow.ellipsis),
                        style: FilledButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                          visualDensity: VisualDensity.compact,
                        ),
                      ),
                    ],
                  ),
                )
              else if (_editMode && !_searchOpen)
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
                  decoration: BoxDecoration(
                    color: DawalPalette.of(context).surface,
                    border: Border(bottom: BorderSide(color: DawalPalette.of(context).border)),
                  ),
                  child: Center(
                    child: _EditHint(tool: _studio.tool, onClose: _toggleEditMode),
                  ),
                ),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, constraints) {
              if ((constraints.maxWidth - _viewportWidth).abs() > 0.5) {
                final newWidth = constraints.maxWidth;
                _viewportWidth = newWidth;
                // Correctif M2 : rafraîchit le % de zoom affiché dans la barre du haut.
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted) setState(() {});
                });
              }
              final dpr = MediaQuery.devicePixelRatioOf(context);
              final pxPerPt = _effectiveZoom * _ptToPx;
              final renderScale = pxPerPt * dpr;
              final viewer = Listener(
                onPointerDown: (_) {
                  if (!_isEditingTextField()) _focus.requestFocus();
                },
                // Ctrl + molette = zoom, comme dans Acrobat.
                onPointerSignal: (event) {
                  if (event is PointerScrollEvent && HardwareKeyboard.instance.isControlPressed) {
                    event.scrollDelta.dy < 0 ? _zoomIn() : _zoomOut();
                  }
                },
                child: ColoredBox(
                  color: DawalPalette.of(context).background,
                  child: ScrollConfiguration(
                    behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
                    child: Scrollbar(
                      controller: _scroll,
                      thumbVisibility: true,
                      notificationPredicate: (n) => n.metrics.axis == Axis.vertical,
                      child: Scrollbar(
                        controller: _hScroll,
                        notificationPredicate: (n) => n.depth == 0 && n.metrics.axis == Axis.horizontal,
                        child: SingleChildScrollView(
                          controller: _hScroll,
                          scrollDirection: Axis.horizontal,
                          child: SizedBox(
                            width: _contentWidth,
                            height: constraints.maxHeight,
                            child: ListView.builder(
                              controller: _scroll,
                              padding: const EdgeInsets.fromLTRB(0, 12, 0, 88),
                              itemCount: _sizes.length,
                              itemExtentBuilder: (i, _) => i < _sizes.length ? _pageSizePx(i).height + _pageGap : null,
                              itemBuilder: (context, i) {
                                final size = _pageSizePx(i);
                                final pageHits = _search.hitsByPage[i];
                                final pageLinks = _linksByPage[i];
                                final Widget tile = pageHits == null
                                    ? _PageTile(cache: _cache!, index: i, scale: renderScale)
                                    : CustomPaint(
                                        foregroundPainter: HitHighlightPainter(
                                          hits: [for (final h in pageHits) _search.hits[h]],
                                          current: _search.currentHit?.page == i ? _search.currentHit : null,
                                          pxPerPt: pxPerPt,
                                        ),
                                        child: _PageTile(cache: _cache!, index: i, scale: renderScale),
                                      );
                                final pageAnnots = _annotationsByPage[i] ?? const [];
                                final pageImages = _imagesByPage[i] ?? const [];
                                final pageW = _sizes[i].width;
                                final pageH = _sizes[i].height;
                                final selectedAnnotIdx =
                                    _selectedAnnotation?.$1 == i ? _selectedAnnotation!.$2 : null;
                                final imageRectsPt = [
                                  for (final im in pageImages)
                                    if (im.coverage < 0.85)
                                      Rect.fromLTWH(im.rect.x, im.rect.y, im.rect.width, im.rect.height),
                                ];
                                final annotRectsPt = [
                                  for (final a in pageAnnots)
                                    Rect.fromLTWH(a.rect.x, a.rect.y, a.rect.width, a.rect.height),
                                ];
                                void updateGuides(List<SmartGuideLine> guides) {
                                  if (!mounted) return;
                                  final next = guides.isEmpty ? null : (i, guides);
                                  if (_activeSmartGuides?.$1 != next?.$1 ||
                                      (_activeSmartGuides?.$2.length ?? 0) != (next?.$2.length ?? 0) ||
                                      guides.isNotEmpty) {
                                    setState(() => _activeSmartGuides = next);
                                  }
                                }
                                final annotLayer = Positioned.fill(
                                  key: ValueKey('annot_$i'),
                                  child: AnnotationEditLayer(
                                    annotations: pageAnnots,
                                    pageWidthPt: pageW,
                                    pageHeightPt: pageH,
                                    pxPerPt: pxPerPt,
                                    studio: _studio,
                                    selectedIndex: selectedAnnotIdx,
                                    siblingRectsPt: imageRectsPt,
                                    onSmartGuidesChanged: updateGuides,
                                    onSelectIndex: (idx) {
                                      setState(() {
                                        _selectedAnnotation = idx == null ? null : (i, idx);
                                      });
                                      if (idx == null) {
                                        WidgetsBinding.instance.addPostFrameCallback((_) {
                                          if (mounted && !_isEditingTextField()) _focus.requestFocus();
                                        });
                                      }
                                    },
                                    onMove: _moveAnnotation,
                                    onDelete: _deleteAnnotation,
                                    onDuplicate: _duplicateAnnotation,
                                    onEditTable: _editTableAnnotation,
                                  ),
                                );
                                final annotHandles = Positioned.fill(
                                  key: ValueKey('annot_handles_$i'),
                                  child: AnnotationCornerHandlesLayer(
                                    annotations: pageAnnots,
                                    pxPerPt: pxPerPt,
                                    selectedIndex: selectedAnnotIdx,
                                    onSelect: (idx) => setState(() => _selectedAnnotation = (i, idx)),
                                  ),
                                );
                                final imgLayer = Positioned.fill(
                                  key: ValueKey('img_$i'),
                                  child: ImageEditLayer(
                                    images: pageImages,
                                    pageWidthPt: pageW,
                                    pageHeightPt: pageH,
                                    pxPerPt: pxPerPt,
                                    studio: _studio,
                                    siblingRectsPt: annotRectsPt,
                                    onSmartGuidesChanged: updateGuides,
                                    onTransform: _transformImage,
                                    onReplace: _replaceImageFile,
                                    onDuplicate: _duplicateImage,
                                    onSelectionActive: (active) {
                                      setState(() {
                                        _imageSelectedOnPage =
                                            active ? i : (_imageSelectedOnPage == i ? null : _imageSelectedOnPage);
                                      });
                                      if (!active) {
                                        WidgetsBinding.instance.addPostFrameCallback((_) {
                                          if (mounted && !_isEditingTextField()) _focus.requestFocus();
                                        });
                                      }
                                    },
                                  ),
                                );
                                final txtLayer = Positioned.fill(
                                  key: ValueKey('txt_$i'),
                                  child: TextEditLayer(
                                    document: doc,
                                    enabled: _studio.tool == StudioTool.selectEdit,
                                    page: i,
                                    pageWidthPt: pageW,
                                    pageHeightPt: pageH,
                                    pxPerPt: pxPerPt,
                                    revision: _editRevision,
                                    studio: _studio,
                                    formatCommand: _formatCommand,
                                    siblingRectsPt: [...imageRectsPt, ...annotRectsPt],
                                    onSmartGuidesChanged: updateGuides,
                                    onCommit: _commitLine,
                                    onRestyle: _restyleTextBlock,
                                    onDuplicate: _duplicateTextBlock,
                                    onMove: _moveTextBlock,
                                    onDelete: _deleteTextBlock,
                                    onSelectionChanged: _onTextBlockSelected,
                                    onActiveStyleChanged: _onActiveTextStyleChanged,
                                    onBlocksCountLoaded: (p, count) {
                                      if (_editableBlockCount[p] != count && mounted) {
                                        setState(() => _editableBlockCount[p] = count);
                                      }
                                    },
                                  ),
                                );
                                return Center(
                                  child: SizedBox(
                                    width: size.width,
                                    height: size.height,
                                    child: !_editMode
                                        ? _withLinks(pageLinks, pxPerPt, tile)
                                        : Listener(
                                            behavior: HitTestBehavior.translucent,
                                            onPointerDown: (ev) {
                                              _lastPageClickPt = (
                                                i,
                                                Offset(ev.localPosition.dx / pxPerPt, ev.localPosition.dy / pxPerPt),
                                              );
                                            },
                                            child: Stack(
                                            clipBehavior: Clip.none,
                                            children: [
                                              Positioned.fill(key: ValueKey('tile_$i'), child: tile),
                                              if (_studio.showMarginGuides)
                                                Positioned.fill(
                                                  key: ValueKey('margins_$i'),
                                                  child: PageMarginsGuideLayer(
                                                    margins: _studio.margins,
                                                    pxPerPt: pxPerPt,
                                                    hasHeaderFooter: _headerFooter != null,
                                                  ),
                                                ),
                                              if (_studio.tool == StudioTool.selectEdit) ...[
                                                // Clés explicites pour préserver l'état de sélection lors de l'élévation !
                                                if (_imageSelectedOnPage == i) ...[
                                                  annotLayer,
                                                  txtLayer,
                                                  imgLayer,
                                                ] else if (selectedAnnotIdx != null) ...[
                                                  imgLayer,
                                                  txtLayer,
                                                  annotLayer,
                                                ] else ...[
                                                  annotLayer,
                                                  imgLayer,
                                                  txtLayer,
                                                  if (_selectedTextBlock == null && pageAnnots.isNotEmpty) annotHandles,
                                                ],
                                              ] else
                                                // Garde `txtLayer` monté (désactivé) afin que `didUpdateWidget`
                                                // valide automatiquement toute édition de texte lors d'un changement d'outil.
                                                txtLayer,
                                              // Toujours monté pour que `didUpdateWidget` valide un texte en cours lors d'un changement d'outil.
                                              Positioned.fill(
                                                key: ValueKey('studio_$i'),
                                                child: StudioCanvasLayer(
                                                  page: i,
                                                  pageWidthPt: pageW,
                                                  pageHeightPt: pageH,
                                                  pxPerPt: pxPerPt,
                                                  revision: _editRevision,
                                                  formatCommand: _formatCommand,
                                                  activeTool: _studio.tool,
                                                  studio: _studio,
                                                  siblingRectsPt: [...imageRectsPt, ...annotRectsPt],
                                                  onSmartGuidesChanged: updateGuides,
                                                  onAddTextBox: _addTextBox,
                                                  onAddShape: _addShape,
                                                  onAddTable: _addTable,
                                                  onPlaceSignature: _placeSignature,
                                                  onPlaceImage: _placeImage,
                                                  onNeedTable: _openNewTableBuilder,
                                                  onNeedSignature: _openSignatureStudio,
                                                  onNeedImage: _pickImageToPlace,
                                                  onTextDraftActiveChanged: (active) {
                                                    if (mounted && _newTextDraftActive != active) {
                                                      setState(() {
                                                        _newTextDraftActive = active;
                                                        if (!active) _selectedTextCharCount = 0;
                                                      });
                                                    }
                                                  },
                                                  onActiveStyleChanged: _onActiveTextStyleChanged,
                                                  onCancelFocus: () {
                                                    WidgetsBinding.instance.addPostFrameCallback((_) {
                                                      if (mounted && !_isEditingTextField()) _focus.requestFocus();
                                                    });
                                                  },
                                                ),
                                              ),
                                              if (_activeSmartGuides?.$1 == i)
                                                Positioned.fill(
                                                  key: ValueKey('guides_$i'),
                                                  child: SmartGuidesOverlay(
                                                    guides: _activeSmartGuides!.$2,
                                                    pxPerPt: pxPerPt,
                                                  ),
                                                ),
                                            ],
                                          ),
                                          ),
                                  ),
                                );
                              },
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              );
              return Stack(
                children: [
                  Positioned.fill(child: viewer),
                  if (_searchOpen)
                    Positioned(
                      top: 12,
                      right: 22,
                      child: FindPanel(
                        search: _search,
                        queryController: _queryField,
                        replaceController: _replaceField,
                        queryFocus: _queryFocus,
                        replaceFocus: _replaceFocus,
                        replaceOpen: _replaceOpen,
                        resultsOpen: _resultsOpen,
                        replacing: _replacing,
                        maxWidth: math.max(280.0, math.min(FindPanel.width, constraints.maxWidth - 36)),
                        onToggleReplace: () => setState(() => _replaceOpen = !_replaceOpen),
                        onToggleResults: () => setState(() => _resultsOpen = !_resultsOpen),
                        onClose: _closeSearch,
                        onReplace: _replaceCurrent,
                        onReplaceAll: _replaceAll,
                      ),
                    ),
                ],
              );
                  },
                ),
              ),
            ],
          ),
        ),
        // Vue des pages (Miniatures / Signets) à DROITE de la page — largeur fixe
        // identique entre les onglets Pages et Signets (aucun rétrécissement ni mot coupé).
        if (_showThumbnails) ...[
          const VerticalDivider(width: 1),
          SizedBox(
            width: 250,
            child: Column(
              children: [
                if (_outline.isNotEmpty) _sidebarTabs(context),
                Expanded(
                  child: _showOutline && _outline.isNotEmpty
                      ? OutlinePanel(
                          items: _outline,
                          currentPage: _currentPage,
                          onTap: (o) => _followTarget(uri: o.uri, destPage: o.destPage, destTop: o.destTop),
                        )
                      : _Thumbnails(cache: _cache!, sizes: _sizes, current: _currentPage, onTap: _goToPage),
                ),
              ],
            ),
          ),
        ],
        if (showResults) SearchResultsPanel(search: _search, onClose: () => setState(() => _resultsOpen = false)),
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
    final cache = widget.cache;
    final scale = PageImageCache.quantize(widget.scale);
    final hit = cache.peek(index, scale);
    if (hit != null) {
      _png = hit;
      _error = null;
      return;
    }
    cache
        .page(index, scale)
        .then(
          (png) {
            if (mounted &&
                widget.index == index &&
                widget.cache == cache &&
                PageImageCache.quantize(widget.scale) == scale) {
              setState(() {
                _png = png;
                _error = null;
              });
            }
          },
          onError: (Object e) {
            if (mounted && widget.index == index && widget.cache == cache) {
              setState(() => _error = e);
            }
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
          ? Center(
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Text('Erreur de rendu : ${errorText(_error!)}', textAlign: TextAlign.center),
              ),
            )
          : _png == null
          ? const Center(child: SizedBox.square(dimension: 28, child: CircularProgressIndicator(strokeWidth: 2)))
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

  static const double _thumbWidth = 172;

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
                  Text('${i + 1}', style: TextStyle(fontWeight: selected ? FontWeight.bold : FontWeight.normal)),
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
  const _ToolbarAction({required this.tool, required this.label, required this.onTap, this.compact = false});

  final ToolInfo tool;
  final String label;
  final VoidCallback onTap;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    if (compact) {
      return IconButton(tooltip: tool.title, onPressed: onTap, icon: ToolIcon(tool, size: 20));
    }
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

/// Étiquette d'état sobre de bureau dans la barre du lecteur (« Protégé », « Signé »).
class _StatusPill extends StatelessWidget {
  const _StatusPill({
    required this.icon,
    required this.label,
    required this.color,
    required this.tooltip,
  });

  final IconData icon;
  final String label;
  final Color color;
  final String tooltip;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Tooltip(
      message: tooltip,
      child: Container(
        height: 26,
        padding: const EdgeInsets.symmetric(horizontal: 8),
        decoration: BoxDecoration(
          color: palette.surfaceHigh,
          borderRadius: BorderRadius.circular(5),
          border: Border.all(color: palette.border),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 13, color: color),
            const SizedBox(width: 5),
            Text(
              label,
              style: TextStyle(color: Theme.of(context).colorScheme.onSurface, fontSize: 12, fontWeight: FontWeight.w500),
            ),
          ],
        ),
      ),
    );
  }
}

/// Bandeau contextuel intégré (plat et sobre) du mode « Modifier ».
class _EditHint extends StatelessWidget {
  const _EditHint({required this.tool, required this.onClose});

  final StudioTool tool;
  final VoidCallback onClose;

  String get _hint => switch (tool) {
        StudioTool.selectEdit =>
          'Sélection : cliquez pour éditer · Double-clic sur un tableau = modifier en place · Maintenez Alt pour déplacer sans aimantation · Échap = annuler',
        StudioTool.addText =>
          'Texte riche : cliquez ou tracez un cadre · Poignées = largeur · Ctrl+Entrée valide · Échap annule',
        StudioTool.highlight => 'Surligneur : glissez sur la zone à surligner',
        StudioTool.underline => 'Souligner : glissez sous le texte à souligner',
        StudioTool.strikethrough => 'Barrer : glissez sur le texte à barrer',
        StudioTool.draw => 'Colorier / Pinceau : dessinez librement sur la page',
        StudioTool.rectangle => 'Rectangle : glissez pour tracer (activez « Colorier l\'intérieur » pour remplir)',
        StudioTool.ellipse => 'Cercle / Ellipse : glissez pour tracer',
        StudioTool.line => 'Ligne : glissez d\'un point à l\'autre',
        StudioTool.arrow => 'Flèche : glissez vers la cible',
        StudioTool.table => 'Tableau : cliquez ou glissez sur la page pour placer le tableau',
        StudioTool.signature => 'Signature : cliquez ou glissez sur la page pour poser votre signature',
        StudioTool.addImage => 'Image : cliquez ou glissez sur la page pour insérer l\'image',
      };

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(LucideIcons.info, size: 14, color: palette.muted),
          const SizedBox(width: 7),
          Flexible(
            child: Text(
              _hint,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 12, color: palette.muted),
            ),
          ),
          const SizedBox(width: 6),
          IconButton(
            tooltip: 'Quitter le mode Modifier (Échap)',
            visualDensity: VisualDensity.compact,
            iconSize: 15,
            onPressed: onClose,
            icon: const Icon(LucideIcons.x),
          ),
        ],
      ),
    );
  }
}
