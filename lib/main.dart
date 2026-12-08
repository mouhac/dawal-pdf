import 'package:material_ui/material_ui.dart';

import 'src/rust/frb_generated.dart';
import 'ui/home_shell.dart';

/// `args` : Windows passe le chemin du PDF quand on fait « Ouvrir avec Dawal PDF ».
Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(DawalApp(initialFile: args.isNotEmpty ? args.first : null));
}

/// Couleur de marque Dawal PDF (rouge profond, lisible sur fond clair comme sombre).
const dawalSeed = Color(0xFFB3261E);

class DawalApp extends StatelessWidget {
  const DawalApp({super.key, this.initialFile});

  final String? initialFile;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Dawal PDF',
      debugShowCheckedModeBanner: false,
      themeMode: ThemeMode.system,
      theme: ThemeData(
        colorSchemeSeed: dawalSeed,
        brightness: Brightness.light,
        visualDensity: VisualDensity.compact,
      ),
      darkTheme: ThemeData(
        colorSchemeSeed: dawalSeed,
        brightness: Brightness.dark,
        visualDensity: VisualDensity.compact,
      ),
      home: HomeShell(initialFile: initialFile),
    );
  }
}
