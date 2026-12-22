import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

import '../app/theme.dart';
import '../src/rust/api/document.dart';
import 'widgets/common.dart';

/// Couleurs des surlignages de recherche (appliquées en « multiplication » sur la page :
/// le texte reste noir et lisible, comme avec un vrai surligneur).
const _hitColor = Color(0xFFFFE45C);
const _currentHitColor = Color(0xFFFF9E3D);
const _currentHitBorder = Color(0xFFF26B00);

/// État de la recherche dans un document : requête, options, résultats, occurrence courante.
///
/// La recherche est relancée automatiquement (avec un délai de 250 ms pendant la frappe)
/// dès que la requête ou une option change. Les réponses périmées sont ignorées.
class DocumentSearch extends ChangeNotifier {
  DocumentSearch({required this.startPage, required this.onReveal});

  /// Page à partir de laquelle on choisit la première occurrence (la page affichée).
  final int Function() startPage;

  /// Appelé quand l'occurrence courante change et doit être rendue visible.
  final VoidCallback onReveal;

  static const limit = 5000;
  static const debounce = Duration(milliseconds: 250);

  DawalDocument? document;

  String query = '';
  bool caseSensitive = false;
  bool wholeWord = false;
  bool matchAccents = false;
  bool regex = false;
  bool preserveCase = true;

  List<SearchHitDto> hits = const [];

  /// Index des occurrences par page (pour le surlignage).
  Map<int, List<int>> hitsByPage = const {};
  int current = -1;
  String? error;
  bool busy = false;

  Timer? _timer;
  int _generation = 0;

  bool get truncated => hits.length >= limit;
  bool get hasHits => hits.isNotEmpty;
  SearchHitDto? get currentHit => current >= 0 && current < hits.length ? hits[current] : null;
  int get pageCount => hitsByPage.length;

  SearchOptionsDto get options => SearchOptionsDto(
    caseSensitive: caseSensitive,
    wholeWord: wholeWord,
    matchAccents: matchAccents,
    regex: regex,
    preserveCase: preserveCase,
  );

  void setQuery(String q) {
    if (q == query) return;
    query = q;
    schedule();
  }

  void toggleCaseSensitive() => _option(() => caseSensitive = !caseSensitive);
  void toggleWholeWord() => _option(() => wholeWord = !wholeWord);
  void toggleMatchAccents() => _option(() => matchAccents = !matchAccents);
  void toggleRegex() => _option(() => regex = !regex);

  void togglePreserveCase() {
    preserveCase = !preserveCase; // n'influe que sur le remplacement
    notifyListeners();
  }

  void _option(VoidCallback change) {
    change();
    schedule(delay: Duration.zero);
  }

  /// Relance la recherche après [delay] (frappe) ou tout de suite.
  void schedule({Duration delay = debounce}) {
    _timer?.cancel();
    if (query.isEmpty) {
      clearResults();
      return;
    }
    busy = true;
    notifyListeners();
    _timer = Timer(delay, run);
  }

  /// Lance la recherche. [keepIndex] : après un remplacement, garder la même position
  /// dans la liste (l'occurrence remplacée disparaît, la suivante prend sa place).
  Future<void> run({int? keepIndex}) async {
    _timer?.cancel();
    final doc = document;
    if (doc == null || query.isEmpty) return;
    final gen = ++_generation;
    busy = true;
    notifyListeners();
    try {
      final result = await doc.search(query: query, options: options, limit: limit);
      if (gen != _generation) return;
      hits = result;
      error = null;
      final byPage = <int, List<int>>{};
      for (var i = 0; i < result.length; i++) {
        (byPage[result[i].page] ??= []).add(i);
      }
      hitsByPage = byPage;
      if (result.isEmpty) {
        current = -1;
      } else if (keepIndex != null) {
        current = keepIndex < result.length ? math.max(keepIndex, 0) : 0;
      } else {
        // Comme Acrobat : la première occurrence à partir de la page affichée.
        final from = startPage();
        final i = result.indexWhere((h) => h.page >= from);
        current = i < 0 ? 0 : i;
      }
      busy = false;
      notifyListeners();
      if (current >= 0) onReveal();
    } catch (e) {
      if (gen != _generation) return;
      hits = const [];
      hitsByPage = const {};
      current = -1;
      error = friendlySearchError(errorText(e));
      busy = false;
      notifyListeners();
    }
  }

