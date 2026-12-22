import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/app_state.dart';
import '../app/theme.dart';
import '../app/tools.dart';
import '../src/rust/api/app.dart';
import 'preferences_dialog.dart';
import 'widgets/common.dart';

/// Page d'accueil : outils recommandés, ouverture rapide et fichiers récents.
class HomePage extends StatelessWidget {
  const HomePage({super.key});

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final palette = DawalPalette.of(context);
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SizedBox(width: 250, child: _Sidebar(app: app)),
        VerticalDivider(width: 1, color: palette.border),
        Expanded(
          child: switch (app.homeSection) {
            HomeSection.recents => const _RecentsView(),
            HomeSection.favorites => const _RecentsView(favoritesOnly: true),
            HomeSection.allTools => const _AllToolsView(),
          },
        ),
      ],
    );
  }
}

// ---------------------------------------------------------------------------
// Colonne de gauche
// ---------------------------------------------------------------------------

class _Sidebar extends StatelessWidget {
  const _Sidebar({required this.app});
  final AppState app;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    Widget header(String t) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 22, 16, 8),
      child: Text(t, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 14.5)),
    );
    return Container(
      color: palette.background,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 16),
      child: ListView(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 0, 8, 12),
            child: Row(
              children: [
                const DawalLogo(size: 30),
                const SizedBox(width: 10),
                Text(
                  'Dawal PDF',
                  style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                ),
              ],
            ),
          ),
          _SideItem(
            icon: LucideIcons.history,
            label: 'Récents',
            selected: app.homeSection == HomeSection.recents,
            onTap: () => app.showHome(HomeSection.recents),
          ),
          _SideItem(
            icon: LucideIcons.star,
            label: 'Favoris',
            selected: app.homeSection == HomeSection.favorites,
            onTap: () => app.showHome(HomeSection.favorites),
          ),
          _SideItem(
            icon: LucideIcons.layoutGrid,
            label: 'Tous les outils',
            selected: app.homeSection == HomeSection.allTools,
            onTap: () => app.showHome(HomeSection.allTools),
          ),
          header('Fichiers'),
          _SideItem(
            icon: LucideIcons.folderOpen,
            label: 'Ouvrir un fichier…',
            onTap: () async {
              final p = await pickPdf();
              if (p != null) app.openDocument(p);
            },
          ),
          header('Outils rapides'),
          for (final t in tools.where((t) => t.available))
            _SideItem(
              iconWidget: Icon(t.icon, size: 20, color: t.color),
              label: t.title,
              onTap: () => app.openTool(t.kind),
            ),
          header('Dawal PDF'),
          _SideItem(icon: LucideIcons.settings, label: 'Préférences', onTap: () => showPreferences(context)),
        ],
      ),
    );
  }
}

