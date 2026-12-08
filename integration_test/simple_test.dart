import 'package:dawal_pdf/app/app_state.dart';
import 'package:dawal_pdf/main.dart';
import 'package:dawal_pdf/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());
  testWidgets('La page d\'accueil s\'affiche', (WidgetTester tester) async {
    SharedPreferences.setMockInitialValues({});
    final state = AppState(await SharedPreferences.getInstance());
    await tester.pumpWidget(AppScope(state: state, child: const DawalApp()));
    await tester.pumpAndSettle();
    expect(find.text('Bienvenue dans Dawal PDF'), findsOneWidget);
    expect(find.text('Outils recommandés pour vous'), findsOneWidget);
  });
}