  /// Efface les résultats et les surlignages (la requête est conservée).
  void clearResults() {
    _timer?.cancel();
    _generation++;
    hits = const [];
    hitsByPage = const {};
    current = -1;
    error = null;
    busy = false;
    notifyListeners();
  }

  void select(int index) {
    if (hits.isEmpty) return;
    current = index % hits.length;
    notifyListeners();
    onReveal();
  }

  void next() => select(current + 1);
  void previous() => select(current - 1 + hits.length);

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }
}

/// Message d'erreur court et en français pour une expression régulière invalide
/// (le moteur regex renvoie un diagnostic détaillé en anglais, sur plusieurs lignes).
String friendlySearchError(String message) {
  if (!message.contains('regex parse error') && !message.contains('error:')) {
    return message.split('\n').first;
  }
  const known = {
    'unclosed character class': 'crochet « [ » non fermé',
    'unclosed group': 'parenthèse « ( » non fermée',
    'unopened group': 'parenthèse « ) » sans ouvrante',
    'repetition operator missing expression': 'quantificateur (*, +, ?) sans élément à répéter',
    'unclosed counted repetition': 'accolade « { » non fermée',
    'incomplete escape sequence': 'séquence d\'échappement « \\ » incomplète',
    'unrecognized escape sequence': 'séquence d\'échappement inconnue',
    'invalid character class range': 'plage de caractères invalide',
    'look-around': 'les assertions « lookahead / lookbehind » ne sont pas prises en charge',
    'backreferences': 'les références arrière (\\1…) ne sont pas prises en charge',
    'empty character class': 'classe de caractères vide',
  };
  for (final e in known.entries) {
    if (message.contains(e.key)) return 'Expression régulière invalide : ${e.value}.';
  }
  return 'Expression régulière invalide : vérifiez la syntaxe.';
}

// ---------------------------------------------------------------------------
// Surlignage

/// Dessine les occurrences d'une page au-dessus de son image.
/// Les rectangles sont en points PDF (origine en haut à gauche) : on les multiplie
/// par [pxPerPt], le même facteur que celui utilisé pour dimensionner la page.
class HitHighlightPainter extends CustomPainter {
  HitHighlightPainter({required this.hits, required this.current, required this.pxPerPt});

  final List<SearchHitDto> hits;
  final SearchHitDto? current;
  final double pxPerPt;

  @override
  void paint(Canvas canvas, Size size) {
    final fill = Paint()
      ..color = _hitColor
      ..blendMode = BlendMode.multiply;
    for (final h in hits) {
      if (identical(h, current)) continue;
      for (final r in h.rects) {
        canvas.drawRRect(_rrect(r), fill);
      }
    }
    final cur = current;
    if (cur != null) {
      final strong = Paint()
        ..color = _currentHitColor
        ..blendMode = BlendMode.multiply;
      final border = Paint()
        ..color = _currentHitBorder
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.5;
      for (final r in cur.rects) {
        final rr = _rrect(r);
        canvas.drawRRect(rr, strong);
        canvas.drawRRect(rr.inflate(1), border);
      }
    }
  }

  RRect _rrect(TextRectDto r) {
    // Une petite marge rend le surlignage plus lisible, sans déborder sur les lignes voisines.
    final padX = 1.0 + 0.5 * pxPerPt;
    final padY = 0.5 * pxPerPt;
    return RRect.fromRectAndRadius(
      Rect.fromLTWH(
        r.x * pxPerPt - padX,
        r.y * pxPerPt - padY,
        r.width * pxPerPt + 2 * padX,
        r.height * pxPerPt + 2 * padY,
      ),
      const Radius.circular(2),
    );
  }

  @override
  bool shouldRepaint(covariant HitHighlightPainter old) =>
      !identical(old.hits, hits) || !identical(old.current, current) || old.pxPerPt != pxPerPt;
}

// ---------------------------------------------------------------------------
// Barre de recherche flottante

/// Barre « Rechercher / Remplacer » flottante, en haut à droite du lecteur.
class FindPanel extends StatelessWidget {
  const FindPanel({
    super.key,
    required this.search,
    required this.queryController,
    required this.replaceController,
    required this.queryFocus,
    required this.replaceFocus,
    required this.replaceOpen,
    required this.resultsOpen,
    required this.replacing,
    required this.onToggleReplace,
    required this.onToggleResults,
    required this.onClose,
    required this.onReplace,
    required this.onReplaceAll,
    this.maxWidth = width,
  });

