import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../src/rust/api/app.dart';
import 'tools.dart';

/// Un onglet de la barre du haut : un document ouvert ou un outil.
sealed class AppTab {
  AppTab() : id = _nextId++;
  static int _nextId = 0;
  final int id;
  String get title;
}

class DocumentTab extends AppTab {
  DocumentTab(this.path, {this.untitledName, this.startInEditMode = false});

  /// `null` pour un nouveau document créé en mémoire (pas encore enregistré sur disque).
  /// Modifiable : « Enregistrer » / « Enregistrer sous… » fait suivre l'onglet au nouveau fichier.
  String? path;

  /// Nom provisoire affiché dans l'onglet avant le premier enregistrement.
  final String? untitledName;

  /// Ouvre immédiatement le panneau « Modifier » façon Acrobat Pro.
  final bool startInEditMode;

  /// Vrai quand l'onglet contient des modifications non enregistrées.
  bool modified = false;

  /// Nombre de pages connu une fois le document chargé (utile pour rafraîchir les récents).
  int pageCount = 0;

  /// Callback enregistré par `ViewerPage` : demande confirmation avant fermeture (`true` = fermer).
  Future<bool> Function()? confirmClose;

  /// Callback enregistré par `ViewerPage` : exécute un outil reçu alors que l'onglet est déjà ouvert.
  void Function(ToolKind kind)? onDispatchTool;

  @override
  String get title {
    final p = path;
    if (p == null) return untitledName ?? 'Nouveau document.pdf';
    return p.split(RegExp(r'[\\/]')).last;
  }
}

class ToolTab extends AppTab {
  ToolTab(this.kind, {this.initialFile});
  final ToolKind kind;
  final String? initialFile;

  @override
  String get title => toolInfo(kind).title;
}

/// Section affichée dans la page d'accueil (colonne de gauche).
enum HomeSection { recents, favorites, allTools }

/// État global de l'application (onglets, thème, fichiers récents).
class AppState extends ChangeNotifier {
  AppState(this._prefs) {
    _themeMode = ThemeMode.values.firstWhere(
      (m) => m.name == _prefs.getString('themeMode'),
      orElse: () => ThemeMode.dark,
    );
    refreshRecents();
  }

  final SharedPreferences _prefs;

  final tabs = <AppTab>[];

  /// `null` = page d'accueil.
  int? activeTabId;

  HomeSection homeSection = HomeSection.recents;

  List<RecentFileDto> recents = const [];
  bool recentsLoaded = false;
  Future<void> _recentsQueue = Future.value();
  int _recentsSeq = 0;

  Future<void> _enqueueRecents(Future<void> Function() task) {
    final next = _recentsQueue.catchError((Object _) {}).then((_) => task());
    _recentsQueue = next;
    return next;
  }

  late ThemeMode _themeMode;
  ThemeMode get themeMode => _themeMode;
  set themeMode(ThemeMode m) {
    _themeMode = m;
    _prefs.setString('themeMode', m.name);
    notifyListeners();
  }

  AppTab? get activeTab => tabs.where((t) => t.id == activeTabId).firstOrNull;

  void showHome([HomeSection? section]) {
    activeTabId = null;
    if (section != null) homeSection = section;
    notifyListeners();
    refreshRecents();
  }

  void activate(AppTab tab) {
    activeTabId = tab.id;
    notifyListeners();
  }

  /// Ouvre un PDF dans un onglet (ou réactive l'onglet s'il est déjà ouvert).
  void openDocument(String path) {
    final existing = tabs.whereType<DocumentTab>().where((t) => t.path != null && _samePath(t.path!, path)).firstOrNull;
    if (existing != null) {
      activate(existing);
      if (existing.pageCount > 0) {
        documentOpened(existing.path!, existing.pageCount);
      }
      return;
    }
    final tab = DocumentTab(path);
    tabs.add(tab);
    activate(tab);
  }

  int _untitledCounter = 1;

  /// Crée un nouveau PDF vierge directement dans l'éditeur visuel complet (outils Acrobat ouverts).
  void createNewDocument() {
    final n = _untitledCounter++;
    final label = n == 1 ? 'Nouveau document.pdf' : 'Nouveau document $n.pdf';
    final tab = DocumentTab(null, untitledName: label, startInEditMode: true);
    tabs.add(tab);
    activate(tab);
  }

  /// Outil à lancer dès l'ouverture d'un document (« Protéger », « OCR », « Modifier », « Signer »).
  final Map<String, ToolKind> _pendingTools = {};

  ToolKind? takePendingTool(String path) => _pendingTools.remove(path.toLowerCase());

  void openTool(ToolKind kind, {String? initialFile}) {
    // « Créer un PDF » ouvre directement l'éditeur visuel complet avec tous les outils Acrobat.
    if (kind == ToolKind.create) {
      createNewDocument();
      return;
    }
    // Outils qui travaillent sur un document ouvert : on choisit le fichier, on l'ouvre,
    // puis le lecteur lance l'outil.
    if (kind == ToolKind.protect || kind == ToolKind.ocr || kind == ToolKind.edit || kind == ToolKind.fillSign) {
      _openToolOnFile(kind, initialFile);
      return;
    }
    final existing = tabs.whereType<ToolTab>().where((t) => t.kind == kind).firstOrNull;
    if (existing != null && initialFile == null) return activate(existing);
    final tab = ToolTab(kind, initialFile: initialFile);
    tabs.add(tab);
    activate(tab);
  }

