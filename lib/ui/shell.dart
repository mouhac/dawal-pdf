import 'dart:ui' show AppExitResponse;

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import 'compress_page.dart';
import 'export_page.dart';
import 'home_page.dart';
import 'merge_page.dart';
import 'organize_page.dart';
import 'preferences_dialog.dart';
import 'split_page.dart';
import 'viewer_page.dart';
import 'widgets/common.dart';

/// Fenêtre principale : barre du haut avec onglets, puis l'accueil ou l'onglet actif.
class Shell extends StatefulWidget {
  const Shell({super.key});

  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> {
  bool _dragging = false;
  late final AppLifecycleListener _lifecycle;

  @override
  void initState() {
    super.initState();
    _lifecycle = AppLifecycleListener(onExitRequested: _onExitRequested);
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    super.dispose();
  }

  Future<AppExitResponse> _onExitRequested() async {
    if (!mounted) return AppExitResponse.exit;
    final ok = await AppScope.read(context).confirmExitApp();
    return ok ? AppExitResponse.exit : AppExitResponse.cancel;
  }

  Future<void> _openDialog() async {
    final path = await pickPdf();
    if (path != null && mounted) AppScope.read(context).openDocument(path);
  }

  void _nextTab(AppState app) {
    if (app.tabs.isEmpty) return;
    final i = app.activeTab == null ? -1 : app.tabs.indexOf(app.activeTab!);
    if (i + 1 >= app.tabs.length) {
      app.showHome();
    } else {
      app.activate(app.tabs[i + 1]);
    }
  }

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final active = app.activeTab;
    final index = active == null ? 0 : app.tabs.indexOf(active) + 1;

    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.keyO, control: true): _openDialog,
        const SingleActivator(LogicalKeyboardKey.keyN, control: true): app.createNewDocument,
        const SingleActivator(LogicalKeyboardKey.keyW, control: true): () => app.requestCloseActiveTab(),
        const SingleActivator(LogicalKeyboardKey.tab, control: true): () => _nextTab(app),
        const SingleActivator(LogicalKeyboardKey.comma, control: true): () => showPreferences(context),
      },
      child: Focus(
        autofocus: true,
        child: Scaffold(
          body: DropTarget(
            onDragEntered: (_) => setState(() => _dragging = true),
            onDragExited: (_) => setState(() => _dragging = false),
            onDragDone: (details) {
              setState(() => _dragging = false);
              final pdfs = details.files.map((f) => f.path).where((p) => p.toLowerCase().endsWith('.pdf'));
              for (final p in pdfs) {
                app.openDocument(p);
              }
              if (pdfs.isEmpty) showError(context, 'Seuls les fichiers PDF peuvent être ouverts.');
            },
            child: Stack(
              children: [
                Column(
                  children: [
                    _TopBar(onOpen: _openDialog),
                    Expanded(
                      child: IndexedStack(
                        index: index,
                        children: [
                          const HomePage(),
                          for (final tab in app.tabs)
                            KeyedSubtree(
                              key: ValueKey(tab.id),
                              child: _tabBody(tab, isActive: tab.id == app.activeTabId),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
                if (_dragging) const _DropOverlay(),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _tabBody(AppTab tab, {required bool isActive}) => switch (tab) {
    DocumentTab() => ViewerPage(
      tab: tab,
      isActive: isActive,
    ),
    ToolTab(kind: ToolKind.merge) => const MergePage(),
    ToolTab(kind: ToolKind.split, :final initialFile) => SplitPage(initialFile: initialFile),
    ToolTab(kind: ToolKind.organize, :final initialFile) => OrganizePage(initialFile: initialFile),
    ToolTab(kind: ToolKind.compress, :final initialFile) => CompressPage(initialFile: initialFile),
    ToolTab(kind: ToolKind.export, :final initialFile) => ExportPage(initialFile: initialFile),
    ToolTab() => const Center(child: Text('Outil bientôt disponible')),
  };
}

class _TopBar extends StatelessWidget {
  const _TopBar({required this.onOpen});
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final palette = DawalPalette.of(context);
    return Material(
      color: palette.topBar,
      child: SizedBox(
        height: 46,
        child: Row(
          children: [
            const SizedBox(width: 6),
            _MainMenu(onOpen: onOpen),
            // Toujours revenir à l'accueil principal (Récents), même depuis « Tous les outils »
            // ou « Favoris » : sinon le clic semble ne rien faire.
            _HomeTabButton(
              selected: app.activeTab == null && app.homeSection == HomeSection.recents,
              onTap: () => app.showHome(HomeSection.recents),
            ),
            const SizedBox(width: 4),
            Expanded(
              child: ListView(
                scrollDirection: Axis.horizontal,
                children: [for (final t in app.tabs) _TabChip(tab: t, selected: t.id == app.activeTabId)],
              ),
            ),
            IconButton(
              tooltip: 'Créer un nouveau PDF (Ctrl+N)',
              onPressed: app.createNewDocument,
              icon: const Icon(LucideIcons.filePlus),
            ),
            IconButton(
              tooltip: 'Ouvrir un fichier (Ctrl+O)',
              onPressed: onOpen,
              icon: const Icon(LucideIcons.folderOpen),
            ),
            IconButton(
              tooltip: app.themeMode == ThemeMode.light ? 'Thème sombre' : 'Thème clair',
              onPressed: () =>
                  app.themeMode = app.themeMode == ThemeMode.light ? ThemeMode.dark : ThemeMode.light,
              icon: Icon(app.themeMode == ThemeMode.light ? LucideIcons.moon : LucideIcons.sun),
            ),
            IconButton(
              tooltip: 'Préférences (Ctrl+,)',
              onPressed: () => showPreferences(context),
              icon: const Icon(LucideIcons.settings),
            ),
            const SizedBox(width: 6),
          ],
        ),
      ),
    );
  }
}

class _MainMenu extends StatelessWidget {
  const _MainMenu({required this.onOpen});
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    return MenuAnchor(
      builder: (context, controller, _) => TextButton.icon(
        onPressed: () => controller.isOpen ? controller.close() : controller.open(),
        icon: const Icon(LucideIcons.menu, size: 20),
        label: const Text('Menu'),
        style: TextButton.styleFrom(foregroundColor: Theme.of(context).colorScheme.onSurface),
      ),
      menuChildren: [
        MenuItemButton(
          leadingIcon: const Icon(LucideIcons.filePlus),
          shortcut: const SingleActivator(LogicalKeyboardKey.keyN, control: true),
          onPressed: app.createNewDocument,
          child: const Text('Nouveau PDF…'),
        ),
        MenuItemButton(
          leadingIcon: const Icon(LucideIcons.folderOpen),
          shortcut: const SingleActivator(LogicalKeyboardKey.keyO, control: true),
          onPressed: onOpen,
          child: const Text('Ouvrir…'),
        ),
        SubmenuButton(
          leadingIcon: const Icon(LucideIcons.wrench),
          menuChildren: [
            for (final t in tools.where((t) => t.available))
              MenuItemButton(
                leadingIcon: Icon(t.icon, size: 20, color: t.color),
                onPressed: () => app.openTool(t.kind),
                child: Text(t.title),
              ),
            MenuItemButton(
              leadingIcon: const Icon(LucideIcons.layoutGrid),
              onPressed: () => app.showHome(HomeSection.allTools),
              child: const Text('Tous les outils'),
            ),
          ],
          child: const Text('Outils'),
        ),
        MenuItemButton(
          leadingIcon: const Icon(LucideIcons.x),
          shortcut: const SingleActivator(LogicalKeyboardKey.keyW, control: true),
          onPressed: app.activeTab == null ? null : () => app.requestCloseActiveTab(),
          child: const Text('Fermer l\'onglet'),
        ),
        const Divider(),
        MenuItemButton(
          leadingIcon: const Icon(LucideIcons.settings),
          shortcut: const SingleActivator(LogicalKeyboardKey.comma, control: true),
          onPressed: () => showPreferences(context),
          child: const Text('Préférences'),
        ),
        MenuItemButton(
          leadingIcon: const Icon(LucideIcons.info),
          onPressed: () => showAbout(context),
          child: const Text('À propos de Dawal PDF'),
        ),
      ],
    );
  }
}

class _HomeTabButton extends StatelessWidget {
  const _HomeTabButton({required this.selected, required this.onTap});
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final color = selected ? DawalColors.brand : palette.muted;
    // Bouton libellé (pas d'infobulle qui masquerait la barre d'outils) ; l'onglet actif est
    // souligné de la couleur de la marque, comme les onglets de documents.
    return Semantics(
      button: true,
      selected: selected,
      label: 'Accueil',
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(6),
        child: Container(
          height: 34,
          padding: const EdgeInsets.symmetric(horizontal: 12),
          decoration: BoxDecoration(
            color: selected ? palette.surfaceHigh : null,
            borderRadius: BorderRadius.circular(6),
            border: Border(
              bottom: BorderSide(color: selected ? DawalColors.brand : Colors.transparent, width: 2),
            ),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(LucideIcons.house, size: 18, color: color),
              const SizedBox(width: 6),
              Text(
                'Accueil',
                style: TextStyle(
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                  color: selected ? null : palette.muted,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TabChip extends StatelessWidget {
  const _TabChip({required this.tab, required this.selected});
  final AppTab tab;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.read(context);
    final palette = DawalPalette.of(context);
    final icon = switch (tab) {
      DocumentTab() => const Icon(LucideIcons.fileText, size: 18, color: DawalColors.brand),
      ToolTab(:final kind) => Icon(toolInfo(kind).icon, size: 18, color: toolInfo(kind).color),
    };
    final isModified = tab is DocumentTab && (tab as DocumentTab).modified;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 6),
      child: Material(
        color: selected ? palette.surfaceHigh : Colors.transparent,
        borderRadius: BorderRadius.circular(6),
        child: InkWell(
          borderRadius: BorderRadius.circular(6),
          onTap: () => app.activate(tab),
          // Clic molette = fermer (avec confirmation si modifié).
          onTertiaryTapUp: (_) => app.requestCloseTab(tab),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 240),
            child: Padding(
              padding: const EdgeInsets.only(left: 10, right: 2),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  icon,
                  const SizedBox(width: 8),
                  if (isModified)
                    Container(
                      width: 7,
                      height: 7,
                      margin: const EdgeInsets.only(right: 6),
                      decoration: const BoxDecoration(color: Color(0xFFE08A12), shape: BoxShape.circle),
                    ),
                  Flexible(
                    child: Text(
                      tab.title,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontWeight: selected ? FontWeight.w600 : FontWeight.normal),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Fermer (Ctrl+W)',
                    visualDensity: VisualDensity.compact,
                    iconSize: 14,
                    onPressed: () => app.requestCloseTab(tab),
                    icon: const Icon(LucideIcons.x),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _DropOverlay extends StatelessWidget {
  const _DropOverlay();

  @override
  Widget build(BuildContext context) {
    return Positioned.fill(
      child: IgnorePointer(
        child: Container(
          color: Colors.black.withValues(alpha: 0.55),
          alignment: Alignment.center,
          child: Container(
            padding: const EdgeInsets.all(40),
            decoration: BoxDecoration(
              border: Border.all(color: DawalColors.brand, width: 3),
              borderRadius: BorderRadius.circular(20),
            ),
            child: const Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(LucideIcons.fileDown, size: 72, color: DawalColors.brand),
                SizedBox(height: 12),
                Text(
                  'Déposez vos PDF ici pour les ouvrir',
                  style: TextStyle(fontSize: 20, color: Colors.white),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
