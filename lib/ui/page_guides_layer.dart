import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'studio_models.dart';

/// Type d'aimantation déclenché par un repère magnétique.
enum SmartGuideKind { center, margin, sibling }

/// Une ligne de repère magnétique active (en points PDF) affichée pendant le glisser-déposer.
class SmartGuideLine {
  const SmartGuideLine({
    required this.isVertical,
    required this.positionPt,
    required this.startPt,
    required this.endPt,
    required this.kind,
    this.label,
  });

  final bool isVertical;
  final double positionPt;
  final double startPt;
  final double endPt;
  final SmartGuideKind kind;
  final String? label;
}

/// Résultat d'un calcul d'aimantation magnétique pour un cadre en cours de déplacement.
class SmartSnapResult {
  const SmartSnapResult({
    required this.rectPt,
    required this.snapDeltaPt,
    required this.guides,
  });

  final Rect rectPt;
  final Offset snapDeltaPt;
  final List<SmartGuideLine> guides;
}

/// Calcule l'aimantation magnétique (centre de page, marges PDF, autres éléments de la page)
/// pour un élément en cours de déplacement (`movingPt`, coordonnées PDF affichées).
SmartSnapResult computeMagneticSnap({
  required Rect movingPt,
  required double pageWidthPt,
  required double pageHeightPt,
  required PageMarginSettings margins,
  List<Rect> siblingRectsPt = const [],
  bool enabled = true,
  double thresholdPt = 5.5,
}) {
  if (!enabled || pageWidthPt <= 0 || pageHeightPt <= 0) {
    return SmartSnapResult(rectPt: movingPt, snapDeltaPt: Offset.zero, guides: const []);
  }

  final leftMargin = margins.leftPt.clamp(0.0, pageWidthPt * 0.45);
  final rightMarginEdge = (pageWidthPt - margins.rightPt).clamp(pageWidthPt * 0.55, pageWidthPt);
  final topMargin = margins.topPt.clamp(0.0, pageHeightPt * 0.45);
  final bottomMarginEdge = (pageHeightPt - margins.bottomPt).clamp(pageHeightPt * 0.55, pageHeightPt);
  final pageCenterX = pageWidthPt / 2.0;
  final pageCenterY = pageHeightPt / 2.0;

  double bestDx = 0.0;
  double bestXDist = thresholdPt + 0.001;
  SmartGuideLine? bestXGuide;

  void trySnapX(double delta, SmartGuideLine guide, {double priorityBonus = 0.0}) {
    final dist = delta.abs();
    if (dist <= thresholdPt && (dist - priorityBonus) < bestXDist) {
      bestXDist = dist - priorityBonus;
      bestDx = delta;
      bestXGuide = guide;
    }
  }

  // 1. Centre horizontal de la page (priorité légère pour faciliter le centrage exact)
  trySnapX(
    pageCenterX - movingPt.center.dx,
    SmartGuideLine(
      isVertical: true,
      positionPt: pageCenterX,
      startPt: 0,
      endPt: pageHeightPt,
      kind: SmartGuideKind.center,
      label: 'Centre',
    ),
    priorityBonus: 0.75,
  );

  // 2. Marges gauche et droite
  trySnapX(
    leftMargin - movingPt.left,
    SmartGuideLine(
      isVertical: true,
      positionPt: leftMargin,
      startPt: 0,
      endPt: pageHeightPt,
      kind: SmartGuideKind.margin,
      label: 'Marge G',
    ),
    priorityBonus: 0.25,
  );
  trySnapX(
    rightMarginEdge - movingPt.right,
    SmartGuideLine(
      isVertical: true,
      positionPt: rightMarginEdge,
      startPt: 0,
      endPt: pageHeightPt,
      kind: SmartGuideKind.margin,
      label: 'Marge D',
    ),
    priorityBonus: 0.25,
  );

  // 3. Alignement avec les autres éléments de la page (gauche, centre, droite)
  for (final s in siblingRectsPt) {
    final yStart = math.min(movingPt.top, s.top) - 8.0;
    final yEnd = math.max(movingPt.bottom, s.bottom) + 8.0;
    trySnapX(
      s.left - movingPt.left,
      SmartGuideLine(
        isVertical: true,
        positionPt: s.left,
        startPt: yStart.clamp(0.0, pageHeightPt),
        endPt: yEnd.clamp(0.0, pageHeightPt),
        kind: SmartGuideKind.sibling,
      ),
    );
    trySnapX(
      s.center.dx - movingPt.center.dx,
      SmartGuideLine(
        isVertical: true,
        positionPt: s.center.dx,
        startPt: yStart.clamp(0.0, pageHeightPt),
        endPt: yEnd.clamp(0.0, pageHeightPt),
        kind: SmartGuideKind.sibling,
      ),
    );
    trySnapX(
      s.right - movingPt.right,
      SmartGuideLine(
        isVertical: true,
        positionPt: s.right,
        startPt: yStart.clamp(0.0, pageHeightPt),
        endPt: yEnd.clamp(0.0, pageHeightPt),
        kind: SmartGuideKind.sibling,
      ),
    );
  }

  double bestDy = 0.0;
  double bestYDist = thresholdPt + 0.001;
  SmartGuideLine? bestYGuide;

  void trySnapY(double delta, SmartGuideLine guide, {double priorityBonus = 0.0}) {
    final dist = delta.abs();
    if (dist <= thresholdPt && (dist - priorityBonus) < bestYDist) {
      bestYDist = dist - priorityBonus;
      bestDy = delta;
      bestYGuide = guide;
    }
  }

  // 1. Milieu vertical de la page
  trySnapY(
    pageCenterY - movingPt.center.dy,
    SmartGuideLine(
      isVertical: false,
      positionPt: pageCenterY,
      startPt: 0,
      endPt: pageWidthPt,
      kind: SmartGuideKind.center,
      label: 'Milieu',
    ),
    priorityBonus: 0.75,
  );

  // 2. Marges haut et bas
  trySnapY(
    topMargin - movingPt.top,
    SmartGuideLine(
      isVertical: false,
      positionPt: topMargin,
      startPt: 0,
      endPt: pageWidthPt,
      kind: SmartGuideKind.margin,
      label: 'Marge H',
    ),
    priorityBonus: 0.25,
  );
  trySnapY(
    bottomMarginEdge - movingPt.bottom,
    SmartGuideLine(
      isVertical: false,
      positionPt: bottomMarginEdge,
      startPt: 0,
      endPt: pageWidthPt,
      kind: SmartGuideKind.margin,
      label: 'Marge B',
    ),
    priorityBonus: 0.25,
  );

  // 3. Alignement avec les autres éléments (haut, milieu, bas)
  for (final s in siblingRectsPt) {
    final xStart = math.min(movingPt.left, s.left) - 8.0;
    final xEnd = math.max(movingPt.right, s.right) + 8.0;
    trySnapY(
      s.top - movingPt.top,
      SmartGuideLine(
        isVertical: false,
        positionPt: s.top,
        startPt: xStart.clamp(0.0, pageWidthPt),
        endPt: xEnd.clamp(0.0, pageWidthPt),
        kind: SmartGuideKind.sibling,
      ),
    );
    trySnapY(
      s.center.dy - movingPt.center.dy,
      SmartGuideLine(
        isVertical: false,
        positionPt: s.center.dy,
        startPt: xStart.clamp(0.0, pageWidthPt),
        endPt: xEnd.clamp(0.0, pageWidthPt),
        kind: SmartGuideKind.sibling,
      ),
    );
    trySnapY(
      s.bottom - movingPt.bottom,
      SmartGuideLine(
        isVertical: false,
        positionPt: s.bottom,
        startPt: xStart.clamp(0.0, pageWidthPt),
        endPt: xEnd.clamp(0.0, pageWidthPt),
        kind: SmartGuideKind.sibling,
      ),
    );
  }

  final guides = <SmartGuideLine>[
    if (bestXGuide != null) bestXGuide!,
    if (bestYGuide != null) bestYGuide!,
  ];
  final delta = Offset(bestDx, bestDy);
  return SmartSnapResult(
    rectPt: movingPt.shift(delta),
    snapDeltaPt: delta,
    guides: guides,
  );
}

