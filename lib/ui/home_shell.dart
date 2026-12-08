import 'package:material_ui/material_ui.dart';

import 'merge_page.dart';
import 'split_page.dart';
import 'viewer_page.dart';

/// Fenêtre principale : rail de navigation à gauche (comme le panneau « Outils » d'Acrobat).
class HomeShell extends StatefulWidget {
  const HomeShell({super.key, this.initialFile});

  final String? initialFile;

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  int _index = 0;

  // Les pages restent en vie quand on change d'onglet (le document ouvert est conservé).
  late final _pages = <Widget>[
    ViewerPage(initialFile: widget.initialFile),
    const MergePage(),
    const SplitPage(),
  ];

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      body: Row(
        children: [
          NavigationRail(
            selectedIndex: _index,
            onDestinationSelected: (i) => setState(() => _index = i),
            labelType: NavigationRailLabelType.all,
            leading: Padding(
              padding: const EdgeInsets.symmetric(vertical: 12),
              child: Column(
                children: [
                  Icon(Icons.picture_as_pdf, size: 32, color: scheme.primary),
                  const SizedBox(height: 4),
                  Text(
                    'Dawal',
                    style: TextStyle(fontWeight: FontWeight.bold, color: scheme.primary),
                  ),
                ],
              ),
            ),
            destinations: const [
              NavigationRailDestination(
                icon: Icon(Icons.chrome_reader_mode_outlined),
                selectedIcon: Icon(Icons.chrome_reader_mode),
                label: Text('Lire'),
              ),
              NavigationRailDestination(icon: Icon(Icons.merge_type), label: Text('Fusionner')),
              NavigationRailDestination(icon: Icon(Icons.call_split), label: Text('Diviser')),
            ],
          ),
          const VerticalDivider(width: 1),
          Expanded(
            child: IndexedStack(index: _index, children: _pages),
          ),
        ],
      ),
    );
  }
}
