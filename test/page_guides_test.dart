import 'dart:ui';

import 'package:dawal_pdf/ui/page_guides_layer.dart';
import 'package:dawal_pdf/ui/studio_models.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('PageMarginSettings', () {
    test('presets convert millimeters to PDF points accurately', () {
      final std = PageMarginSettings.standard();
      expect(std.preset, PageMarginPreset.standard);
      expect(std.topMm, 20.0);
      expect(std.topPt, closeTo(56.69, 0.05));

      final word = PageMarginSettings.fromPreset(PageMarginPreset.wordNormal);
      expect(word.leftPt, closeTo(70.87, 0.05));

      final narrow = PageMarginSettings.fromPreset(PageMarginPreset.narrow);
      expect(narrow.topPt, closeTo(36.0, 0.05));

      final clamped = std.copyWith(preset: PageMarginPreset.custom, topMm: 120, leftMm: 1);
      expect(clamped.topMm, 60.0);
      expect(clamped.leftMm, 5.0);
    });
  });

  group('computeMagneticSnap', () {
    const pageW = 595.28;
    const pageH = 841.89;
    final margins = PageMarginSettings.standard();

    test('snaps horizontally and vertically to exact page center', () {
      // Box width 100, height 40 placed 2 pt off horizontal center and 3 pt off vertical center
      final moving = Rect.fromLTWH(pageW / 2 - 50 + 2.0, pageH / 2 - 20 - 3.0, 100, 40);
      final res = computeMagneticSnap(
        movingPt: moving,
        pageWidthPt: pageW,
        pageHeightPt: pageH,
        margins: margins,
      );
      expect(res.rectPt.center.dx, closeTo(pageW / 2, 0.001));
      expect(res.rectPt.center.dy, closeTo(pageH / 2, 0.001));
      expect(res.guides.length, 2);
      expect(res.guides.any((g) => g.isVertical && g.kind == SmartGuideKind.center && g.label == 'Centre'), isTrue);
      expect(res.guides.any((g) => !g.isVertical && g.kind == SmartGuideKind.center && g.label == 'Milieu'), isTrue);
    });

    test('snaps cleanly to left and top PDF margins', () {
      final moving = Rect.fromLTWH(margins.leftPt + 3.0, margins.topPt - 2.5, 140, 30);
      final res = computeMagneticSnap(
        movingPt: moving,
        pageWidthPt: pageW,
        pageHeightPt: pageH,
        margins: margins,
      );
      expect(res.rectPt.left, closeTo(margins.leftPt, 0.001));
      expect(res.rectPt.top, closeTo(margins.topPt, 0.001));
      expect(res.guides.where((g) => g.kind == SmartGuideKind.margin).length, 2);
    });

    test('snaps to sibling element edges and centers', () {
      const sibling = Rect.fromLTWH(120, 200, 180, 40);
      const moving = Rect.fromLTWH(123, 300, 120, 30);
      final res = computeMagneticSnap(
        movingPt: moving,
        pageWidthPt: pageW,
        pageHeightPt: pageH,
        margins: margins,
        siblingRectsPt: const [sibling],
      );
      expect(res.rectPt.left, closeTo(120.0, 0.001));
      expect(res.guides.any((g) => g.isVertical && g.kind == SmartGuideKind.sibling), isTrue);
    });

    test('does not snap when disabled (Alt held) or outside threshold', () {
      final nearCenter = Rect.fromLTWH(pageW / 2 - 50 + 2.0, 150, 100, 30);
      final disabled = computeMagneticSnap(
        movingPt: nearCenter,
        pageWidthPt: pageW,
        pageHeightPt: pageH,
        margins: margins,
        enabled: false,
      );
      expect(disabled.rectPt, nearCenter);
      expect(disabled.guides, isEmpty);

      final farFromAll = Rect.fromLTWH(140, 210, 80, 30);
      final noSnap = computeMagneticSnap(
        movingPt: farFromAll,
        pageWidthPt: pageW,
        pageHeightPt: pageH,
        margins: margins,
      );
      expect(noSnap.rectPt, farFromAll);
      expect(noSnap.guides, isEmpty);
    });
  });
}