/// Calque non imprimable affichant les délimitations normalisées d'une page PDF :
/// marges gauche/droite/haut/bas, zone utile, bande d'en-tête et bande de pied de page.
class PageMarginsGuideLayer extends StatelessWidget {
  const PageMarginsGuideLayer({
    super.key,
    required this.margins,
    required this.pxPerPt,
    required this.hasHeaderFooter,
  });

  final PageMarginSettings margins;
  final double pxPerPt;
  final bool hasHeaderFooter;

  @override
  Widget build(BuildContext context) {
    return IgnorePointer(
      child: CustomPaint(
        painter: _PageMarginsPainter(
          margins: margins,
          pxPerPt: pxPerPt,
          hasHeaderFooter: hasHeaderFooter,
        ),
      ),
    );
  }
}

class _PageMarginsPainter extends CustomPainter {
  const _PageMarginsPainter({
    required this.margins,
    required this.pxPerPt,
    required this.hasHeaderFooter,
  });

  final PageMarginSettings margins;
  final double pxPerPt;
  final bool hasHeaderFooter;

  void _drawDashedLine(Canvas canvas, Offset a, Offset b, Paint paint) {
    const dash = 5.0;
    const gap = 4.0;
    final delta = b - a;
    final len = delta.distance;
    if (len < 1) return;
    final dir = delta / len;
    var t = 0.0;
    while (t < len) {
      final end = math.min(len, t + dash);
      canvas.drawLine(a + dir * t, a + dir * end, paint);
      t += dash + gap;
    }
  }

