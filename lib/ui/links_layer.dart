import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../src/rust/api/document.dart';
import '../app/theme.dart';

/// Texte de l'infobulle d'un lien : l'adresse, ou « Aller à la page N ».
String linkLabel({String? uri, int? destPage}) {
  if (uri != null) {
    return uri.startsWith('mailto:') ? 'Écrire à ${uri.substring(7)}' : uri;
  }
  if (destPage != null) return 'Aller à la page ${destPage + 1}';
  return '';
}

/// Zones cliquables posées par-dessus une page rendue.
///
/// Les rectangles sont en points PDF (origine en haut à gauche) : on les multiplie par
/// `pxPerPt` pour les placer sur l'image, comme les surlignages de la recherche.
class LinkLayer extends StatelessWidget {
  const LinkLayer({super.key, required this.links, required this.pxPerPt, required this.onTap});

  final List<PageLinkDto> links;
  final double pxPerPt;
  final ValueChanged<PageLinkDto> onTap;

  @override
  Widget build(BuildContext context) {
    return Stack(
      children: [
        for (final l in links)
          Positioned(
            left: l.rect.x * pxPerPt,
            top: l.rect.y * pxPerPt,
            width: l.rect.width * pxPerPt,
            height: l.rect.height * pxPerPt,
            child: _LinkHotspot(link: l, onTap: () => onTap(l)),
          ),
      ],
    );
  }
}

class _LinkHotspot extends StatefulWidget {
  const _LinkHotspot({required this.link, required this.onTap});

  final PageLinkDto link;
  final VoidCallback onTap;

  @override
  State<_LinkHotspot> createState() => _LinkHotspotState();
}

class _LinkHotspotState extends State<_LinkHotspot> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final color = Theme.of(context).colorScheme.primary;
    return Tooltip(
      message: linkLabel(uri: widget.link.uri, destPage: widget.link.destPage),
      waitDuration: const Duration(milliseconds: 350),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onTap,
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 120),
            decoration: BoxDecoration(
              color: _hover ? color.withValues(alpha: 0.12) : Colors.transparent,
              borderRadius: BorderRadius.circular(2),
              border: Border(
                bottom: BorderSide(color: _hover ? color.withValues(alpha: 0.7) : Colors.transparent, width: 1.5),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Panneau « Signets » : le sommaire du PDF, repliable par niveau.
class OutlinePanel extends StatefulWidget {
  const OutlinePanel({super.key, required this.items, required this.currentPage, required this.onTap});

  final List<OutlineItemDto> items;
  final int currentPage;
  final ValueChanged<OutlineItemDto> onTap;

  @override
  State<OutlinePanel> createState() => _OutlinePanelState();
}

class _OutlinePanelState extends State<OutlinePanel> {
  /// Entrées dépliées (index dans la liste aplatie). Par défaut : le premier niveau seul.
  final Set<int> _expanded = {};

  bool _hasChildren(int i) => i + 1 < widget.items.length && widget.items[i + 1].level > widget.items[i].level;

  List<int> _visible() {
    final out = <int>[];
    // Niveau en dessous duquel tout est masqué (parent replié).
    int? hiddenBelow;
    for (var i = 0; i < widget.items.length; i++) {
      final level = widget.items[i].level;
      if (hiddenBelow != null) {
        if (level > hiddenBelow) continue;
        hiddenBelow = null;
      }
      out.add(i);
      if (_hasChildren(i) && !_expanded.contains(i)) hiddenBelow = level;
    }
    return out;
  }

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final scheme = Theme.of(context).colorScheme;
    final visible = _visible();
    return ColoredBox(
      color: palette.surface,
      child: ListView.builder(
        padding: const EdgeInsets.symmetric(vertical: 8),
        itemCount: visible.length,
        itemBuilder: (context, k) {
          final i = visible[k];
          final item = widget.items[i];
          final parent = _hasChildren(i);
          final open = _expanded.contains(i);
          final isCurrent = item.destPage == widget.currentPage;
          return InkWell(
            onTap: () => widget.onTap(item),
            child: Padding(
              padding: EdgeInsets.only(left: 4.0 + 14.0 * item.level.clamp(0, 8), right: 8, top: 5, bottom: 5),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SizedBox(
                    width: 22,
                    height: 20,
                    child: parent
                        ? InkResponse(
                            radius: 12,
                            onTap: () => setState(() => open ? _expanded.remove(i) : _expanded.add(i)),
                            child: Icon(open ? LucideIcons.chevronDown : LucideIcons.chevronRight, size: 15),
                          )
                        : null,
                  ),
                  Expanded(
                    child: Text(
                      item.title.isEmpty ? '(sans titre)' : item.title,
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 13,
                        height: 1.35,
                        fontWeight: isCurrent ? FontWeight.w600 : FontWeight.normal,
                        color: isCurrent ? scheme.primary : null,
                      ),
                    ),
                  ),
                  if (item.destPage != null)
                    Padding(
                      padding: const EdgeInsets.only(left: 6, top: 1),
                      child: Text('${item.destPage! + 1}', style: TextStyle(fontSize: 12, color: palette.muted)),
                    ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }
}