  final DocumentSearch search;
  final TextEditingController queryController;
  final TextEditingController replaceController;
  final FocusNode queryFocus;
  final FocusNode replaceFocus;
  final bool replaceOpen;
  final bool resultsOpen;
  final bool replacing;
  final VoidCallback onToggleReplace;
  final VoidCallback onToggleResults;
  final VoidCallback onClose;
  final VoidCallback onReplace;
  final VoidCallback onReplaceAll;
  final double maxWidth;

  static const width = 540.0;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final scheme = Theme.of(context).colorScheme;
    final canNavigate = search.hasHits;
    final canReplace = search.hasHits && !replacing;

    // FocusScope : Tab circule dans la barre (Rechercher → Remplacer par → boutons) sans en sortir.
    return FocusScope(
      child: Material(
        color: palette.surface,
        elevation: 8,
        shadowColor: Colors.black54,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(color: palette.border),
        ),
        child: SizedBox(
          width: maxWidth,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(6, 8, 8, 8),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    _SmallIconButton(
                      tooltip: replaceOpen ? 'Masquer le remplacement' : 'Remplacer (Ctrl+H)',
                      icon: replaceOpen ? LucideIcons.chevronDown : LucideIcons.chevronRight,
                      onPressed: onToggleReplace,
                    ),
                    const SizedBox(width: 2),
                    Expanded(
                      child: CallbackShortcuts(
                        bindings: {
                          const SingleActivator(LogicalKeyboardKey.enter): search.next,
                          const SingleActivator(LogicalKeyboardKey.numpadEnter): search.next,
                          const SingleActivator(LogicalKeyboardKey.enter, shift: true): search.previous,
                          const SingleActivator(LogicalKeyboardKey.numpadEnter, shift: true): search.previous,
                        },
                        child: _Field(
                          controller: queryController,
                          focusNode: queryFocus,
                          hint: 'Rechercher dans le document',
                          icon: LucideIcons.search,
                          error: search.error != null,
                          onChanged: search.setQuery,
                          trailing: maxWidth >= 430
                              ? [
                                  _OptionToggle(
                                    tooltip: 'Respecter la casse',
                                    selected: search.caseSensitive,
                                    onTap: search.toggleCaseSensitive,
                                    child: const Icon(LucideIcons.caseSensitive, size: 17),
                                  ),
                                  _OptionToggle(
                                    tooltip: 'Mot entier',
                                    selected: search.wholeWord,
                                    onTap: search.toggleWholeWord,
                                    child: const Icon(LucideIcons.wholeWord, size: 17),
                                  ),
                                  _OptionToggle(
                                    tooltip: 'Respecter les accents',
                                    selected: search.matchAccents,
                                    onTap: search.toggleMatchAccents,
                                    child: const Text(
                                      'É',
                                      style: TextStyle(fontSize: 14, fontWeight: FontWeight.w700, height: 1),
                                    ),
                                  ),
                                  _OptionToggle(
                                    tooltip: 'Expression régulière',
                                    selected: search.regex,
                                    onTap: search.toggleRegex,
                                    child: const Icon(LucideIcons.regex, size: 17),
                                  ),
                                ]
                              : const [],
                        ),
                      ),
                    ),
                    const SizedBox(width: 6),
                    if (maxWidth >= 460) SizedBox(width: 108, child: _CountLabel(search: search)),
                    _SmallIconButton(
                      tooltip: 'Occurrence précédente (Maj+Entrée)',
                      icon: LucideIcons.chevronUp,
                      onPressed: canNavigate ? search.previous : null,
                    ),
                    _SmallIconButton(
                      tooltip: 'Occurrence suivante (Entrée)',
                      icon: LucideIcons.chevronDown,
                      onPressed: canNavigate ? search.next : null,
                    ),
                    _SmallIconButton(
                      tooltip: resultsOpen
                          ? 'Masquer la liste des résultats'
                          : 'Afficher la liste des résultats',
                      icon: LucideIcons.panelRight,
                      selected: resultsOpen,
                      onPressed: onToggleResults,
                    ),
                    _SmallIconButton(tooltip: 'Fermer (Échap)', icon: LucideIcons.x, onPressed: onClose),
                  ],
                ),
                if (maxWidth < 460)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(36, 4, 4, 0),
                    child: Wrap(
                      spacing: 4,
                      runSpacing: 4,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        if (maxWidth < 430) ...[
                          _OptionToggle(
                            tooltip: 'Respecter la casse',
                            selected: search.caseSensitive,
                            onTap: search.toggleCaseSensitive,
                            child: const Icon(LucideIcons.caseSensitive, size: 17),
                          ),
                          _OptionToggle(
                            tooltip: 'Mot entier',
                            selected: search.wholeWord,
                            onTap: search.toggleWholeWord,
                            child: const Icon(LucideIcons.wholeWord, size: 17),
                          ),
                          _OptionToggle(
                            tooltip: 'Respecter les accents',
                            selected: search.matchAccents,
                            onTap: search.toggleMatchAccents,
                            child: const Text(
                              'É',
                              style: TextStyle(fontSize: 14, fontWeight: FontWeight.w700, height: 1),
                            ),
                          ),
                          _OptionToggle(
                            tooltip: 'Expression régulière',
                            selected: search.regex,
                            onTap: search.toggleRegex,
                            child: const Icon(LucideIcons.regex, size: 17),
                          ),
                          const SizedBox(width: 6),
                        ],
                        _CountLabel(search: search),
                      ],
                    ),
                  ),
                if (search.error != null)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(36, 6, 4, 0),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Icon(LucideIcons.circleAlert, size: 15, color: scheme.error),
                        const SizedBox(width: 6),
                        Expanded(
                          child: Text(
                            search.error!,
                            maxLines: 3,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: scheme.error, fontSize: 12.5),
                          ),
                        ),
                      ],
                    ),
                  ),
                if (replaceOpen) ...[
                  const SizedBox(height: 6),
                  Row(
                    children: [
                      SizedBox(width: maxWidth >= 420 ? 32 : 4),
                      Expanded(
                        child: CallbackShortcuts(
                          bindings: {
                            const SingleActivator(LogicalKeyboardKey.enter): () {
                              if (canReplace) onReplace();
                            },
                            const SingleActivator(LogicalKeyboardKey.enter, control: true, alt: true): () {
                              if (canReplace) onReplaceAll();
                            },
                          },
                          child: _Field(
                            controller: replaceController,
                            focusNode: replaceFocus,
                            hint: 'Remplacer par',
                            icon: LucideIcons.replace,
                          ),
                        ),
                      ),
                      const SizedBox(width: 6),
                      if (maxWidth >= 440) ...[
                        _ActionButton(
                          label: 'Remplacer',
                          tooltip: 'Remplacer l\'occurrence sélectionnée puis passer à la suivante (Entrée)',
                          onPressed: canReplace ? onReplace : null,
                        ),
                        const SizedBox(width: 6),
                        _ActionButton(
                          label: 'Tout remplacer',
                          tooltip: 'Remplacer toutes les occurrences du document (Ctrl+Alt+Entrée)',
                          primary: true,
                          onPressed: canReplace ? onReplaceAll : null,
                        ),
                      ],
                    ],
                  ),
                  if (maxWidth < 440)
                    Padding(
                      padding: const EdgeInsets.only(top: 6),
                      child: Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        alignment: WrapAlignment.end,
                        children: [
                          _ActionButton(
                            label: 'Remplacer',
                            tooltip: 'Remplacer l\'occurrence sélectionnée puis passer à la suivante (Entrée)',
                            onPressed: canReplace ? onReplace : null,
                          ),
                          _ActionButton(
                            label: 'Tout remplacer',
                            tooltip: 'Remplacer toutes les occurrences du document (Ctrl+Alt+Entrée)',
                            primary: true,
                            onPressed: canReplace ? onReplaceAll : null,
                          ),
                        ],
                      ),
                    ),
                  Padding(
                    padding: const EdgeInsets.only(left: 26, top: 2),
                    child: Row(
                      children: [
                        Tooltip(
                          message: 'Reprendre la casse de chaque occurrence (« CISSE » devient « DIOP »)',
                          child: InkWell(
                            borderRadius: BorderRadius.circular(6),
                            onTap: search.togglePreserveCase,
                            child: Padding(
                              padding: const EdgeInsets.only(right: 8),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Checkbox(
                                    value: search.preserveCase,
                                    visualDensity: VisualDensity.compact,
                                    materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                    onChanged: (_) => search.togglePreserveCase(),
                                  ),
                                  const Text('Conserver la casse', style: TextStyle(fontSize: 13)),
                                ],
                              ),
                            ),
                          ),
                        ),
                        const Spacer(),
                        if (replacing)
                          const Padding(
                            padding: EdgeInsets.only(right: 6),
                            child: SizedBox.square(
                              dimension: 14,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            ),
                          ),
                      ],
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _CountLabel extends StatelessWidget {
  const _CountLabel({required this.search});
  final DocumentSearch search;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final scheme = Theme.of(context).colorScheme;
    if (search.query.isEmpty) return const SizedBox.shrink();
    if (search.busy && !search.hasHits) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          const SizedBox.square(dimension: 14, child: CircularProgressIndicator(strokeWidth: 2)),
          const SizedBox(width: 8),
          Flexible(
            child: Text(
              'Recherche…',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: palette.muted, fontSize: 12.5),
            ),
          ),
        ],
      );
    }
    if (search.error != null) {
      return Text(
        'Invalide',
        textAlign: TextAlign.center,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: scheme.error, fontSize: 12.5, fontWeight: FontWeight.w600),
      );
    }
    if (!search.hasHits) {
      return Text(
        'Aucun résultat',
        textAlign: TextAlign.center,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: scheme.error, fontSize: 12.5, fontWeight: FontWeight.w600),
      );
    }
    final total = '${formatCount(search.hits.length)}${search.truncated ? '+' : ''}';
    return Text.rich(
      TextSpan(
        children: search.current < 0
            ? [TextSpan(text: 'Trouvé $total fois')]
            : [
                TextSpan(
                  text: formatCount(search.current + 1),
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
                TextSpan(
                  text: ' sur ',
                  style: TextStyle(color: palette.muted),
                ),
                TextSpan(
                  text: total,
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
              ],
      ),
      textAlign: TextAlign.center,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: const TextStyle(fontSize: 14),
    );
  }
}