class _SideItem extends StatelessWidget {
  const _SideItem({
    this.icon,
    this.iconWidget,
    required this.label,
    this.selected = false,
    required this.onTap,
  });
  final IconData? icon;
  final Widget? iconWidget;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 1),
      child: Material(
        color: selected ? palette.surfaceHigh : Colors.transparent,
        borderRadius: BorderRadius.circular(8),
        child: InkWell(
          borderRadius: BorderRadius.circular(8),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            child: Row(
              children: [
                iconWidget ?? Icon(icon!, size: 20),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(label, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14.5)),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// Vue principale : outils recommandés + récents
// ---------------------------------------------------------------------------

class _RecentsView extends StatelessWidget {
  const _RecentsView({this.favoritesOnly = false});
  final bool favoritesOnly;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final items = favoritesOnly ? app.recents.where((r) => r.favorite).toList() : app.recents;
    return LayoutBuilder(
      builder: (context, c) {
        final wide = c.maxWidth > 1150;
        return ListView(
          padding: const EdgeInsets.fromLTRB(32, 28, 32, 32),
          children: [
            Text(
              favoritesOnly ? 'Favoris' : 'Bienvenue dans Dawal PDF',
              style: Theme.of(context).textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 20),
            if (!favoritesOnly) ...[
              if (wide)
                Builder(
                  builder: (context) {
                    // Largeur intérieure de la carte Outils = zone - marges - colonne de droite.
                    final cardInner = c.maxWidth - 64 - 20 - _sideColumnWidth - 48;
                    final layout = _ToolsLayout.forWidth(cardInner);
                    return SizedBox(
                      height: layout.cardHeight,
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Expanded(child: _RecommendedCard(layout: layout)),
                          const SizedBox(width: 20),
                          SizedBox(
                            width: _sideColumnWidth,
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                Expanded(child: _DefaultAppCard(app: app)),
                                const SizedBox(height: 20),
                                const Expanded(child: _TipsCard()),
                              ],
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                )
              else ...[
                SizedBox(
                  height: _ToolsLayout.forWidth(c.maxWidth - 64 - 48).cardHeight,
                  child: _RecommendedCard(layout: _ToolsLayout.forWidth(c.maxWidth - 64 - 48)),
                ),
                const SizedBox(height: 20),
                SizedBox(
                  height: 230,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(child: _DefaultAppCard(app: app)),
                      const SizedBox(width: 20),
                      const Expanded(child: _TipsCard()),
                    ],
                  ),
                ),
              ],
              const SizedBox(height: 32),
            ],
            _RecentsTable(
              title: favoritesOnly ? 'Documents favoris' : 'Récents',
              items: items,
              loaded: app.recentsLoaded,
              emptyText: favoritesOnly
                  ? 'Cliquez sur l\'étoile d\'un fichier récent pour l\'ajouter à vos favoris.'
                  : 'Les documents que vous ouvrez apparaîtront ici.',
              onClear: favoritesOnly || items.isEmpty ? null : app.clearRecents,
            ),
          ],
        );
      },
    );
  }
}

const double _sideColumnWidth = 340;

/// Géométrie de la carte « Outils recommandés », calculée une fois pour que toutes les cartes
/// de la rangée aient exactement la même hauteur.
class _ToolsLayout {
  const _ToolsLayout({required this.innerWidth, required this.cols, required this.showOpenCard});

  static const double tileHeight = 150;
  static const double gap = 8;
  static const double openCardWidth = 220;

  final double innerWidth;
  final int cols;
  final bool showOpenCard;

  factory _ToolsLayout.forWidth(double innerWidth) {
    final safe = math.max(120.0, innerWidth);
    final showOpen = safe > 760;
    final grid = math.max(120.0, safe - (showOpen ? openCardWidth + 16 : 0));
    return _ToolsLayout(innerWidth: safe, cols: grid > 780 ? 3 : 2, showOpenCard: showOpen);
  }

  double get gridWidth => math.max(120.0, innerWidth - (showOpenCard ? openCardWidth + 16 : 0));
  double get tileWidth => (gridWidth - (cols - 1) * gap) / cols;
  int get rows => (recommendedTools.length / cols).ceil();
  double get gridHeight => rows * tileHeight + (rows - 1) * gap;

  /// Marges (22 + 22) + titre (24) + espace (16) + grille.
  double get cardHeight => 22 + 24 + 16 + gridHeight + 22;
}

class _RecommendedCard extends StatelessWidget {
  const _RecommendedCard({required this.layout});
  final _ToolsLayout layout;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    return Card(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 22, 24, 22),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              height: 24,
              child: Row(
                children: [
                  const Expanded(
                    child: Text(
                      'Outils recommandés pour vous',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                    ),
                  ),
                  LinkText('Voir tous les outils', onTap: () => app.showHome(HomeSection.allTools)),
                ],
              ),
            ),
            const SizedBox(height: 16),
            SizedBox(
              height: layout.gridHeight,
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  SizedBox(
                    width: layout.gridWidth,
                    child: Wrap(
                      spacing: _ToolsLayout.gap,
                      runSpacing: _ToolsLayout.gap,
                      children: [
                        for (final k in recommendedTools)
                          SizedBox(
                            width: layout.tileWidth,
                            height: _ToolsLayout.tileHeight,
                            child: ToolTile(tool: toolInfo(k), onOpen: () => app.openTool(k)),
                          ),
                      ],
                    ),
                  ),
                  if (layout.showOpenCard) ...[
                    const SizedBox(width: 16),
                    const SizedBox(width: _ToolsLayout.openCardWidth, child: _OpenFileCard()),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _OpenFileCard extends StatelessWidget {
  const _OpenFileCard();

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final app = AppScope.read(context);
    return Container(
      decoration: BoxDecoration(
        color: palette.surfaceHigh.withValues(alpha: 0.5),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      padding: const EdgeInsets.all(16),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(LucideIcons.fileUp, size: 56, color: palette.muted),
          const SizedBox(height: 12),
          Text(
            'Ouvrez un PDF ou glissez-le dans la fenêtre',
            textAlign: TextAlign.center,
            style: TextStyle(color: palette.muted, fontSize: 13.5),
          ),
          const SizedBox(height: 16),
          OutlinedButton(
            onPressed: () async {
              final p = await pickPdf();
              if (p != null) app.openDocument(p);
            },
            child: const Text('Ouvrir un fichier'),
          ),
        ],
      ),
    );
  }
}

/// Carte « Lecteur par défaut » : propose de faire de Dawal PDF le lecteur des .pdf (Windows).
class _DefaultAppCard extends StatefulWidget {
  const _DefaultAppCard({required this.app});
  final AppState app;

  @override
  State<_DefaultAppCard> createState() => _DefaultAppCardState();
}

class _DefaultAppCardState extends State<_DefaultAppCard> {
  // Le choix se fait dans les Paramètres Windows : quand l'utilisateur revient dans Dawal,
  // on relit l'état pour que la carte passe à « Activé » sans redémarrer.
  late final AppLifecycleListener _lifecycle = AppLifecycleListener(onResume: _refresh);

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  void initState() {
    super.initState();
    _lifecycle;
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final state = pdfHandlerState();
    final done = state.supported && state.isDefault;
    return Card(
      clipBehavior: Clip.antiAlias,
      child: Stack(
        children: [
          Positioned(
            right: -50,
            bottom: -50,
            child: Container(
              width: 130,
              height: 130,
              decoration: const BoxDecoration(
                shape: BoxShape.circle,
                gradient: LinearGradient(colors: [Color(0xFFC86BFA), DawalColors.brand]),
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 22, 56, 22),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    const DawalLogo(size: 32),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Text(
                        done ? 'Lecteur PDF par défaut' : 'Ouvrez tous vos PDF avec Dawal',
                        style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w700),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: Text(
                    !state.supported
                        ? 'Sous Windows et Linux, Dawal peut devenir votre lecteur PDF : un double-clic sur un fichier l\'ouvre ici.'
                        : done
                        ? (Platform.isLinux
                            ? 'Dawal PDF ouvre vos fichiers PDF. Un double-clic dans vos fichiers les affiche ici.'
                            : 'Dawal PDF ouvre vos fichiers PDF. Un double-clic dans l\'Explorateur les affiche ici.')
                        : (Platform.isLinux
                            ? 'Un double-clic sur un PDF dans vos fichiers l\'ouvrira directement dans Dawal.'
                            : 'Un double-clic sur un PDF dans l\'Explorateur l\'ouvrira directement dans Dawal.'),
                    style: TextStyle(color: palette.muted, height: 1.4),
                    overflow: TextOverflow.fade,
                  ),
                ),
                if (state.supported && !done)
                  OutlinedButton(
                    onPressed: () async {
                      await setAsDefaultPdfApp(context);
                      _refresh();
                    },
                    child: const Text('Définir par défaut'),
                  )
                else if (done)
                  Wrap(
                    spacing: 12,
                    runSpacing: 6,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      const Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(LucideIcons.circleCheck, color: Color(0xFF6CC24A), size: 20),
                          SizedBox(width: 8),
                          Text('Activé', style: TextStyle(fontWeight: FontWeight.w600)),
                        ],
                      ),
                      TextButton(
                        onPressed: () async {
                          try {
                            await makeDefaultPdfApp();
                          } catch (e) {
                            if (context.mounted) showError(context, e);
                          }
                        },
                        style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
                        child: Text(Platform.isLinux ? 'Réappliquer' : 'Gérer dans Windows'),
                      ),
                    ],
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Carte « Astuces » : raccourcis clavier utiles.
class _TipsCard extends StatelessWidget {
  const _TipsCard();

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    Widget tip(String keys, String what) => Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
            decoration: BoxDecoration(
              color: palette.surfaceHigh,
              borderRadius: BorderRadius.circular(6),
              border: Border.all(color: palette.border),
            ),
            child: Text(keys, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              what,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: palette.muted),
            ),
          ),
        ],
      ),
    );
    return Card(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 22, 24, 14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Row(
              children: [
                Icon(LucideIcons.lightbulb, color: Color(0xFFF2B53A), size: 22),
                SizedBox(width: 10),
                Text('Astuces', style: TextStyle(fontSize: 16.5, fontWeight: FontWeight.w700)),
              ],
            ),
            const SizedBox(height: 14),
            Expanded(
              child: SingleChildScrollView(
                child: Column(
                  children: [
                    tip('Ctrl + O', 'Ouvrir un PDF'),
                    tip('Ctrl + N', 'Créer un nouveau PDF'),
                    tip('Glisser', 'Déposez des PDF dans la fenêtre'),
                    tip('Ctrl + molette', 'Zoomer dans le document'),
                    tip('Ctrl + W', 'Fermer l\'onglet'),
                    tip('Ctrl + Tab', 'Onglet suivant'),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// Tableau des récents
// ---------------------------------------------------------------------------

class _RecentsTable extends StatefulWidget {
  const _RecentsTable({
    required this.title,
    required this.items,
    required this.loaded,
    required this.emptyText,
    this.onClear,
  });

  final String title;
  final List<RecentFileDto> items;
  final bool loaded;
  final String emptyText;
  final VoidCallback? onClear;

  @override
  State<_RecentsTable> createState() => _RecentsTableState();
}

class _RecentsTableState extends State<_RecentsTable> {
  bool _grid = false;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final head = TextStyle(
      color: palette.muted,
      fontSize: 12,
      letterSpacing: 0.6,
      fontWeight: FontWeight.w600,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: Text(
                widget.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w700),
              ),
            ),
            const SizedBox(width: 12),
            SegmentedButton<bool>(
              showSelectedIcon: false,
              segments: const [
                ButtonSegment(value: false, icon: Icon(LucideIcons.layoutList), tooltip: 'Liste'),
                ButtonSegment(value: true, icon: Icon(LucideIcons.layoutGrid), tooltip: 'Vignettes'),
              ],
              selected: {_grid},
              onSelectionChanged: (s) => setState(() => _grid = s.first),
            ),
          ],
        ),
        const SizedBox(height: 12),
        if (!widget.loaded)
          const Padding(
            padding: EdgeInsets.all(32),
            child: Center(child: CircularProgressIndicator()),
          )
        else if (widget.items.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 40),
            child: Column(
              children: [
                Icon(LucideIcons.files, size: 56, color: palette.muted),
                const SizedBox(height: 12),
                Text(widget.emptyText, style: TextStyle(color: palette.muted)),
              ],
            ),
          )
        else if (_grid)
          Wrap(
            spacing: 16,
            runSpacing: 16,
            children: [for (final r in widget.items) _RecentGridCard(r, key: ValueKey(r.path))],
          )
        else ...[
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            child: Row(
              children: [
                const SizedBox(width: 72),
                Expanded(flex: 5, child: Text('NOM', maxLines: 1, overflow: TextOverflow.ellipsis, style: head)),
                Expanded(flex: 2, child: Text('PAGES', maxLines: 1, overflow: TextOverflow.ellipsis, style: head)),
                Expanded(flex: 3, child: Text('OUVERT', maxLines: 1, overflow: TextOverflow.ellipsis, style: head)),
                Expanded(flex: 2, child: Text('TAILLE', maxLines: 1, overflow: TextOverflow.ellipsis, style: head)),
                const SizedBox(width: 96),
              ],
            ),
          ),
          Divider(color: palette.border),
          for (final r in widget.items) _RecentRow(r, key: ValueKey(r.path)),
        ],
        if (widget.onClear != null)
          Padding(
            padding: const EdgeInsets.only(top: 16),
            child: Align(
              alignment: Alignment.centerRight,
              child: LinkText('Effacer la liste', onTap: widget.onClear),
            ),
          ),
      ],
    );
  }
}

