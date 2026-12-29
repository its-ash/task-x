import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:theme/theme.dart';
import 'screens/pair_screen.dart';
import 'screens/sessions_screen.dart';
import 'services/notification_service.dart';
import 'services/relay_controller.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.light,
      systemNavigationBarColor: Color(0xFF131314),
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
  final _theme = UiThemeController(mode: ThemeMode.dark);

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
    _theme.dispose();
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    return UiApp(
      title: 'task-x',
      controller: _theme,
      themeMode: ThemeMode.dark,
      home: _controller.loadingAuth
          ? const UiScaffold(body: Center(child: UiSpinner(size: 28)))
          : _controller.auth == null
              ? PairScreen(controller: _controller)
              : SessionsScreen(controller: _controller),
    );
  }
}
