import 'package:dawal_pdf/main.dart';
import 'package:dawal_pdf/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());
  testWidgets('La fenêtre d\'accueil s\'affiche', (WidgetTester tester) async {
    await tester.pumpWidget(const DawalApp());
    expect(find.text('Bienvenue dans Dawal PDF'), findsOneWidget);
  });
}