/// Nombre avec espace fine comme séparateur de milliers (« 1 234 »).
String formatCount(int n) {
  final s = n.toString();
  final b = StringBuffer();
  for (var i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 == 0) b.write(' ');
    b.write(s[i]);
  }
  return b.toString();
}

class _Field extends StatelessWidget {
  const _Field({
    required this.controller,
    required this.focusNode,
    required this.hint,
    required this.icon,
    this.onChanged,
    this.trailing = const [],
    this.error = false,
  });

  final TextEditingController controller;
  final FocusNode focusNode;
  final String hint;
  final IconData icon;
  final ValueChanged<String>? onChanged;
  final List<Widget> trailing;
  final bool error;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final scheme = Theme.of(context).colorScheme;
    OutlineInputBorder border(Color c, [double w = 1]) => OutlineInputBorder(
      borderRadius: BorderRadius.circular(8),
      borderSide: BorderSide(color: c, width: w),
    );
    return SizedBox(
      height: 36,
      child: TextField(
        controller: controller,
        focusNode: focusNode,
        onChanged: onChanged,
        style: const TextStyle(fontSize: 14),
        cursorWidth: 1.5,
        decoration: InputDecoration(
          isDense: true,
          filled: true,
          fillColor: palette.background,
          hintText: hint,
          hintStyle: TextStyle(color: palette.muted, fontSize: 14),
          contentPadding: const EdgeInsets.symmetric(vertical: 9, horizontal: 8),
          prefixIcon: Icon(icon, size: 17, color: palette.muted),
          prefixIconConstraints: const BoxConstraints(minWidth: 34, minHeight: 34),
          suffixIcon: trailing.isEmpty
              ? null
              : Padding(
                  padding: const EdgeInsets.only(right: 4),
                  child: Row(mainAxisSize: MainAxisSize.min, children: trailing),
                ),
          suffixIconConstraints: const BoxConstraints(minHeight: 30),
          enabledBorder: border(error ? scheme.error : palette.border),
          focusedBorder: border(error ? scheme.error : DawalColors.brand, 1.5),
        ),
      ),
    );
  }
}

