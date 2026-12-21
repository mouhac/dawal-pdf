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
  // Écoute immédiatement les fichiers envoyés par une seconde instance Windows même pendant
  // l'initialisation de RustLib / SharedPreferences afin qu'aucun fichier ne soit perdu.
  AppState? appState;
  final queuedFiles = <String>[];
  _windowEventsChannel.setMethodCallHandler((call) async {
    if (call.method == 'openFiles' && call.arguments is List) {
      for (final item in call.arguments as List) {
        if (item is String && item.toLowerCase().endsWith('.pdf')) {
          if (appState != null) {
            appState.openDocument(item);
          } else {
            queuedFiles.add(item);
          }
        }
      }
    }
  });
  await RustLib.init();
  final state = AppState(await SharedPreferences.getInstance());
  appState = state;
  for (final a in args.where((a) => a.toLowerCase().endsWith('.pdf'))) {
    state.openDocument(a);
  }
  for (final q in queuedFiles) {
    state.openDocument(q);
  }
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