  void _drawTag(Canvas canvas, String text, Offset pos, Color color) {
    final tp = TextPainter(
      text: TextSpan(
        text: text,
        style: TextStyle(fontSize: 9.5, fontWeight: FontWeight.w600, color: color),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    tp.paint(canvas, pos);
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width < 28 || size.height < 28) return;
    final left = (margins.leftPt * pxPerPt).clamp(8.0, size.width * 0.42);
    final right = (size.width - margins.rightPt * pxPerPt).clamp(size.width * 0.58, size.width - 8.0);
    final top = (margins.topPt * pxPerPt).clamp(10.0, size.height * 0.42);
    final bottom = (size.height - margins.bottomPt * pxPerPt).clamp(size.height * 0.58, size.height - 10.0);

    // Légère teinte sur les bandes En-tête et Pied de page
    final bandPaint = Paint()..color = const Color(0xFF2563EB).withValues(alpha: 0.035);
    canvas.drawRect(Rect.fromLTRB(0, 0, size.width, top), bandPaint);
    canvas.drawRect(Rect.fromLTRB(0, bottom, size.width, size.height), bandPaint);

    // Lignes pointillées des délimitations PDF
    final guidePaint = Paint()
      ..color = const Color(0xFF2563EB).withValues(alpha: 0.34)
      ..strokeWidth = 1.0;

    // Cadre de zone utile
    _drawDashedLine(canvas, Offset(left, 0), Offset(left, size.height), guidePaint);
    _drawDashedLine(canvas, Offset(right, 0), Offset(right, size.height), guidePaint);
    _drawDashedLine(canvas, Offset(0, top), Offset(size.width, top), guidePaint);
    _drawDashedLine(canvas, Offset(0, bottom), Offset(size.width, bottom), guidePaint);

    // Petits repères discrets En-tête / Pied de page
    if (size.width > 260) {
      final tagColor = const Color(0xFF2563EB).withValues(alpha: 0.55);
      _drawTag(
        canvas,
        hasHeaderFooter ? 'En-tête (actif)' : 'En-tête · ${margins.topMm.round()} mm',
        Offset(left + 4, math.max(2.0, top - 14.0)),
        tagColor,
      );
      _drawTag(
        canvas,
        hasHeaderFooter ? 'Pied de page (actif)' : 'Pied de page · ${margins.bottomMm.round()} mm',
        Offset(left + 4, math.min(size.height - 13.0, bottom + 3.0)),
        tagColor,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _PageMarginsPainter old) =>
      old.margins != margins || old.pxPerPt != pxPerPt || old.hasHeaderFooter != hasHeaderFooter;
}

/// Calque affichant en temps réel les lignes d'alignement magnétique pendant un déplacement.
class SmartGuidesOverlay extends StatelessWidget {
  const SmartGuidesOverlay({
    super.key,
    required this.guides,
    required this.pxPerPt,
  });

  final List<SmartGuideLine> guides;
  final double pxPerPt;

  @override
  Widget build(BuildContext context) {
    if (guides.isEmpty) return const SizedBox.shrink();
    return IgnorePointer(
      child: CustomPaint(
        painter: _SmartGuidesPainter(guides: guides, pxPerPt: pxPerPt),
      ),
    );
  }
}

class _SmartGuidesPainter extends CustomPainter {
  const _SmartGuidesPainter({required this.guides, required this.pxPerPt});

  final List<SmartGuideLine> guides;
  final double pxPerPt;

  Color _colorOf(SmartGuideKind k) => switch (k) {
        SmartGuideKind.center => const Color(0xFFE11D48), // Rose-rouge net pour le centrage
        SmartGuideKind.margin => const Color(0xFF2563EB), // Bleu pour les marges PDF
        SmartGuideKind.sibling => const Color(0xFF0D9488), // Sarcelle pour l'alignement entre objets
      };

  @override
  void paint(Canvas canvas, Size size) {
    for (final g in guides) {
      final color = _colorOf(g.kind);
      final paint = Paint()
        ..color = color
        ..strokeWidth = g.kind == SmartGuideKind.center ? 1.4 : 1.1;

      if (g.isVertical) {
        final x = g.positionPt * pxPerPt;
        canvas.drawLine(Offset(x, g.startPt * pxPerPt), Offset(x, g.endPt * pxPerPt), paint);
        if (g.label != null) {
          _drawBadge(canvas, g.label!, Offset(x + 5, 10), color, size.width, flipLeftX: x - 5);
        }
      } else {
        final y = g.positionPt * pxPerPt;
        canvas.drawLine(Offset(g.startPt * pxPerPt, y), Offset(g.endPt * pxPerPt, y), paint);
        if (g.label != null) {
          _drawBadge(canvas, g.label!, Offset(10, math.max(4, y - 18)), color, size.width);
        }
      }
    }
  }

  void _drawBadge(Canvas canvas, String text, Offset pos, Color color, double maxWidth, {double? flipLeftX}) {
    final tp = TextPainter(
      text: TextSpan(
        text: text,
        style: const TextStyle(fontSize: 10, fontWeight: FontWeight.w700, color: Colors.white),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    final badgeW = tp.width + 8;
    final dx = (pos.dx + badgeW + 2 > maxWidth && flipLeftX != null)
        ? math.max(4.0, flipLeftX - badgeW)
        : pos.dx.clamp(4.0, math.max(4.0, maxWidth - badgeW - 4.0)).toDouble();
    final r = RRect.fromRectAndRadius(
      Rect.fromLTWH(dx, pos.dy, badgeW, tp.height + 4),
      const Radius.circular(4),
    );
    canvas.drawRRect(r, Paint()..color = color);
    tp.paint(canvas, Offset(dx + 4, pos.dy + 2));
  }

  @override
  bool shouldRepaint(covariant _SmartGuidesPainter old) => old.guides != guides || old.pxPerPt != pxPerPt;
}