class _RecentRow extends StatelessWidget {
  const _RecentRow(this.r, {super.key});
  final RecentFileDto r;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.read(context);
    final palette = DawalPalette.of(context);
    final muted = TextStyle(color: palette.muted);
    return Opacity(
      opacity: r.exists ? 1 : 0.5,
      child: Column(
        children: [
          InkWell(
            onTap: r.exists ? () => app.openDocument(r.path) : null,
            borderRadius: BorderRadius.circular(8),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              child: Row(
                children: [
                  SizedBox(width: 72, child: Center(child: _Thumb(r, width: 44, height: 58))),
                  Expanded(
                    flex: 5,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(r.name, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15)),
                        const SizedBox(height: 4),
                        Text(r.exists ? 'PDF' : 'Fichier introuvable', style: muted.copyWith(fontSize: 12.5)),
                      ],
                    ),
                  ),
                  Expanded(flex: 2, child: Text('${r.pageCount}', maxLines: 1, overflow: TextOverflow.ellipsis)),
                  Expanded(
                    flex: 3,
                    child: Text(formatOpened(r.lastOpened.toInt()), maxLines: 1, overflow: TextOverflow.ellipsis),
                  ),
                  Expanded(
                    flex: 2,
                    child: Text(formatSize(r.sizeBytes.toInt()), maxLines: 1, overflow: TextOverflow.ellipsis),
                  ),
                  SizedBox(
                    width: 96,
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      children: [
                        IconButton(
                          tooltip: r.favorite ? 'Retirer des favoris' : 'Ajouter aux favoris',
                          onPressed: () => app.toggleFavorite(r),
                          icon: Icon(
                            r.favorite ? Icons.star_rounded : LucideIcons.star,
                            color: r.favorite ? const Color(0xFFF2B53A) : null,
                          ),
                        ),
                        _RecentMenu(r),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          Divider(color: palette.border),
        ],
      ),
    );
  }
}

class _RecentGridCard extends StatelessWidget {
  const _RecentGridCard(this.r, {super.key});
  final RecentFileDto r;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.read(context);
    final palette = DawalPalette.of(context);
    return SizedBox(
      width: 180,
      child: Card(
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: r.exists ? () => app.openDocument(r.path) : null,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Container(
                height: 190,
                color: palette.surfaceHigh,
                padding: const EdgeInsets.all(14),
                child: Center(child: _Thumb(r, width: 130, height: 165)),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 10, 4, 10),
                child: Row(
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(r.name, maxLines: 1, overflow: TextOverflow.ellipsis),
                          Text(
                            formatOpened(r.lastOpened.toInt()),
                            style: TextStyle(color: palette.muted, fontSize: 12),
                          ),
                        ],
                      ),
                    ),
                    _RecentMenu(r),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _RecentMenu extends StatelessWidget {
  const _RecentMenu(this.r);
  final RecentFileDto r;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.read(context);
    return PopupMenuButton<String>(
      tooltip: 'Plus d\'actions',
      icon: const Icon(LucideIcons.ellipsis),
      onSelected: (v) => switch (v) {
        'open' => app.openDocument(r.path),
        'export' => app.openTool(ToolKind.export, initialFile: r.path),
        'split' => app.openTool(ToolKind.split, initialFile: r.path),
        'fav' => app.toggleFavorite(r),
        _ => app.forget(r),
      },
      itemBuilder: (_) => [
        if (r.exists) const PopupMenuItem(value: 'open', child: Text('Ouvrir')),
        if (r.exists) const PopupMenuItem(value: 'export', child: Text('Exporter…')),
        if (r.exists) const PopupMenuItem(value: 'split', child: Text('Diviser…')),
        PopupMenuItem(value: 'fav', child: Text(r.favorite ? 'Retirer des favoris' : 'Ajouter aux favoris')),
        const PopupMenuItem(value: 'forget', child: Text('Retirer de la liste')),
      ],
    );
  }
}

/// Miniature de la 1re page, calculée par Rust et mise en cache (mémoire + disque).
class _Thumb extends StatefulWidget {
  const _Thumb(this.r, {required this.width, required this.height});
  final RecentFileDto r;
  final double width;
  final double height;

