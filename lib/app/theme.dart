import 'package:material_ui/material_ui.dart';

/// Couleurs de marque Dawal PDF. À ajuster quand le logo définitif sera prêt.
abstract final class DawalColors {
  static const brand = Color(0xFF7A2BEB); // violet Dawal (logo)
  static const link = Color(0xFF4EA1FF);

  // Thème sombre (par défaut, comme les lecteurs PDF pro).
  static const darkBackground = Color(0xFF1C1C1F);
  static const darkSurface = Color(0xFF26262A);
  static const darkSurfaceHigh = Color(0xFF303036);
  static const darkBorder = Color(0xFF3B3B42);
  static const darkTopBar = Color(0xFF141416);

  // Thème clair.
  static const lightBackground = Color(0xFFF3F3F5);
  static const lightSurface = Color(0xFFFFFFFF);
  static const lightSurfaceHigh = Color(0xFFEDEDF0);
  static const lightBorder = Color(0xFFDCDCE2);
  static const lightTopBar = Color(0xFFE9E9EE);
}

/// Couleurs supplémentaires accessibles via `Theme.of(context).extension<DawalPalette>()!`.
@immutable
class DawalPalette extends ThemeExtension<DawalPalette> {
  const DawalPalette({
    required this.background,
    required this.surface,
    required this.surfaceHigh,
    required this.border,
    required this.topBar,
    required this.muted,
    required this.link,
  });

  final Color background;
  final Color surface;
  final Color surfaceHigh;
  final Color border;
  final Color topBar;
  final Color muted;
  final Color link;

  static DawalPalette of(BuildContext context) => Theme.of(context).extension<DawalPalette>()!;

  @override
  DawalPalette copyWith() => this;

  @override
  DawalPalette lerp(DawalPalette? other, double t) => t < 0.5 ? this : (other ?? this);
}

ThemeData buildTheme(Brightness brightness) {
  final dark = brightness == Brightness.dark;
  final palette = dark
      ? const DawalPalette(
          background: DawalColors.darkBackground,
          surface: DawalColors.darkSurface,
          surfaceHigh: DawalColors.darkSurfaceHigh,
          border: DawalColors.darkBorder,
          topBar: DawalColors.darkTopBar,
          muted: Color(0xFFA9A9B2),
          link: DawalColors.link,
        )
      : const DawalPalette(
          background: DawalColors.lightBackground,
          surface: DawalColors.lightSurface,
          surfaceHigh: DawalColors.lightSurfaceHigh,
          border: DawalColors.lightBorder,
          topBar: DawalColors.lightTopBar,
          muted: Color(0xFF5F5F6B),
          link: Color(0xFF1F6FD1),
        );
  final scheme = ColorScheme.fromSeed(
    seedColor: DawalColors.brand,
    brightness: brightness,
  ).copyWith(primary: DawalColors.brand, onPrimary: Colors.white, surface: palette.surface);

  return ThemeData(
    brightness: brightness,
    colorScheme: scheme,
    scaffoldBackgroundColor: palette.background,
    canvasColor: palette.background,
    dividerColor: palette.border,
    visualDensity: VisualDensity.standard,
    extensions: [palette],
    dividerTheme: DividerThemeData(color: palette.border, thickness: 1, space: 1),
    cardTheme: CardThemeData(
      color: palette.surface,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: BorderSide(color: palette.border),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 14),
        textStyle: const TextStyle(fontWeight: FontWeight.w600),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        shape: const StadiumBorder(),
        foregroundColor: scheme.onSurface,
        side: BorderSide(color: scheme.onSurface.withValues(alpha: 0.7), width: 1.5),
        padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 14),
        textStyle: const TextStyle(fontWeight: FontWeight.w600),
      ),
    ),
    tooltipTheme: const TooltipThemeData(waitDuration: Duration(milliseconds: 400)),
    snackBarTheme: const SnackBarThemeData(behavior: SnackBarBehavior.floating),
  );
}
