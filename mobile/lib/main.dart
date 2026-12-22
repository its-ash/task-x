import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'screens/pair_screen.dart';
import 'screens/sessions_screen.dart';
import 'services/notification_service.dart';
import 'services/relay_controller.dart';

class TermColors {
  static const bg = Color(0xFF000000);
  static const surface = Color(0xFF0A0D12);
  static const card = Color(0xFF0D1117);
  static const border = Color(0xFF1E2631);
  static const borderStrong = Color(0xFF303B4A);
  static const fg = Color(0xFFE6EDF3);
  static const muted = Color(0xFF7D8590);
  static const green = Color(0xFF3FB950);
  static const cyan = Color(0xFF58A6FF);
  static const amber = Color(0xFFD29922);
  static const red = Color(0xFFF85149);
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.light,
      systemNavigationBarColor: TermColors.bg,
      systemNavigationBarIconBrightness: Brightness.light,
    ),
  );
  await NotificationService.instance.init();
  runApp(const TaskXMobileApp());
}

class TaskXMobileApp extends StatefulWidget {
  const TaskXMobileApp({super.key});

  @override
  State<TaskXMobileApp> createState() => _TaskXMobileAppState();
}

class _TaskXMobileAppState extends State<TaskXMobileApp> {
  final _controller = RelayController();

  @override
  void initState() {
    super.initState();
    _controller.addListener(_refresh);
    _controller.init();
  }

  @override
  void dispose() {
    _controller.removeListener(_refresh);
    _controller.dispose();
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  ThemeData _buildTerminalTheme() {
    const cs = ColorScheme.dark(
      brightness: Brightness.dark,
      primary: TermColors.green,
      onPrimary: Color(0xFF041208),
      primaryContainer: Color(0xFF102818),
      onPrimaryContainer: Color(0xFFA7F3D0),
      secondary: TermColors.cyan,
      onSecondary: Color(0xFF061526),
      secondaryContainer: Color(0xFF0F2238),
      onSecondaryContainer: Color(0xFFCAE3FF),
      tertiary: TermColors.amber,
      onTertiary: Color(0xFF1E1400),
      tertiaryContainer: Color(0xFF221A07),
      onTertiaryContainer: Color(0xFFF5D88A),
      error: TermColors.red,
      onError: Color(0xFF220505),
      errorContainer: Color(0xFF2B0E11),
      onErrorContainer: Color(0xFFFFB4B1),
      surface: TermColors.bg,
      onSurface: TermColors.fg,
      onSurfaceVariant: TermColors.muted,
      surfaceContainerHighest: TermColors.card,
      outline: TermColors.borderStrong,
      outlineVariant: TermColors.border,
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: cs,
      scaffoldBackgroundColor: TermColors.bg,
      canvasColor: TermColors.bg,
      appBarTheme: const AppBarTheme(
        backgroundColor: TermColors.bg,
        foregroundColor: TermColors.fg,
        elevation: 0,
        scrolledUnderElevation: 0,
        surfaceTintColor: Colors.transparent,
        shape: Border(bottom: BorderSide(color: TermColors.border)),
      ),
      cardTheme: CardThemeData(
        color: TermColors.card,
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: const BorderSide(color: TermColors.border),
        ),
      ),
      dividerTheme: const DividerThemeData(color: TermColors.border, thickness: 1),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: TermColors.card,
        hintStyle: const TextStyle(color: TermColors.muted, fontFamily: 'monospace'),
        labelStyle: const TextStyle(color: TermColors.muted),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: const BorderSide(color: TermColors.border),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: const BorderSide(color: TermColors.border),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: const BorderSide(color: TermColors.green, width: 1.5),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: TermColors.green,
          foregroundColor: const Color(0xFF041208),
          textStyle: const TextStyle(fontWeight: FontWeight.w700),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: TermColors.fg,
          side: const BorderSide(color: TermColors.borderStrong),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: TermColors.card,
        selectedColor: const Color(0xFF102818),
        side: const BorderSide(color: TermColors.border),
        labelStyle: const TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: TermColors.fg),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
      ),
      bottomSheetTheme: const BottomSheetThemeData(
        backgroundColor: TermColors.surface,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(16)),
          side: BorderSide(color: TermColors.border),
        ),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: TermColors.surface,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(14),
          side: const BorderSide(color: TermColors.border),
        ),
      ),
      popupMenuTheme: PopupMenuThemeData(
        color: TermColors.surface,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(10),
          side: const BorderSide(color: TermColors.border),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'task-x',
      debugShowCheckedModeBanner: false,
      themeMode: ThemeMode.dark,
      darkTheme: _buildTerminalTheme(),
      home: _controller.loadingAuth
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : _controller.auth == null
              ? PairScreen(controller: _controller)
              : SessionsScreen(controller: _controller),
    );
  }
}
