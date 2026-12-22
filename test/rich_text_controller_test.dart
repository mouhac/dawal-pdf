import 'package:dawal_pdf/app/theme.dart';
import 'package:dawal_pdf/src/rust/api/document.dart';
import 'package:dawal_pdf/ui/edit_layer.dart';
import 'package:dawal_pdf/ui/page_guides_layer.dart';
import 'package:dawal_pdf/ui/rich_text_controller.dart';
import 'package:dawal_pdf/ui/studio_layer.dart';
import 'package:dawal_pdf/ui/studio_models.dart';
import 'package:dawal_pdf/ui/studio_panel.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

RichSpanStyle _baseStyle({
  String fontFamily = 'Arial',
  double fontSize = 14.0,
  bool bold = false,
  bool italic = false,
  bool underline = false,
  bool strikethrough = false,
  int color = 0x111827,
  int? backgroundColor,
  double charSpacing = 0.0,
}) =>
    RichSpanStyle(
      fontFamily: fontFamily,
      fontSize: fontSize,
      bold: bold,
      italic: italic,
      underline: underline,
      strikethrough: strikethrough,
      color: color,
      backgroundColor: backgroundColor,
      charSpacing: charSpacing,
    );

void main() {
  // =========================================================================
  // T068 - T090 : RichSpanTextController (formatage partiel, édition, listes)
  // =========================================================================

  group('RichSpanTextController — formatage partiel dans un paragraphe', () {
    test('T068: changer la couleur sur 1 mot sélectionné ne modifie QUE ce mot', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Bonjour monde entier',
      );
      ctrl.selection = const TextSelection(baseOffset: 8, extentOffset: 13); // "monde"
      final changed = ctrl.applyStyle((s) => s.copyWith(color: 0xDC2626), applyToAllWhenCollapsed: true);
      expect(changed, isTrue);
      expect(ctrl.spans.length, 3);
      expect(ctrl.spans[0].text, 'Bonjour ');
      expect(ctrl.spans[0].style.color, 0x111827);
      expect(ctrl.spans[1].text, 'monde');
      expect(ctrl.spans[1].style.color, 0xDC2626);
      expect(ctrl.spans[2].text, ' entier');
      expect(ctrl.spans[2].style.color, 0x111827);
      ctrl.dispose();
    });

    test('T069: souligner 1 mot sélectionné ne souligne PAS tout le paragraphe', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Texte normal important ici',
      );
      ctrl.selection = const TextSelection(baseOffset: 13, extentOffset: 22); // "important"
      ctrl.applyStyle((s) => s.copyWith(underline: true), applyToAllWhenCollapsed: true);
      expect(ctrl.spans.length, 3);
      expect(ctrl.spans[0].style.underline, isFalse);
      expect(ctrl.spans[1].text, 'important');
      expect(ctrl.spans[1].style.underline, isTrue);
      expect(ctrl.spans[2].style.underline, isFalse);
      ctrl.dispose();
    });

    test('T070: changer la police + taille + gras + italique + barré sur une sélection inversée', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Debut Milieu Fin',
      );
      // Sélection inversée (base > extent)
      ctrl.selection = const TextSelection(baseOffset: 12, extentOffset: 6);
      ctrl.applyStyle((s) => s.copyWith(fontFamily: 'Times New Roman'), applyToAllWhenCollapsed: true);
      ctrl.applyStyle((s) => s.copyWith(fontSize: 20.0), applyToAllWhenCollapsed: true);
      ctrl.applyStyle((s) => s.copyWith(bold: true), applyToAllWhenCollapsed: true);
      ctrl.applyStyle((s) => s.copyWith(italic: true), applyToAllWhenCollapsed: true);
      ctrl.applyStyle((s) => s.copyWith(strikethrough: true), applyToAllWhenCollapsed: true);

      expect(ctrl.spans.length, 3);
      expect(ctrl.spans[0].style.fontFamily, 'Arial');
      expect(ctrl.spans[0].style.fontSize, 14.0);
      expect(ctrl.spans[1].text, 'Milieu');
      expect(ctrl.spans[1].style.fontFamily, 'Times New Roman');
      expect(ctrl.spans[1].style.fontSize, 20.0);
      expect(ctrl.spans[1].style.bold, isTrue);
      expect(ctrl.spans[1].style.italic, isTrue);
      expect(ctrl.spans[1].style.strikethrough, isTrue);
      expect(ctrl.spans[2].style.bold, isFalse);
      ctrl.dispose();
    });

    test('T071: surlignage partiel (backgroundColor) sur quelques mots + retrait propre', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Alpha Beta Gamma',
      );
      ctrl.selection = const TextSelection(baseOffset: 6, extentOffset: 10);
      ctrl.applyStyle((s) => s.copyWith(backgroundColor: 0xFFE63B), applyToAllWhenCollapsed: false);
      expect(ctrl.spans.length, 3);
      expect(ctrl.spans[0].style.backgroundColor, isNull);
      expect(ctrl.spans[1].style.backgroundColor, 0xFFE63B);
      expect(ctrl.spans[2].style.backgroundColor, isNull);
      // Retrait du surlignage -> refusionne en 1 seul span!
      ctrl.applyStyle((s) => s.copyWith(clearBackgroundColor: true), applyToAllWhenCollapsed: false);
      expect(ctrl.spans.length, 1);
      expect(ctrl.spans[0].style.backgroundColor, isNull);
      ctrl.dispose();
    });

    test('T072: changer couleur sur sélection couvrant 2 styles différents conserve les autres propriétés', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Gras ', style: _baseStyle(bold: true)),
          RichSpanRun(text: 'Italique', style: _baseStyle(italic: true, fontFamily: 'Times New Roman')),
        ],
      );
      ctrl.selection = const TextSelection(baseOffset: 0, extentOffset: 13);
      ctrl.applyStyle((s) => s.copyWith(color: 0x2563EB), applyToAllWhenCollapsed: true);
      expect(ctrl.spans.length, 2);
      expect(ctrl.spans[0].style.bold, isTrue);
      expect(ctrl.spans[0].style.italic, isFalse);
      expect(ctrl.spans[0].style.color, 0x2563EB);
      expect(ctrl.spans[1].style.italic, isTrue);
      expect(ctrl.spans[1].style.fontFamily, 'Times New Roman');
      expect(ctrl.spans[1].style.color, 0x2563EB);
      ctrl.dispose();
    });

    test('T073: curseur replié en mode nouveau texte change uniquement les prochains caractères tapés', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Noir ',
      );
      ctrl.selection = const TextSelection.collapsed(offset: 5);
      ctrl.applyStyle((s) => s.copyWith(color: 0xDC2626, bold: true), applyToAllWhenCollapsed: false);
      expect(ctrl.spans.length, 1);
      expect(ctrl.spans[0].style.color, 0x111827);
      // Simule la frappe de "Rouge"
      ctrl.value = const TextEditingValue(text: 'Noir Rouge', selection: TextSelection.collapsed(offset: 10));
      expect(ctrl.spans.length, 2);
      expect(ctrl.spans[0].text, 'Noir ');
      expect(ctrl.spans[0].style.color, 0x111827);
      expect(ctrl.spans[1].text, 'Rouge');
      expect(ctrl.spans[1].style.color, 0xDC2626);
      expect(ctrl.spans[1].style.bold, isTrue);
      ctrl.dispose();
    });

    test('T074: Backspace dans un fragment ne touche pas le style des fragments voisins', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'ABC ', style: _baseStyle(color: 0x111827)),
          RichSpanRun(text: 'DEF', style: _baseStyle(color: 0xDC2626, bold: true)),
          RichSpanRun(text: ' GHI', style: _baseStyle(color: 0x2563EB)),
        ],
      );
      // Backspace sur 'F' (offset 7 -> 6)
      ctrl.selection = const TextSelection.collapsed(offset: 7);
      ctrl.value = const TextEditingValue(text: 'ABC DE GHI', selection: TextSelection.collapsed(offset: 6));
      expect(ctrl.spans.length, 3);
      expect(ctrl.spans[0].text, 'ABC ');
      expect(ctrl.spans[1].text, 'DE');
      expect(ctrl.spans[1].style.color, 0xDC2626);
      expect(ctrl.spans[2].text, ' GHI');
      expect(ctrl.spans[2].style.color, 0x2563EB);
      ctrl.dispose();
    });

    test('T075: Backspace sur caractères identiques ("aaa" noir + "aaa" rouge) supprime le bon fragment', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'aaa', style: _baseStyle(color: 0x111827)),
          RichSpanRun(text: 'aaa', style: _baseStyle(color: 0xDC2626)),
        ],
      );
      // Curseur à la fin du rouge (offset 6) -> Backspace supprime 1 'a' rouge
      ctrl.selection = const TextSelection.collapsed(offset: 6);
      ctrl.value = const TextEditingValue(text: 'aaaaa', selection: TextSelection.collapsed(offset: 5));
      expect(ctrl.spans.length, 2);
      expect(ctrl.spans[0].text, 'aaa');
      expect(ctrl.spans[0].style.color, 0x111827);
      expect(ctrl.spans[1].text, 'aa');
      expect(ctrl.spans[1].style.color, 0xDC2626);
      ctrl.dispose();
    });

    test('T076: suppression couvrant 3 fragments préserve les bornes gauche et droite', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Bonjour ', style: _baseStyle(color: 0x111827)),
          RichSpanRun(text: 'le beau ', style: _baseStyle(color: 0xDC2626)),
          RichSpanRun(text: 'monde', style: _baseStyle(color: 0x16A34A)),
        ],
      );
      // Sélectionne "our le beau mo" (4..18) et supprime
      ctrl.selection = const TextSelection(baseOffset: 4, extentOffset: 18);
      ctrl.value = const TextEditingValue(text: 'Bonjnde', selection: TextSelection.collapsed(offset: 4));
      expect(ctrl.spans.length, 2);
      expect(ctrl.spans[0].text, 'Bonj');
      expect(ctrl.spans[0].style.color, 0x111827);
      expect(ctrl.spans[1].text, 'nde');
      expect(ctrl.spans[1].style.color, 0x16A34A);
      ctrl.dispose();
    });

    test('T077: copier-coller interne riche (sliceRange + pasteRichSpans) conserve tous les styles', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Un ', style: _baseStyle(color: 0x111827)),
          RichSpanRun(text: 'Deux', style: _baseStyle(color: 0xDC2626, bold: true)),
          RichSpanRun(text: ' Trois', style: _baseStyle(color: 0x2563EB, underline: true)),
        ],
      );
      final sliced = ctrl.sliceRange(3, 13); // "Deux Trois"
      DawalRichClipboard.storeSelection('Deux Trois', sliced);
      ctrl.selection = TextSelection.collapsed(offset: ctrl.text.length);
      ctrl.pasteRichSpans([RichSpanRun(text: ' | ', style: _baseStyle()), ...DawalRichClipboard.spans!]);
      expect(ctrl.text, 'Un Deux Trois | Deux Trois');
      expect(ctrl.spans.where((s) => s.text == 'Deux' && s.style.color == 0xDC2626).length, 2);
      expect(ctrl.spans.where((s) => s.text.contains('Trois') && s.style.underline).length, 2);
      ctrl.dispose();
    });

    test('T078: applyListTransform (puces & numéros) préserve les styles partiels de chaque ligne', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Ligne ', style: _baseStyle()),
          RichSpanRun(text: 'rouge', style: _baseStyle(color: 0xDC2626, bold: true)),
          RichSpanRun(text: '\nSeconde ', style: _baseStyle()),
          RichSpanRun(text: 'bleue', style: _baseStyle(color: 0x2563EB, underline: true)),
        ],
      );
      ctrl.applyListTransform((raw) => applyListFormatting(raw, bullet: true, numbered: false));
      expect(ctrl.text, '• Ligne rouge\n• Seconde bleue');
      expect(ctrl.spans.any((s) => s.text == 'rouge' && s.style.color == 0xDC2626 && s.style.bold), isTrue);
      expect(ctrl.spans.any((s) => s.text == 'bleue' && s.style.color == 0x2563EB && s.style.underline), isTrue);
      // Retrait des puces
      ctrl.applyListTransform((raw) => applyListFormatting(raw, bullet: false, numbered: false, stripIfOff: true));
      expect(ctrl.text, 'Ligne rouge\nSeconde bleue');
      expect(ctrl.spans.any((s) => s.text == 'rouge' && s.style.color == 0xDC2626), isTrue);
      ctrl.dispose();
    });

    test('T079: aller-retour toDtoSpans <-> RichSpanTextController.fromBlock sans aucune perte', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.5,
        lineHeight: 1.4,
        initialSpans: [
          RichSpanRun(text: 'Normal ', style: _baseStyle()),
          RichSpanRun(
            text: 'Accent',
            style: _baseStyle(
              fontFamily: 'Georgia',
              fontSize: 18.0,
              bold: true,
              italic: true,
              underline: true,
              color: 0x7C3AED,
              backgroundColor: 0xFEF08A,
              charSpacing: 1.0,
            ),
          ),
        ],
      );
      final dtos = ctrl.toDtoSpans();
      final block = TextBlockDto(
        page: 0,
        index: 0,
        text: ctrl.text,
        rect: const TextRectDto(x: 50, y: 50, width: 300, height: 40),
        lineCount: 1,
        leading: 20,
        fontSize: 14,
        fontName: 'Arial',
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        family: 0,
        color: 0x111827,
        backgroundColor: null,
        align: TextAlignDto.left,
        lineSpacing: 1.4,
        charSpacing: 0,
        isDawalBox: true,
        angle: 0,
        spans: dtos,
      );
      final restored = RichSpanTextController.fromBlock(block, pxPerPt: 1.5, lineHeight: 1.4);
      expect(restored.text, ctrl.text);
      expect(restored.spans, ctrl.spans);
      ctrl.dispose();
      restored.dispose();
    });

    test('T080: activeStyle reflète exactement le style sous le curseur ou la sélection', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Noir ', style: _baseStyle(color: 0x111827)),
          RichSpanRun(text: 'Rouge', style: _baseStyle(color: 0xDC2626, bold: true)),
        ],
      );
      ctrl.selection = const TextSelection.collapsed(offset: 2);
      expect(ctrl.activeStyle.color, 0x111827);
      expect(ctrl.activeStyle.bold, isFalse);
      ctrl.selection = const TextSelection.collapsed(offset: 8);
      expect(ctrl.activeStyle.color, 0xDC2626);
      expect(ctrl.activeStyle.bold, isTrue);
      ctrl.selection = const TextSelection(baseOffset: 5, extentOffset: 10);
      expect(ctrl.selectedLength, 5);
      expect(ctrl.activeStyle.color, 0xDC2626);
      ctrl.dispose();
    });

    test('T081: ListAutoContinueFormatter continue puces, numéros et sort sur ligne vide', () {
      const fmtBullet = ListAutoContinueFormatter(bullet: true, numbered: false);
      final r1 = fmtBullet.formatEditUpdate(
        const TextEditingValue(text: '• Premier', selection: TextSelection.collapsed(offset: 9)),
        const TextEditingValue(text: '• Premier\n', selection: TextSelection.collapsed(offset: 10)),
      );
      expect(r1.text, '• Premier\n• ');
      // Entrée sur puce vide -> termine la liste
      final r2 = fmtBullet.formatEditUpdate(
        const TextEditingValue(text: '• Premier\n• ', selection: TextSelection.collapsed(offset: 12)),
        const TextEditingValue(text: '• Premier\n• \n', selection: TextSelection.collapsed(offset: 13)),
      );
      expect(r2.text, '• Premier\n');

      const fmtNum = ListAutoContinueFormatter(bullet: false, numbered: true);
      final r3 = fmtNum.formatEditUpdate(
        const TextEditingValue(text: '1. Un', selection: TextSelection.collapsed(offset: 5)),
        const TextEditingValue(text: '1. Un\n', selection: TextSelection.collapsed(offset: 6)),
      );
      expect(r3.text, '1. Un\n2. ');
    });

    test('T082: vider totalement le texte ne crashe pas et conserve _typingStyle', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(color: 0xDC2626, bold: true),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Salut',
      );
      ctrl.value = const TextEditingValue(text: '', selection: TextSelection.collapsed(offset: 0));
      expect(ctrl.spans, isEmpty);
      expect(ctrl.activeStyle.color, 0xDC2626);
      ctrl.value = const TextEditingValue(text: 'Nouveau', selection: TextSelection.collapsed(offset: 7));
      expect(ctrl.spans.length, 1);
      expect(ctrl.spans.first.style.color, 0xDC2626);
      ctrl.dispose();
    });
  });

  // =========================================================================
  // T091 - T100 : Widget Tests réels (TextField, UndoHistory, StudioEditPanel, Guides)
  // =========================================================================

  group('Widget tests réels — éditeur de texte, panneau et guides', () {
    testWidgets('T091: buildTextSpan WYSIWYG rend 3 styles distincts dans un vrai TextField', (tester) async {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Bonjour monde libre',
      );
      final undo = UndoHistoryController();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: DefaultTextHeightBehavior(
              textHeightBehavior: dawalTextHeightBehavior,
              child: TextField(
                controller: ctrl,
                undoController: undo,
                maxLines: null,
                strutStyle: StrutStyle.disabled,
              ),
            ),
          ),
        ),
      );
      ctrl.selection = const TextSelection(baseOffset: 8, extentOffset: 13);
      ctrl.applyStyle((s) => s.copyWith(color: 0xDC2626, underline: true), applyToAllWhenCollapsed: true);
      await tester.pump();

      final span = ctrl.buildTextSpan(context: tester.element(find.byType(TextField)), withComposing: false);
      expect(span.children, hasLength(3));
      final s0 = span.children![0] as TextSpan;
      final s1 = span.children![1] as TextSpan;
      final s2 = span.children![2] as TextSpan;
      expect(s0.style?.color, const Color(0xFF111827));
      expect(s1.style?.color, const Color(0xFFDC2626));
      expect(s1.style?.decoration, TextDecoration.underline);
      expect(s2.style?.color, const Color(0xFF111827));
      ctrl.dispose();
      undo.dispose();
    });

    testWidgets('T092: Ctrl+Z sur un bloc fraîchement ouvert avec UndoHistoryController neuf NE vide JAMAIS le texte', (tester) async {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Texte existant intact',
      );
      final undo = UndoHistoryController();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: TextField(controller: ctrl, undoController: undo, autofocus: true, maxLines: null),
          ),
        ),
      );
      await tester.pump();
      expect(undo.value.canUndo, isFalse);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyZ);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      expect(ctrl.text, 'Texte existant intact');
      ctrl.dispose();
      undo.dispose();
    });

    testWidgets('T093: StudioEditPanel affiche le badge "Sélection (N car.)" et émet des TextFormatAction précises', (tester) async {
      final studio = StudioState();
      final actions = <TextFormatAction>[];
      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: StudioEditPanel(
              studio: studio,
              fonts: const ['Arial', 'Times New Roman', 'Courier New'],
              pageCount: 2,
              currentPage: 0,
              busy: false,
              hasSelectedTextBlock: true,
              selectedTextCharCount: 7,
              hasSelectedTable: false,
              hasHeaderFooter: false,
              onChanged: () {},
              onFormatAction: actions.add,
              onClose: () {},
              onOpenNewTableBuilder: () {},
              onEditSelectedTable: () {},
              onOpenHeaderFooter: () {},
              onOpenSignatureStudio: () {},
              onPickImageToPlace: () {},
              onRotatePage: (_) {},
              onAddBlankPage: (_, _) {},
              onAddImagePage: () {},
              onDeleteCurrentPage: () {},
              onOpenOrganize: null,
            ),
          ),
        ),
      );
      expect(find.text('Sélection (7 car.)'), findsOneWidget);
      await tester.tap(find.text('B'));
      await tester.pump();
      expect(actions.last, isA<SetBoldAction>());
      expect((actions.last as SetBoldAction).value, isTrue);

      await tester.tap(find.text('U'));
      await tester.pump();
      expect(actions.last, isA<SetUnderlineAction>());
      expect((actions.last as SetUnderlineAction).value, isTrue);

      await tester.tap(find.text('A+'));
      await tester.pump();
      expect(actions.last, isA<SetFontSizeAction>());
    });

    testWidgets('T094: PageMarginsGuideLayer et SmartGuidesOverlay résistent aux pages minuscules et bords droits', (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.light),
          home: Scaffold(
            body: SingleChildScrollView(
              child: Column(
                children: [
                  SizedBox(
                    width: 16,
                    height: 16,
                    child: PageMarginsGuideLayer(
                      margins: PageMarginSettings.standard(),
                      pxPerPt: 1.0,
                      hasHeaderFooter: true,
                    ),
                  ),
                  SizedBox(
                    width: 600,
                    height: 800,
                    child: Stack(
                      children: [
                        PageMarginsGuideLayer(
                          margins: PageMarginSettings.standard(),
                          pxPerPt: 1.0,
                          hasHeaderFooter: true,
                        ),
                        const SmartGuidesOverlay(
                          pxPerPt: 1.0,
                          guides: [
                            SmartGuideLine(isVertical: true, positionPt: 590.0, startPt: 0.0, endPt: 800.0, kind: SmartGuideKind.margin, label: 'Marge D'),
                            SmartGuideLine(isVertical: true, positionPt: 300.0, startPt: 0.0, endPt: 800.0, kind: SmartGuideKind.center, label: 'Centre'),
                            SmartGuideLine(isVertical: false, positionPt: 400.0, startPt: 0.0, endPt: 600.0, kind: SmartGuideKind.center, label: 'Milieu'),
                          ],
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pump();
      expect(tester.takeException(), isNull);
    });

    TextBlockDto sampleBlock({
      required String text,
      bool isDawalBox = true,
      List<RichTextSpanDto> spans = const [],
    }) =>
        TextBlockDto(
          page: 0,
          index: 0,
          text: text,
          rect: const TextRectDto(x: 60, y: 80, width: 220, height: 24),
          fontName: 'Arial',
          family: 0,
          fontSize: 14,
          leading: 18,
          lineCount: 1,
          bold: false,
          italic: false,
          underline: false,
          strikethrough: false,
          color: 0x111827,
          backgroundColor: null,
          align: TextAlignDto.left,
          lineSpacing: 1.32,
          charSpacing: 0.0,
          angle: 0.0,
          isDawalBox: isDawalBox,
          spans: spans,
        );

    testWidgets('T095: TextEditLayer ouvre un bloc simple (spans=[]) sans le vider et no-op ne touche rien', (tester) async {
      final studio = StudioState();
      var commits = 0;
      var restyles = 0;
      var deletes = 0;
      final block = sampleBlock(text: 'Bonjour Dawal', isDawalBox: true, spans: const []);

      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: SizedBox(
              width: 600,
              height: 800,
              child: TextEditLayer(
                initialBlocks: [block],
                page: 0,
                pageWidthPt: 595,
                pageHeightPt: 842,
                pxPerPt: 1.0,
                revision: 0,
                studio: studio,
                onCommit: (_, _, {maxWidthPt, dxPt}) async {
                  commits++;
                  return true;
                },
                onRestyle: (_, _) async => restyles++,
                onDuplicate: (_, _) async {},
                onMove: (_, _, _) async {},
                onDelete: (_) async => deletes++,
                onSelectionChanged: (_, _) {},
              ),
            ),
          ),
        ),
      );
      await tester.pump();

      // Clic au centre du bloc (60..280, 80..104)
      await tester.tapAt(const Offset(120, 92));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      final tf = tester.widget<TextField>(find.byType(TextField));
      expect(tf.controller!.text, 'Bonjour Dawal');
      expect(tf.controller!.selection.baseOffset, 13);

      // Clic à l'extérieur sans rien changer : no-op strict !
      await tester.tapAt(const Offset(500, 500));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(commits, 0);
      expect(restyles, 0);
      expect(deletes, 0);
    });

    testWidgets('T096: TextEditLayer + StudioEditPanel formatage partiel sur sélection SANS setState-during-build et garde le focus', (tester) async {
      final studio = StudioState();
      final block = sampleBlock(text: 'Bonjour Dawal PDF', isDawalBox: true, spans: const []);
      RichTextBoxDto? restyledSpec;
      var rev = 0;
      TextFormatCommand? cmd;
      int selectedChars = 0;
      bool hasSelBlock = false;
      late StateSetter outerSetState;

      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) {
                outerSetState = setState;
                return Row(
                  children: [
                    StudioEditPanel(
                      studio: studio,
                      fonts: const ['Arial', 'Times New Roman'],
                      pageCount: 1,
                      currentPage: 0,
                      busy: false,
                      hasSelectedTextBlock: hasSelBlock,
                      selectedTextCharCount: selectedChars,
                      hasSelectedTable: false,
                      hasHeaderFooter: false,
                      onChanged: () => setState(() {}),
                      onFormatAction: (action) => setState(() {
                        rev++;
                        cmd = TextFormatCommand(revision: rev, action: action);
                      }),
                      onClose: () {},
                      onOpenNewTableBuilder: () {},
                      onEditSelectedTable: () {},
                      onOpenHeaderFooter: () {},
                      onOpenSignatureStudio: () {},
                      onPickImageToPlace: () {},
                      onRotatePage: (_) {},
                      onAddBlankPage: (_, _) {},
                      onAddImagePage: () {},
                      onDeleteCurrentPage: () {},
                      onOpenOrganize: null,
                    ),
                    Expanded(
                      child: SizedBox(
                        width: 600,
                        height: 800,
                        child: TextEditLayer(
                          initialBlocks: [block],
                          page: 0,
                          pageWidthPt: 595,
                          pageHeightPt: 842,
                          pxPerPt: 1.0,
                          revision: 0,
                          studio: studio,
                          formatCommand: cmd,
                          onCommit: (_, _, {maxWidthPt, dxPt}) async => true,
                          onRestyle: (_, spec) async => restyledSpec = spec,
                          onDuplicate: (_, _) async {},
                          onMove: (_, _, _) async {},
                          onDelete: (_) async {},
                          onSelectionChanged: (b, _) => outerSetState(() => hasSelBlock = b != null),
                          onActiveStyleChanged: (style, count, bg, align, ls) => outerSetState(() {
                            studio.bold = style.bold;
                            selectedChars = count;
                          }),
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Ouvre le bloc dans la zone droite (StudioEditPanel fait 304 px de large)
      await tester.tapAt(const Offset(304 + 120, 92));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      final tf = tester.widget<TextField>(find.byType(TextField));
      final ctrl = tf.controller! as RichSpanTextController;
      // Sélectionne uniquement "Dawal" (8..13)
      ctrl.selection = const TextSelection(baseOffset: 8, extentOffset: 13);
      await tester.pumpAndSettle();
      expect(find.text('Sélection (5 car.)'), findsOneWidget);

      // Clique sur Gras (B) dans StudioEditPanel : AUCUNE exception setState-during-build !
      await tester.tap(find.text('B'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(ctrl.spans, hasLength(3));
      expect(ctrl.spans[0].style.bold, isFalse);
      expect(ctrl.spans[1].text, 'Dawal');
      expect(ctrl.spans[1].style.bold, isTrue);
      expect(ctrl.spans[2].style.bold, isFalse);
      expect(tf.focusNode!.hasFocus, isTrue);

      // Valide en cliquant sur la zone vide de la page
      await tester.tapAt(const Offset(304 + 450, 500));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(restyledSpec, isNotNull);
      expect(restyledSpec!.spans, hasLength(3));
      expect(restyledSpec!.spans[1].bold, isTrue);
      expect(restyledSpec!.spans[0].bold, isFalse);
    });

    testWidgets('T097: Bloc natif PDF (isDawalBox=false) modifié en texte seul appelle onCommit (et NON onRestyle)', (tester) async {
      final studio = StudioState();
      final nativeBlock = sampleBlock(text: 'Contrat initial', isDawalBox: false, spans: const []);
      String? committedText;
      var restyles = 0;

      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: SizedBox(
              width: 600,
              height: 800,
              child: TextEditLayer(
                initialBlocks: [nativeBlock],
                page: 0,
                pageWidthPt: 595,
                pageHeightPt: 842,
                pxPerPt: 1.0,
                revision: 0,
                studio: studio,
                onCommit: (_, text, {maxWidthPt, dxPt}) async {
                  committedText = text;
                  return true;
                },
                onRestyle: (_, _) async => restyles++,
                onDuplicate: (_, _) async {},
                onMove: (_, _, _) async {},
                onDelete: (_) async {},
                onSelectionChanged: (_, _) {},
              ),
            ),
          ),
        ),
      );
      await tester.pump();
      await tester.tapAt(const Offset(120, 92));
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), 'Contrat final');
      await tester.pump();
      await tester.tapAt(const Offset(500, 500));
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);
      expect(committedText, 'Contrat final');
      expect(restyles, 0);
    });

    testWidgets('T098: Changement d outil (enabled=false) valide proprement le texte en cours sans perte', (tester) async {
      final studio = StudioState();
      final block = sampleBlock(text: 'Texte avant', isDawalBox: false, spans: const []);
      String? committedText;
      var enabled = true;
      late StateSetter outerSetState;

      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) {
                outerSetState = setState;
                return SizedBox(
                  width: 600,
                  height: 800,
                  child: TextEditLayer(
                    initialBlocks: [block],
                    enabled: enabled,
                    page: 0,
                    pageWidthPt: 595,
                    pageHeightPt: 842,
                    pxPerPt: 1.0,
                    revision: 0,
                    studio: studio,
                    onCommit: (_, text, {maxWidthPt, dxPt}) async {
                      committedText = text;
                      return true;
                    },
                    onRestyle: (_, _) async {},
                    onDuplicate: (_, _) async {},
                    onMove: (_, _, _) async {},
                    onDelete: (_) async {},
                    onSelectionChanged: (_, _) {},
                  ),
                );
              },
            ),
          ),
        ),
      );
      await tester.pump();
      await tester.tapAt(const Offset(120, 92));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Texte sauvegarde');
      await tester.pump();

      outerSetState(() => enabled = false);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(committedText, 'Texte sauvegarde');
    });

    testWidgets('T099: StudioCanvasLayer (Créer un PDF) formate tout le bloc si curseur replié et valide au changement d outil sans crash', (tester) async {
      final studio = StudioState()..tool = StudioTool.addText;
      RichTextBoxDto? addedSpec;
      var rev = 0;
      TextFormatCommand? cmd;
      bool draftActive = false;
      late StateSetter outerSetState;

      await tester.pumpWidget(
        MaterialApp(
          theme: buildTheme(Brightness.dark),
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) {
                outerSetState = setState;
                return Row(
                  children: [
                    StudioEditPanel(
                      studio: studio,
                      fonts: const ['Arial'],
                      pageCount: 1,
                      currentPage: 0,
                      busy: false,
                      hasSelectedTextBlock: draftActive,
                      selectedTextCharCount: 0,
                      hasSelectedTable: false,
                      hasHeaderFooter: false,
                      onChanged: () => setState(() {}),
                      onFormatAction: (action) => setState(() {
                        rev++;
                        cmd = TextFormatCommand(revision: rev, action: action);
                      }),
                      onClose: () {},
                      onOpenNewTableBuilder: () {},
                      onEditSelectedTable: () {},
                      onOpenHeaderFooter: () {},
                      onOpenSignatureStudio: () {},
                      onPickImageToPlace: () {},
                      onRotatePage: (_) {},
                      onAddBlankPage: (_, _) {},
                      onAddImagePage: () {},
                      onDeleteCurrentPage: () {},
                      onOpenOrganize: null,
                    ),
                    Expanded(
                      child: SizedBox(
                        width: 600,
                        height: 800,
                        child: StudioCanvasLayer(
                          page: 0,
                          pageWidthPt: 595,
                          pageHeightPt: 842,
                          pxPerPt: 1.0,
                          revision: 0,
                          formatCommand: cmd,
                          activeTool: studio.tool,
                          studio: studio,
                          onAddTextBox: (spec) async => addedSpec = spec,
                          onAddShape: (_) async {},
                          onAddTable: (_) async {},
                          onPlaceSignature: (_, _, _) async {},
                          onPlaceImage: (_, _, _) async {},
                          onNeedTable: () {},
                          onNeedSignature: () {},
                          onNeedImage: () {},
                          onTextDraftActiveChanged: (active) => outerSetState(() => draftActive = active),
                          onActiveStyleChanged: (style, _, _, _, _) => outerSetState(() => studio.bold = style.bold),
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Clique sur la page pour ouvrir un nouveau bloc de texte
      await tester.tapAt(const Offset(304 + 120, 120));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Mon Titre');
      await tester.pumpAndSettle();
      expect(find.text('Bloc entier'), findsOneWidget);

      // Clique sur B (Gras) avec curseur replié : applique à tout le bloc sans setState-during-build !
      await tester.tap(find.text('B'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      // Bascule vers l'outil Rectangle : doit committer proprement en post-frame sans crash !
      outerSetState(() => studio.tool = StudioTool.rectangle);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(addedSpec, isNotNull);
      expect(addedSpec!.text, 'Mon Titre');
      expect(addedSpec!.bold, isTrue);
    });

    test('T100: DawalRichClipboard.storeSelection efface copiedBlock et deleteSelection (Ctrl+X) préserve les styles', () {
      const dummyBlock = RichTextBoxDto(
        page: 0,
        rect: TextRectDto(x: 40, y: 40, width: 450, height: 60),
        text: 'Ancien bloc jaune',
        fontFamily: 'Arial',
        fontSize: 16,
        bold: true,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x000000,
        backgroundColor: 0xFEF08A,
        align: TextAlignDto.center,
        lineSpacing: 2.0,
        charSpacing: 0.0,
        spans: [],
      );
      DawalRichClipboard.storeBlock(dummyBlock, [RichSpanRun(text: 'Ancien bloc jaune', style: _baseStyle())]);
      expect(DawalRichClipboard.copiedBlock, isNotNull);

      DawalRichClipboard.storeSelection('mots', [RichSpanRun(text: 'mots', style: _baseStyle(color: 0xDC2626))]);
      expect(DawalRichClipboard.copiedBlock, isNull);

      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialText: 'Alpha Beta Gamma',
      );
      ctrl.selection = const TextSelection(baseOffset: 6, extentOffset: 10);
      ctrl.applyStyle((s) => s.copyWith(color: 0xDC2626, bold: true), applyToAllWhenCollapsed: false);
      ctrl.selection = const TextSelection(baseOffset: 6, extentOffset: 11);
      ctrl.deleteSelection();
      expect(ctrl.text, 'Alpha Gamma');
      expect(ctrl.selection.baseOffset, 6);
      expect(ctrl.spans, hasLength(1));
      expect(ctrl.spans.first.style.color, 0x111827);
      ctrl.dispose();
    });

    test('T101: Remplacer un emoji par un autre (même high surrogate UTF-16) ne casse jamais les paires de substitution', () {
      final ctrl = RichSpanTextController(
        initialStyle: _baseStyle(),
        pxPerPt: 1.333,
        lineHeight: 1.32,
        initialSpans: [
          RichSpanRun(text: 'Salut ', style: _baseStyle()),
          RichSpanRun(text: '😁', style: _baseStyle(color: 0xDC2626)),
          RichSpanRun(text: ' fin', style: _baseStyle()),
        ],
      );
      // Remplace 😁 (\uD83D\uDE01) par 😂 (\uD83D\uDE02) — même high surrogate 0xD83D !
      ctrl.value = const TextEditingValue(
        text: 'Salut 😂 fin',
        selection: TextSelection.collapsed(offset: 8),
      );
      expect(ctrl.text, 'Salut 😂 fin');
      // Vérifie qu'aucun span ne contient de surrogate isolé (lone high/low surrogate)
      for (final run in ctrl.spans) {
        for (var i = 0; i < run.text.length; i++) {
          final cu = run.text.codeUnitAt(i);
          if (cu >= 0xD800 && cu <= 0xDBFF) {
            expect(i + 1 < run.text.length, isTrue, reason: 'High surrogate isolé dans "${run.text}"');
            final next = run.text.codeUnitAt(i + 1);
            expect(next >= 0xDC00 && next <= 0xDFFF, isTrue);
            i++;
          } else {
            expect(cu >= 0xDC00 && cu <= 0xDFFF, isFalse, reason: 'Low surrogate isolé dans "${run.text}"');
          }
        }
      }
      ctrl.dispose();
    });
  });
}