  static final _memory = <String, Uint8List>{};

  @override
  State<_Thumb> createState() => _ThumbState();
}

class _ThumbState extends State<_Thumb> {
  Uint8List? _png;

  @override
  void initState() {
    super.initState();
    _load(fromInit: true);
  }

  @override
  void didUpdateWidget(covariant _Thumb old) {
    super.didUpdateWidget(old);
    if (old.r.path != widget.r.path ||
        old.r.sizeBytes != widget.r.sizeBytes ||
        old.r.lastOpened != widget.r.lastOpened) {
      _load();
    }
  }

  String _cacheKey(RecentFileDto r) => '${r.path}|${r.sizeBytes}|${r.lastOpened}';

  Future<void> _load({bool fromInit = false}) async {
    final reqPath = widget.r.path;
    final key = _cacheKey(widget.r);
    final cached = _Thumb._memory[key];
    if (fromInit) {
      _png = cached;
    } else if (_png != cached) {
      setState(() => _png = cached);
    }
    if (cached != null || !widget.r.exists) return;
    try {
      final png = await fileThumbnail(path: reqPath, maxWidth: 260);
      _Thumb._memory[key] = png;
      if (mounted && _cacheKey(widget.r) == key) {
        setState(() => _png = png);
      }
    } catch (_) {
      // Pas de miniature : on garde l'icône PDF.
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return SizedBox(
      width: widget.width,
      height: widget.height,
      child: _png != null
          ? DecoratedBox(
              decoration: BoxDecoration(border: Border.all(color: palette.border)),
              child: Image.memory(_png!, fit: BoxFit.contain, alignment: Alignment.topCenter),
            )
          : Center(
              child: Icon(LucideIcons.fileText, size: widget.width * 0.7, color: palette.muted),
            ),
    );
  }
}

// ---------------------------------------------------------------------------
// Tous les outils
// ---------------------------------------------------------------------------

class _AllToolsView extends StatelessWidget {
  const _AllToolsView();

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final palette = DawalPalette.of(context);
    return ListView(
      padding: const EdgeInsets.fromLTRB(32, 28, 32, 32),
      children: [
        Text(
          'Tous les outils',
          style: Theme.of(context).textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w700),
        ),
        const SizedBox(height: 6),
        Text(
          'Les outils marqués « Bientôt » arrivent dans les prochaines versions.',
          style: TextStyle(color: palette.muted),
        ),
        const SizedBox(height: 20),
        Wrap(
          spacing: 16,
          runSpacing: 16,
          children: [
            for (final t in tools)
              SizedBox(
                width: 300,
                child: Card(
                  child: ToolTile(tool: t, onOpen: () => app.openTool(t.kind)),
                ),
              ),
          ],
        ),
      ],
    );
  }
}
