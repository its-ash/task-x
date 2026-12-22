import 'package:flutter/material.dart';
import 'screens/pair_screen.dart';
import 'screens/sessions_screen.dart';
import 'services/notification_service.dart';
import 'services/relay_controller.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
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

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'task-x',
      debugShowCheckedModeBanner: false,
      themeMode: ThemeMode.system,
      theme: ThemeData(
        useMaterial3: true,
        colorSchemeSeed: const Color(0xFF4F46E5),
        brightness: Brightness.light,
      ),
      darkTheme: ThemeData(
        useMaterial3: true,
        colorSchemeSeed: const Color(0xFF6366F1),
        brightness: Brightness.dark,
      ),
      home: _controller.loadingAuth
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : _controller.auth == null
              ? PairScreen(controller: _controller)
              : SessionsScreen(controller: _controller),
    );
  }
}
