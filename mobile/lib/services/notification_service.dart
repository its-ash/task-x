import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import '../models/relay_models.dart';

class NotificationService {
  NotificationService._();
  static final instance = NotificationService._();

  final _plugin = FlutterLocalNotificationsPlugin();
  bool _ready = false;
  void Function(String? payload, String? actionId)? onTap;

  Future<void> init({void Function(String? payload, String? actionId)? onTap}) async {
    this.onTap = onTap;
    if (_ready) return;
    const android = AndroidInitializationSettings('@mipmap/ic_launcher');
    const ios = DarwinInitializationSettings();
    await _plugin.initialize(
      const InitializationSettings(android: android, iOS: ios),
      onDidReceiveNotificationResponse: (resp) => this.onTap?.call(resp.payload, resp.actionId),
    );
    await _plugin
        .resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>()
        ?.requestNotificationsPermission();
    _ready = true;
  }

  Future<void> showAlert(RelayAlert alert) async {
    if (!_ready) return;
    final high = alert.kind == 'approval' || alert.kind == 'question';
    final actions = alert.kind == 'approval'
        ? const <AndroidNotificationAction>[
            AndroidNotificationAction('allow', 'Allow', showsUserInterface: true),
            AndroidNotificationAction('deny', 'Deny', showsUserInterface: true),
          ]
        : null;
    final android = AndroidNotificationDetails(
      high ? 'task_x_urgent' : 'task_x_updates',
      high ? 'Approvals & Questions' : 'Task Updates',
      channelDescription: high
          ? 'Alerts when an agent needs your approval or reply'
          : 'Notifications when tasks finish or stop',
      importance: high ? Importance.max : Importance.defaultImportance,
      priority: high ? Priority.high : Priority.defaultPriority,
      actions: actions,
    );
    const ios = DarwinNotificationDetails(presentAlert: true, presentSound: true);
    await _plugin.show(
      alert.id.hashCode & 0x7fffffff,
      '${alert.workspaceName} · ${alert.title}',
      alert.body,
      NotificationDetails(android: android, iOS: ios),
      payload: '${alert.windowId}|${alert.tabId ?? ''}',
    );
  }

  Future<void> cancelAll() async {
    if (!_ready) return;
    await _plugin.cancelAll();
  }
}
