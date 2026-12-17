import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'app/app_state.dart';
import 'app/theme.dart';
import 'src/rust/frb_generated.dart';
import 'ui/shell.dart';

const _windowEventsChannel = MethodChannel('dawal/window_events');

/// `args` : Windows passe le chemin du PDF quand on double-clique un fichier
/// ou qu'on utilise « Ouvrir avec Dawal PDF ».
Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final state = AppState(await SharedPreferences.getInstance());
  for (final a in args.where((a) => a.toLowerCase().endsWith('.pdf'))) {
    state.openDocument(a);
  }
  // Reçoit les PDF envoyés par une seconde instance Windows (double-clic sur un PDF
  // alors que Dawal PDF est déjà ouvert).
  _windowEventsChannel.setMethodCallHandler((call) async {
    if (call.method == 'openFiles' && call.arguments is List) {
      for (final item in call.arguments as List) {
        if (item is String && item.toLowerCase().endsWith('.pdf')) {
          state.openDocument(item);
        }
      }
    }
  });
  runApp(AppScope(state: state, child: const DawalApp()));
}

class DawalApp extends StatelessWidget {
  const DawalApp({super.key});

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    return MaterialApp(
      title: 'Dawal PDF',
      debugShowCheckedModeBanner: false,
      themeMode: app.themeMode,
      theme: buildTheme(Brightness.light),
      darkTheme: buildTheme(Brightness.dark),
      home: const Shell(),
    );
  }
}