/// Bascule d'option compacte (comme dans VS Code) avec infobulle.
class _OptionToggle extends StatelessWidget {
  const _OptionToggle({
    required this.tooltip,
    required this.selected,
    required this.onTap,
    required this.child,
  });

  final String tooltip;
  final bool selected;
  final VoidCallback onTap;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final fg = selected ? DawalColors.brand : palette.muted;
    return Tooltip(
      message: '$tooltip${selected ? ' (activé)' : ''}',
      child: Padding(
        padding: const EdgeInsets.only(left: 2),
        child: Material(
          color: selected ? DawalColors.brand.withValues(alpha: 0.16) : Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5),
            side: BorderSide(color: selected ? DawalColors.brand.withValues(alpha: 0.7) : Colors.transparent),
          ),
          child: InkWell(
            borderRadius: BorderRadius.circular(5),
            canRequestFocus: false, // Tab passe directement au champ « Remplacer par »
            onTap: onTap,
            child: SizedBox(
              width: 26,
              height: 26,
              child: Center(
                child: IconTheme.merge(
                  data: IconThemeData(color: fg),
                  child: DefaultTextStyle.merge(
                    style: TextStyle(color: fg),
                    child: child,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _SmallIconButton extends StatelessWidget {
  const _SmallIconButton({
    required this.tooltip,
    required this.icon,
    required this.onPressed,
    this.selected = false,
  });

  final String tooltip;
  final IconData icon;
  final VoidCallback? onPressed;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    // Hors de l'ordre de tabulation : Tab va de « Rechercher » à « Remplacer par ».
    return ExcludeFocus(
      child: IconButton(
        tooltip: tooltip,
        onPressed: onPressed,
        isSelected: selected,
        iconSize: 18,
        visualDensity: VisualDensity.compact,
        constraints: const BoxConstraints.tightFor(width: 32, height: 32),
        padding: EdgeInsets.zero,
        style: IconButton.styleFrom(shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(6))),
        icon: Icon(icon),
      ),
    );
  }
}

class _ActionButton extends StatelessWidget {
  const _ActionButton({
    required this.label,
    required this.tooltip,
    required this.onPressed,
    this.primary = false,
  });

  final String label;
  final String tooltip;
  final VoidCallback? onPressed;
  final bool primary;

  @override
  Widget build(BuildContext context) {
    final style = ButtonStyle(
      shape: WidgetStatePropertyAll(RoundedRectangleBorder(borderRadius: BorderRadius.circular(8))),
      padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 12)),
      minimumSize: const WidgetStatePropertyAll(Size(0, 36)),
      textStyle: const WidgetStatePropertyAll(TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
      visualDensity: VisualDensity.compact,
    );
    return Tooltip(
      message: tooltip,
      child: primary
          ? FilledButton(onPressed: onPressed, style: style, child: Text(label))
          : OutlinedButton(
              onPressed: onPressed,
              style: style.copyWith(
                side: WidgetStateProperty.resolveWith(
                  (s) => BorderSide(
                    color: s.contains(WidgetState.disabled)
                        ? DawalPalette.of(context).border
                        : Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.5),
                  ),
                ),
              ),
              child: Text(label),
            ),
    );
  }
}

// ---------------------------------------------------------------------------
// Liste des résultats

sealed class _Entry {}

class _PageHeader extends _Entry {
  _PageHeader(this.page, this.count);
  final int page;
  final int count;
}

class _HitEntry extends _Entry {
  _HitEntry(this.index);
  final int index;
}

/// Panneau latéral des résultats, groupés par page, avec extrait de contexte.
class SearchResultsPanel extends StatefulWidget {
  const SearchResultsPanel({super.key, required this.search, required this.onClose});

  final DocumentSearch search;
  final VoidCallback onClose;

  static const width = 340.0;

  @override
  State<SearchResultsPanel> createState() => _SearchResultsPanelState();
}

class _SearchResultsPanelState extends State<SearchResultsPanel> {
  static const _headerExtent = 34.0;
  static const _hitExtent = 58.0;

  final _scroll = ScrollController();
  List<_Entry> _entries = const [];
  List<SearchHitDto>? _builtFor;
  int _lastCurrent = -1;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  void _rebuildEntries() {
    final s = widget.search;
    if (identical(_builtFor, s.hits)) return;
    _builtFor = s.hits;
    _lastCurrent = -1;
    final entries = <_Entry>[];
    var lastPage = -1;
    for (var i = 0; i < s.hits.length; i++) {
      final p = s.hits[i].page;
      if (p != lastPage) {
        entries.add(_PageHeader(p, s.hitsByPage[p]?.length ?? 0));
        lastPage = p;
      }
      entries.add(_HitEntry(i));
    }
    _entries = entries;
  }

  double _extent(_Entry e) => e is _PageHeader ? _headerExtent : _hitExtent;

  /// Fait défiler la liste pour que l'occurrence courante soit visible.
  void _ensureCurrentVisible() {
    final cur = widget.search.current;
    if (cur == _lastCurrent) return;
    _lastCurrent = cur;
    if (cur < 0) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scroll.hasClients) return;
      var y = 0.0;
      double? top;
      for (final e in _entries) {
        if (e is _HitEntry && e.index == cur) {
          top = y;
          break;
        }
        y += _extent(e);
      }
      if (top == null) return;
      final pos = _scroll.position;
      final view = pos.viewportDimension;
      if (top >= pos.pixels + _headerExtent && top + _hitExtent <= pos.pixels + view) return;
      final target = (top - view / 3).clamp(0.0, pos.maxScrollExtent);
      _scroll.animateTo(target, duration: const Duration(milliseconds: 180), curve: Curves.easeOutCubic);
    });
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.search;
    final palette = DawalPalette.of(context);
    _rebuildEntries();
    _ensureCurrentVisible();

    final subtitle = s.hasHits
        ? 'Trouvé ${formatCount(s.hits.length)}${s.truncated ? '+' : ''} fois'
              ' · ${s.pageCount} page${s.pageCount > 1 ? 's' : ''}'
        : null;

    return Container(
      width: SearchResultsPanel.width,
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(left: BorderSide(color: palette.border)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 8, 10),
            child: Row(
              children: [
                const Icon(LucideIcons.textSearch, size: 20, color: DawalColors.brand),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      const Text('Résultats', style: TextStyle(fontSize: 15, fontWeight: FontWeight.w700)),
                      if (subtitle != null)
                        Text(subtitle, style: TextStyle(color: palette.muted, fontSize: 12.5)),
                    ],
                  ),
                ),
                IconButton(
                  tooltip: 'Masquer la liste',
                  visualDensity: VisualDensity.compact,
                  iconSize: 18,
                  onPressed: widget.onClose,
                  icon: const Icon(LucideIcons.x),
                ),
              ],
            ),
          ),
          Divider(height: 1, color: palette.border),
          Expanded(child: _content(context)),
          if (s.truncated)
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              color: palette.surfaceHigh,
              child: Text(
                'Seuls les ${formatCount(DocumentSearch.limit)} premiers résultats sont affichés. '
                'Précisez votre recherche.',
                style: TextStyle(color: palette.muted, fontSize: 12),
              ),
            ),
        ],
      ),
    );
  }

  Widget _content(BuildContext context) {
    final s = widget.search;
    final palette = DawalPalette.of(context);
    if (s.query.isEmpty) {
      return _EmptyState(
        icon: LucideIcons.search,
        title: 'Rechercher dans le document',
        message: 'Tapez un mot ou une expression : toutes les pages sont parcourues.',
      );
    }
    if (s.error != null) {
      return _EmptyState(icon: LucideIcons.regex, title: 'Expression invalide', message: s.error!);
    }
    if (!s.hasHits) {
      if (s.busy) return const Center(child: CircularProgressIndicator());
      final tips = [
        if (s.wholeWord) 'désactivez « Mot entier »',
        if (s.caseSensitive) 'désactivez « Respecter la casse »',
        if (s.matchAccents) 'désactivez « Respecter les accents »',
      ];
      return _EmptyState(
        icon: LucideIcons.searchX,
        title: 'Aucun résultat',
        message: tips.isEmpty
            ? 'Aucune occurrence de « ${s.query} » dans ce document.'
            : 'Aucune occurrence de « ${s.query} ». Essayez : ${tips.join(', ')}.',
      );
    }
    return Scrollbar(
      controller: _scroll,
      child: ListView.builder(
        controller: _scroll,
        padding: const EdgeInsets.only(bottom: 12),
        itemCount: _entries.length,
        itemExtentBuilder: (i, _) => i < _entries.length ? _extent(_entries[i]) : null,
        itemBuilder: (context, i) => switch (_entries[i]) {
          _PageHeader(:final page, :final count) => Container(
            padding: const EdgeInsets.fromLTRB(16, 10, 16, 4),
            alignment: Alignment.bottomLeft,
            child: Row(
              children: [
                Icon(LucideIcons.fileText, size: 14, color: palette.muted),
                const SizedBox(width: 6),
                Text(
                  'Page ${page + 1}',
                  style: TextStyle(color: palette.muted, fontSize: 12, fontWeight: FontWeight.w700),
                ),
                const Spacer(),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 1),
                  decoration: BoxDecoration(
                    color: palette.surfaceHigh,
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    '$count',
                    style: TextStyle(color: palette.muted, fontSize: 11.5, fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
          ),
          _HitEntry(:final index) => _HitTile(
            hit: s.hits[index],
            selected: index == s.current,
            onTap: () => s.select(index),
          ),
        },
      ),
    );
  }
}

class _HitTile extends StatelessWidget {
  const _HitTile({required this.hit, required this.selected, required this.onTap});

  final SearchHitDto hit;
  final bool selected;
  final VoidCallback onTap;

  static String _clean(String s) => s.replaceAll(RegExp(r'\s+'), ' ');

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    final dark = Theme.of(context).brightness == Brightness.dark;
    final before = _clean(hit.before).trimLeft();
    final after = _clean(hit.after).trimRight();
    final markBg = dark ? const Color(0xFF8A6A00) : const Color(0xFFFFE45C);
    final markFg = dark ? Colors.white : Colors.black;

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      child: Material(
        color: selected ? DawalColors.brand.withValues(alpha: dark ? 0.18 : 0.10) : Colors.transparent,
        borderRadius: BorderRadius.circular(8),
        child: InkWell(
          borderRadius: BorderRadius.circular(8),
          onTap: onTap,
          child: Container(
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(8),
              border: Border(
                left: BorderSide(color: selected ? _currentHitBorder : Colors.transparent, width: 3),
              ),
            ),
            padding: const EdgeInsets.fromLTRB(10, 6, 10, 6),
            alignment: Alignment.centerLeft,
            child: Text.rich(
              TextSpan(
                children: [
                  TextSpan(
                    text: 'p. ${hit.page + 1} · ',
                    style: TextStyle(color: palette.muted, fontWeight: FontWeight.w600, fontSize: 12.5),
                  ),
                  if (hit.before.isNotEmpty) TextSpan(text: '…$before'),
                  TextSpan(
                    text: _clean(hit.matched),
                    style: TextStyle(fontWeight: FontWeight.w700, color: markFg, backgroundColor: markBg),
                  ),
                  if (hit.after.isNotEmpty) TextSpan(text: '$after…'),
                ],
              ),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 13, height: 1.35, color: Theme.of(context).colorScheme.onSurface),
            ),
          ),
        ),
      ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  const _EmptyState({required this.icon, required this.title, required this.message});

  final IconData icon;
  final String title;
  final String message;

  @override
  Widget build(BuildContext context) {
    final palette = DawalPalette.of(context);
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(icon, size: 40, color: palette.muted),
          const SizedBox(height: 12),
          Text(title, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w700)),
          const SizedBox(height: 6),
          Text(
            message,
            textAlign: TextAlign.center,
            style: TextStyle(color: palette.muted, fontSize: 13),
          ),
        ],
      ),
    );
  }
}