  Future<void> _openToolOnFile(ToolKind kind, String? file) async {
    final path = file ?? (await openFile(acceptedTypeGroups: const [XTypeGroup(label: 'Documents PDF', extensions: ['pdf'])]))?.path;
    if (path == null) return;
    final open = tabs.whereType<DocumentTab>().where((t) => t.path != null && _samePath(t.path!, path)).firstOrNull;
    if (open != null) {
      // Déjà ouvert : on active l'onglet existant et on lance l'outil sans détruire les modifications !
      activate(open);
      open.onDispatchTool?.call(kind);
      return;
    }
    _pendingTools[path.toLowerCase()] = kind;
    openDocument(path);
  }

  /// Met à jour le statut « modifié » d'un onglet (pour la pastille dans la barre et l'alerte de fermeture).
  void setTabModified(int? tabId, bool modified) {
    if (tabId == null) return;
    final tab = tabs.whereType<DocumentTab>().where((t) => t.id == tabId).firstOrNull;
    if (tab != null && tab.modified != modified) {
      tab.modified = modified;
      notifyListeners();
    }
  }

  /// Ferme un onglet en demandant d'abord confirmation s'il contient des modifications non enregistrées.
  Future<bool> requestCloseTab(AppTab tab) async {
    if (tab is DocumentTab && tab.modified && tab.confirmClose != null) {
      activate(tab);
      final ok = await tab.confirmClose!();
      if (!ok) return false;
    }
    closeTab(tab);
    return true;
  }

  Future<bool> requestCloseActiveTab() async {
    final t = activeTab;
    if (t == null) return true;
    return requestCloseTab(t);
  }

  /// Vérifie tous les onglets modifiés avant la fermeture complète de la fenêtre,
  /// puis attend la fin de toute écriture en cours dans `recents.json`.
  Future<bool> confirmExitApp() async {
    final dirty = tabs.whereType<DocumentTab>().where((t) => t.modified && t.confirmClose != null).toList();
    for (final tab in dirty) {
      activate(tab);
      final ok = await tab.confirmClose!();
      if (!ok) return false;
    }
    try {
      await _recentsQueue.timeout(const Duration(seconds: 2));
    } catch (_) {}
    return true;
  }

  void closeTab(AppTab tab) {
    final i = tabs.indexOf(tab);
    if (i < 0) return;
    tabs.removeAt(i);
    if (activeTabId == tab.id) {
      activeTabId = tabs.isEmpty ? null : tabs[(i - 1).clamp(0, tabs.length - 1)].id;
    }
    notifyListeners();
  }

  void closeActiveTab() {
    final t = activeTab;
    if (t != null) closeTab(t);
  }

  Future<void> _reloadRecentsNow() async {
    final seq = ++_recentsSeq;
    final list = await recentFiles();
    if (seq == _recentsSeq) {
      recents = list;
      recentsLoaded = true;
      notifyListeners();
    }
  }

  Future<void> refreshRecents() => _enqueueRecents(_reloadRecentsNow);

  /// Appelé par le lecteur quand un document s'est ouvert ou a été enregistré.
  Future<void> documentOpened(String path, int pageCount) {
    for (final t in tabs.whereType<DocumentTab>()) {
      if (t.path != null && _samePath(t.path!, path)) {
        t.pageCount = pageCount;
      }
    }
    return _enqueueRecents(() async {
      try {
        await recentTouch(path: path, pageCount: pageCount);
      } catch (_) {
        // L'historique est un confort : on n'empêche jamais l'ouverture.
      }
      await _reloadRecentsNow();
    });
  }

  /// Appelé après « Enregistrer » (nouveau document) ou « Enregistrer sous… » :
  /// l'onglet affiche désormais le nouveau fichier.
  Future<void> documentSavedAs(String? oldPath, String newPath, int pageCount, {int? tabId}) async {
    for (final t in tabs.whereType<DocumentTab>()) {
      final matchesTab = tabId != null && t.id == tabId;
      final matchesPath = oldPath != null && t.path != null && _samePath(t.path!, oldPath);
      if (matchesTab || matchesPath) {
        t.path = newPath;
        t.pageCount = pageCount;
      }
    }
    notifyListeners();
    await documentOpened(newPath, pageCount);
  }

  Future<void> toggleFavorite(RecentFileDto r) => _enqueueRecents(() async {
        await recentSetFavorite(path: r.path, favorite: !r.favorite);
        await _reloadRecentsNow();
      });

  Future<void> forget(RecentFileDto r) => _enqueueRecents(() async {
        await recentRemove(path: r.path);
        await _reloadRecentsNow();
      });

  Future<void> clearRecents() => _enqueueRecents(() async {
        await recentClear();
        await _reloadRecentsNow();
      });

  static bool _samePath(String a, String b) =>
      a.replaceAll('/', '\\').toLowerCase() == b.replaceAll('/', '\\').toLowerCase();
}

/// Donne accès à [AppState] dans tout l'arbre de widgets : `AppScope.of(context)`.
class AppScope extends InheritedNotifier<AppState> {
  const AppScope({super.key, required AppState state, required super.child}) : super(notifier: state);

  static AppState of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<AppScope>()!.notifier!;

  /// Sans s'abonner aux changements (pour les callbacks).
  static AppState read(BuildContext context) => context.getInheritedWidgetOfExactType<AppScope>()!.notifier!;
}
