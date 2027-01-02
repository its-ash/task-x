import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:theme/theme.dart';
import 'screens/pair_screen.dart';
import 'screens/sessions_screen.dart';
import 'services/notification_service.dart';
import 'services/relay_controller.dart';
import 'services/update_service.dart';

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
  await UpdateService.instance.init();
  runApp(const CortexMobileApp());
}

class CortexMobileApp extends StatefulWidget {
  const CortexMobileApp({super.key});

  @override
  State<CortexMobileApp> createState() => _CortexMobileAppState();
}

class _CortexMobileAppState extends State<CortexMobileApp> with WidgetsBindingObserver {
  final _controller = RelayController();
  final _theme = UiThemeController(mode: ThemeMode.dark);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _controller.addListener(_refresh);
    _controller.init();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      if (_controller.auth != null) {
        _controller.refreshSessions();
      }
      if (UpdateService.instance.awaitingPermission) {
        UpdateService.instance.resumePendingInstall();
      } else {
        UpdateService.instance.checkForUpdate(serverUrl: _controller.auth?.serverUrl);
      }
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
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
      title: 'Cortex',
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