/// Confirmation avant la première modification d'un document signé.
Future<bool> confirmEditSignedDocument(BuildContext context, int signatures) async {
  final palette = DawalPalette.of(context);
  final plural = signatures > 1;
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      icon: const Icon(LucideIcons.fileSignature, size: 36, color: DawalColors.brand),
      title: const Text('Ce document est signé'),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              plural
                  ? 'Ce PDF comporte $signatures signatures numériques.'
                  : 'Ce PDF comporte une signature numérique.',
            ),
            const SizedBox(height: 12),
            const Text(
              'Dawal PDF conservera intacte la version signée et ajoutera vos modifications '
              'sous la forme d\'une nouvelle révision du document.',
            ),
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: const Color(0xFFF2A33A).withValues(alpha: 0.14),
                borderRadius: BorderRadius.circular(8),
                border: Border.all(color: const Color(0xFFF2A33A).withValues(alpha: 0.5)),
              ),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Icon(LucideIcons.shieldAlert, size: 18, color: Color(0xFFE08A12)),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      'Les lecteurs PDF (Adobe Acrobat, etc.) indiqueront cependant que la signature '
                      'a été « modifiée après signature ».',
                      style: TextStyle(color: Theme.of(context).colorScheme.onSurface),
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 8),
            Text(
              'Rien n\'est écrit sur le disque avant l\'enregistrement.',
              style: TextStyle(color: palette.muted, fontSize: 12.5),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Annuler')),
        FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Modifier quand même')),
      ],
    ),
  );
  return ok ?? false;
}
